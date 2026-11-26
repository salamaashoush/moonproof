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

use moonproof_runtime_ir::RuntimeValue;
use moonproof_runtime_ir::ir::{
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
    Write,
    Insert,
    Increment,
}

impl Access {
    fn operation(self) -> &'static str {
        match self {
            Access::Read => "read",
            Access::Member => "member",
            Access::Write => "write",
            Access::Insert => "insert",
            Access::Increment => "increment",
        }
    }

    fn op_class(self) -> &'static str {
        match self {
            Access::Read | Access::Member => "read",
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

/// The leaf ledger index this recipe targets — the `value` of its first
/// `align` step. Reads/inserts descend via an `idx` op whose `path`
/// carries the align; a plain cell write pushes the index directly
/// (`push storage:false` of a cell whose value is the align). Either
/// way the first `align` in source order is the target field index.
fn target_index(vm_ops: &[VmInstr]) -> Result<u32> {
    fn first_align(v: &RuntimeValue) -> Option<i128> {
        match v {
            RuntimeValue::Object(map) => {
                if map.get("vm").and_then(RuntimeValue::as_str) == Some("align") {
                    return map.get("value").and_then(RuntimeValue::as_i128);
                }
                map.values().find_map(first_align)
            }
            RuntimeValue::Array(items) => items.iter().find_map(first_align),
            _ => None,
        }
    }
    for instr in vm_ops {
        if let Some(value) = instr.0.values().find_map(first_align) {
            return u32::try_from(value)
                .map_err(|_| LiftError::shape("adt-op", "ledger index out of range"));
        }
    }
    Err(LiftError::shape(
        "adt-op",
        "recipe has no `align` navigation step",
    ))
}

/// Result type the operation produces.
fn result_type(access: Access, storage: &Storage) -> TypeDescriptor {
    match access {
        Access::Read => LiftCtx::read_result_type(storage),
        Access::Member => TypeDescriptor::Boolean,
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
fn retype_contract_values(vm_ops: Vec<VmInstr>, storage: &Storage) -> Result<Vec<VmInstr>> {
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
        return Ok(vm_ops);
    };
    if !matches!(
        crate::types::unwrap_alias(of),
        TypeDescriptor::Contract { .. }
    ) {
        return Ok(vm_ops);
    }
    let address_type = descriptor_to_value(&TypeDescriptor::contract_address())?;
    let contract_type = descriptor_to_value(of)?;
    Ok(vm_ops
        .into_iter()
        .map(|VmInstr(mut map)| {
            for v in map.values_mut() {
                walk(v, &address_type, &contract_type);
            }
            VmInstr(map)
        })
        .collect())
}

/// Build the `resetToDefault` ADT-Op for a constructor field-reset
/// recipe. The operation + `remove` op-class are fixed; the field is
/// recovered from the recipe's navigation index.
pub fn reconstruct_reset(vm_ops: Vec<VmInstr>, ctx: &LiftCtx<'_>) -> Result<AdtOpInvocation> {
    let index = target_index(&vm_ops)?;
    let field = ctx
        .field_at(index)
        .ok_or_else(|| LiftError::shape("reset", format!("no ledger field at index {index}")))?;
    let vm_ops = retype_contract_values(vm_ops, &field.storage)?;
    Ok(AdtOpInvocation {
        adt: LiftCtx::adt_of(&field.storage).to_owned(),
        operation: "resetToDefault".to_owned(),
        op_class: "remove".to_owned(),
        op_class_coin_index: None,
        op_class_recipient_index: None,
        field: Some(field.name.clone()),
        field_path: vec![PathElement::Literal { index }],
        arguments: Vec::new(),
        result_type: TypeDescriptor::Tuple { types: Vec::new() },
        vm_ops,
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
        });
    }

    let index = target_index(&vm_ops)?;
    let field = ctx
        .field_at(index)
        .ok_or_else(|| LiftError::shape("adt-op", format!("no ledger field at index {index}")))?;
    let access = infer_access(&vm_ops, &field.storage);
    let adt = LiftCtx::adt_of(&field.storage).to_owned();
    let result_type = result_type(access, &field.storage);
    let vm_ops = retype_contract_values(vm_ops, &field.storage)?;

    Ok(AdtOpInvocation {
        adt,
        operation: access.operation().to_owned(),
        op_class: access.op_class().to_owned(),
        op_class_coin_index: None,
        op_class_recipient_index: None,
        field: Some(field.name.clone()),
        field_path: vec![PathElement::Literal { index }],
        arguments,
        result_type,
        vm_ops,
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
                    let json: serde_json::Value = inner.clone().into();
                    if let Ok(expr) = serde_json::from_value(json) {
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
