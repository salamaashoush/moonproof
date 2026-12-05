//! Reconstruct an [`AdtOpInvocation`] from a lifted ledger op-array.
//!
//! index.js carries only the raw VM recipe (the `queryLedgerState`
//! op-array). The IR wraps that recipe in a semantic node: which ledger
//! `field` is touched, the `adt` (storage kind), the `operation`, and
//! the `result-type` the read decodes to. The executor runs `vm-ops` and
//! uses `result-type` to decode the return; `adt`/`operation` surface
//! only in error strings; `field`/`field-path`/`op-class`/`arguments`
//! are inspection metadata. We reconstruct what is recoverable from the
//! recipe + the ledger layout.

use moonproof_ir::RuntimeValue;
use moonproof_ir::ir::{
    AdtOpInvocation, Expression, PathElement, Storage, TypeDescriptor, VmInstr,
};

use crate::error::{LiftError, Result};
use crate::lift_ctx::LiftCtx;
use crate::value_encode::descriptor_to_value;

/// What kind of ledger access a recipe performs, inferred from its op
/// sequence.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Access {
    Read,
    Member,
    CheckRoot,
    Write,
    Insert,
    Increment,
}

impl Access {
    fn operation(self) -> &'static str {
        match self {
            Access::Read => "read",
            Access::Member => "member",
            Access::CheckRoot => "checkRoot",
            Access::Write => "write",
            Access::Insert => "insert",
            Access::Increment => "increment",
        }
    }

    fn op_class(self) -> &'static str {
        match self {
            Access::Read | Access::Member | Access::CheckRoot => "read",
            Access::Write => "write",
            Access::Insert | Access::Increment => "update",
        }
    }
}

fn op_name(instr: &VmInstr) -> Option<&str> {
    instr.op()
}

/// Classify the access from the recipe's ops + the target field's
/// storage kind. The storage is authoritative: it disambiguates cases a
/// pattern alone cannot — a `HistoricMerkleTree` insert carries an
/// internal `addi` (its element counter) that must not be read as a
/// `Counter.increment`, and a `Counter.increment` (`idx`/`addi`/`ins`)
/// carries no `push` at all.
fn infer_access(vm_ops: &[VmInstr], storage: &Storage) -> Access {
    let names: Vec<&str> = vm_ops.iter().filter_map(op_name).collect();
    let has = |n: &str| names.contains(&n);

    // `checkRoot` compares a digest with the tree's root, or looks it up
    // among a historic tree's past roots.
    match storage {
        Storage::MerkleTree { .. } if has("root") && !has("ins") => return Access::CheckRoot,
        Storage::HistoricMerkleTree { .. } if has("member") => return Access::CheckRoot,
        _ => {}
    }

    // A `member` test reads a Set / Map membership flag.
    if has("member") {
        return Access::Member;
    }
    // Any `ins` writes the state back — a mutation. The kind follows the
    // storage. Without an `ins` (only `dup`/`idx`/`popeq`) it is a read.
    let mutates = has("ins");
    match storage {
        Storage::Counter => {
            if mutates {
                Access::Increment
            } else {
                Access::Read
            }
        }
        Storage::Cell { .. } => {
            if mutates {
                Access::Write
            } else {
                Access::Read
            }
        }
        // Set / Map / List / MerkleTree / HistoricMerkleTree.
        _ => {
            if mutates {
                Access::Insert
            } else {
                Access::Read
            }
        }
    }
}

/// Collect the `align` navigation indices in source order from `vm_ops`
/// (up to 4, enough for any nested module path) so we can match the exact
/// declared `LedgerField.index` prefix.
fn collect_aligns(vm_ops: &[VmInstr]) -> Vec<u32> {
    fn walk(v: &RuntimeValue, out: &mut Vec<u32>) {
        if out.len() >= 4 {
            return;
        }
        match v {
            RuntimeValue::Object(map) => {
                if map.get("vm").and_then(RuntimeValue::as_str) == Some("align") {
                    if let Some(val) = map
                        .get("value")
                        .and_then(RuntimeValue::as_i128)
                        .and_then(|n| u32::try_from(n).ok())
                    {
                        out.push(val);
                    }
                    return;
                }
                for val in map.values() {
                    walk(val, out);
                }
            }
            RuntimeValue::Array(items) => {
                for item in items {
                    walk(item, out);
                }
            }
            _ => {}
        }
    }
    let mut out = Vec::with_capacity(4);
    for instr in vm_ops {
        for v in instr.0.values() {
            walk(v, &mut out);
        }
        if out.len() >= 4 {
            break;
        }
    }
    out
}

fn target_field<'a>(
    vm_ops: &[VmInstr],
    ctx: &LiftCtx<'a>,
    what: &str,
) -> Result<&'a moonproof_ir::ir::LedgerField> {
    let aligns = collect_aligns(vm_ops);
    if aligns.is_empty() {
        return Err(LiftError::shape(
            what,
            "recipe has no `align` navigation step",
        ));
    }
    ctx.field_by_align_prefix(&aligns)
        .ok_or_else(|| LiftError::shape(what, format!("no ledger field at index path {aligns:?}")))
}

fn literal_field_path(indices: &[u32]) -> Vec<PathElement> {
    indices
        .iter()
        .map(|&index| PathElement::Literal { index })
        .collect()
}

/// Result type the operation produces.
fn result_type(access: Access, storage: &Storage) -> TypeDescriptor {
    match access {
        Access::Read => LiftCtx::read_result_type(storage),
        Access::Member | Access::CheckRoot => TypeDescriptor::Boolean,
        // Mutations return unit.
        Access::Write | Access::Insert | Access::Increment => {
            TypeDescriptor::Tuple { types: Vec::new() }
        }
    }
}

/// compactc writes a contract-typed cell through the `ContractAddress`
/// descriptor it substitutes for the type (`subst-tcontract`), so the
/// recipe's typed values name that struct where the IR names the
/// contract type the field declares.
fn retype_contract_values(vm_ops: Vec<VmInstr>, storage: &Storage) -> Vec<VmInstr> {
    fn walk(v: &mut RuntimeValue, from: &RuntimeValue, to: &RuntimeValue) {
        match v {
            RuntimeValue::Object(map) => {
                let typed = matches!(
                    map.get("vm").and_then(RuntimeValue::as_str),
                    Some("ref" | "null")
                );
                if typed && map.get("type") == Some(from) {
                    map.insert("type".to_owned(), to.clone());
                }
                for x in map.values_mut() {
                    walk(x, from, to);
                }
            }
            RuntimeValue::Array(items) => {
                for x in items {
                    walk(x, from, to);
                }
            }
            _ => {}
        }
    }
    let Storage::Cell { of } = storage else {
        return vm_ops;
    };
    if !matches!(
        crate::types::unwrap_alias(of),
        TypeDescriptor::Contract { .. }
    ) {
        return vm_ops;
    }
    let address_type = descriptor_to_value(&TypeDescriptor::contract_address());
    let contract_type = descriptor_to_value(of);
    vm_ops
        .into_iter()
        .map(|VmInstr(mut map)| {
            for v in map.values_mut() {
                walk(v, &address_type, &contract_type);
            }
            VmInstr(map)
        })
        .collect()
}

/// Build the `resetToDefault` ADT-Op for a constructor field-reset
/// recipe. The operation + `remove` op-class are fixed; the field is
/// recovered from the recipe's navigation index.
pub fn reconstruct_reset(vm_ops: Vec<VmInstr>, ctx: &LiftCtx<'_>) -> Result<AdtOpInvocation> {
    let field = target_field(&vm_ops, ctx, "reset")?;
    let vm_ops = null_cell_default(vm_ops, &field.storage);
    let vm_ops = retype_contract_values(vm_ops, &field.storage);
    Ok(AdtOpInvocation {
        adt: LiftCtx::adt_of(&field.storage).to_owned(),
        operation: "resetToDefault".to_owned(),
        op_class: "remove".to_owned(),
        op_class_coin_index: None,
        op_class_recipient_index: None,
        field: Some(field.name.clone()),
        field_path: literal_field_path(&field.index),
        arguments: Vec::new(),
        result_type: TypeDescriptor::Tuple { types: Vec::new() },
        vm_ops,
        span: None,
    })
}

/// A Cell's default is `(rt-null T)`, which compactc emits as a typed
/// `vm:null`; the JS spells it `toValue(0n)` for an unsigned `T`, which
/// lifts as a literal `align`. A Counter's default is a literal
/// `align 0` in both, so only a Cell field's default cell is retyped.
fn null_cell_default(vm_ops: Vec<VmInstr>, storage: &Storage) -> Vec<VmInstr> {
    let Storage::Cell { of } = storage else {
        return vm_ops;
    };
    vm_ops
        .into_iter()
        .map(|VmInstr(mut map)| {
            let default_push = map.get("op").and_then(RuntimeValue::as_str) == Some("push")
                && map.get("storage") == Some(&RuntimeValue::Bool(true));
            if default_push
                && let Some(RuntimeValue::Object(cell)) = map.get_mut("value")
                && cell
                    .get("value")
                    .and_then(|v| v.get("vm"))
                    .and_then(RuntimeValue::as_str)
                    == Some("align")
            {
                let mut null = std::collections::BTreeMap::new();
                null.insert("vm".to_owned(), RuntimeValue::String("null".to_owned()));
                null.insert("type".to_owned(), descriptor_to_value(of));
                cell.insert("value".to_owned(), RuntimeValue::Object(null));
            }
            VmInstr(map)
        })
        .collect()
}

/// Build an `AdtOpInvocation` guarded by `__compactRuntime.hasCoinCommitment(context, coin, recipient)`
/// (e.g. `Cell.writeCoin`, `Map.insertCoin`, `Set.insertCoin`, `List.pushFrontCoin`).
pub fn reconstruct_with_coin_check(
    vm_ops: Vec<VmInstr>,
    coin: Expression,
    recipient: Expression,
    ctx: &LiftCtx<'_>,
) -> Result<AdtOpInvocation> {
    let field = target_field(&vm_ops, ctx, "coin-check adt-op")?;
    let adt = LiftCtx::adt_of(&field.storage).to_owned();
    let operation = match &field.storage {
        Storage::Cell { .. } => "writeCoin",
        Storage::List { .. } => "pushFrontCoin",
        _ => "insertCoin",
    };
    let vm_ops = retype_contract_values(vm_ops, &field.storage);

    Ok(AdtOpInvocation {
        adt,
        operation: operation.to_owned(),
        op_class: "update-with-coin-check".to_owned(),
        op_class_coin_index: Some(0),
        op_class_recipient_index: Some(1),
        field: Some(field.name.clone()),
        field_path: literal_field_path(&field.index),
        arguments: vec![coin, recipient],
        result_type: TypeDescriptor::Tuple { types: Vec::new() },
        vm_ops,
        span: None,
    })
}

/// Reconstruct a MIP-0002 `Expression::Emit` from a ledger op-array ending
/// in `{ op: "log" }`.
///
/// The preceding `push` carries a 3-element `StateValue::Array`:
/// `[cell(align event-version), cell(align event-tag), cell(ref|null payload)]`.
pub fn reconstruct_emit(vm_ops: Vec<VmInstr>) -> Result<Expression> {
    let push = vm_ops
        .first()
        .ok_or_else(|| LiftError::shape("emit", "empty log op-array"))?;
    let values = push
        .0
        .get("value")
        .and_then(|v| v.get("values"))
        .and_then(RuntimeValue::as_array)
        .ok_or_else(|| LiftError::shape("emit", "log push is not a state-value array"))?;
    if values.len() < 3 {
        return Err(LiftError::shape(
            "emit",
            format!("expected 3 cells in event array, got {}", values.len()),
        ));
    }
    let align_u32 = |cell: &RuntimeValue, label: &str| -> Result<u32> {
        cell.get("value")
            .and_then(|v| v.get("value"))
            .and_then(RuntimeValue::as_u64)
            .and_then(|n| u32::try_from(n).ok())
            .ok_or_else(|| LiftError::shape("emit", format!("missing `{label}` align value")))
    };
    let event_version = align_u32(&values[0], "event-version")?;
    let event_tag = align_u32(&values[1], "event-tag")?;
    let payload_cell = values[2]
        .get("value")
        .ok_or_else(|| LiftError::shape("emit", "missing payload cell value"))?;
    let payload_length = payload_cell
        .get("type")
        .and_then(|t| t.get("length"))
        .and_then(RuntimeValue::as_u64)
        .and_then(|n| u32::try_from(n).ok())
        .ok_or_else(|| LiftError::shape("emit", "missing payload Bytes length"))?;
    let payload = match payload_cell.get("vm").and_then(RuntimeValue::as_str) {
        Some("ref") => payload_cell
            .get("value")
            .and_then(crate::value_encode::value_to_expr)
            .ok_or_else(|| LiftError::shape("emit", "invalid payload ref expression"))?,
        Some("null") => Expression::Default {
            of_type: TypeDescriptor::Bytes {
                length: payload_length,
            },
        },
        other => {
            return Err(LiftError::shape(
                "emit",
                format!("unexpected payload cell vm kind {other:?}"),
            ));
        }
    };
    Ok(Expression::Emit {
        event_version,
        event_tag,
        payload_length,
        payload: Box::new(payload),
        vm_ops,
        span: None,
    })
}

/// Build the `AdtOpInvocation` for a lifted recipe. `arguments` are the
/// already-lifted operand expressions (the values pushed into the op),
/// in source order.
pub fn reconstruct(
    vm_ops: Vec<VmInstr>,
    arguments: Vec<Expression>,
    ctx: &LiftCtx<'_>,
) -> Result<AdtOpInvocation> {
    // Kernel operations act on the context / kernel-effects slot, not a
    // user ledger field. They match a fixed catalog of recipes; a user
    // field at the same numeric index never collides (user recipes reach
    // the state at `dup n:0`, kernel reads reach the context at `dup n:2`).
    if let Some(k) = crate::kernel::match_kernel(&vm_ops, ctx.descriptors) {
        // An update's operands are the values its recipe pushes, in order:
        // the JS inlines them as `ref`s rather than passing temporaries,
        // and compactc's IR names them as the op's arguments.
        let arguments = if arguments.is_empty() && k.op_class == "update" {
            ref_operands(&vm_ops)
        } else {
            arguments
        };
        return Ok(AdtOpInvocation {
            adt: "Kernel".to_owned(),
            operation: k.operation.to_owned(),
            op_class: k.op_class.to_owned(),
            op_class_coin_index: None,
            op_class_recipient_index: None,
            field: Some("kernel".to_owned()),
            field_path: Vec::new(),
            arguments,
            result_type: k.result_type,
            vm_ops,
            span: None,
        });
    }

    let field = target_field(&vm_ops, ctx, "adt-op")?;
    let access = infer_access(&vm_ops, &field.storage);
    let adt = LiftCtx::adt_of(&field.storage).to_owned();
    let result_type = result_type(access, &field.storage);
    let vm_ops = retype_contract_values(vm_ops, &field.storage);

    Ok(AdtOpInvocation {
        adt,
        operation: access.operation().to_owned(),
        op_class: access.op_class().to_owned(),
        op_class_coin_index: None,
        op_class_recipient_index: None,
        field: Some(field.name.clone()),
        field_path: literal_field_path(&field.index),
        arguments,
        result_type,
        vm_ops,
        span: None,
    })
}

/// The value of every `{ vm: "ref" }` in `vm_ops`, in order.
fn ref_operands(vm_ops: &[VmInstr]) -> Vec<Expression> {
    fn walk(value: &RuntimeValue, out: &mut Vec<Expression>) {
        match value {
            RuntimeValue::Object(map) => {
                if map.get("vm").and_then(RuntimeValue::as_str) == Some("ref")
                    && let Some(inner) = map.get("value")
                {
                    if let Some(expr) = crate::value_encode::value_to_expr(inner) {
                        out.push(expr);
                    }
                    return;
                }
                for v in map.values() {
                    walk(v, out);
                }
            }
            RuntimeValue::Array(items) => {
                for v in items {
                    walk(v, out);
                }
            }
            _ => {}
        }
    }
    let mut out = Vec::new();
    for instr in vm_ops {
        for v in instr.0.values() {
            walk(v, &mut out);
        }
    }
    out
}
