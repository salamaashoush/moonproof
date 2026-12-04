//! Kernel ADT operation catalog.
//!
//! The Compact kernel (`compiler/midnight-ledger.ss`, `declare-ledger-adt
//! Kernel`) is a fixed ADT whose operations act on the contract's
//! context / kernel-effects slot — not on a user ledger field. compactc
//! lowers each `kernel.<op>(...)` to a `queryLedgerState` recipe; the
//! runtime-ir pass tags it `adt:"Kernel", field:"kernel", field-path:[]`
//! with the operation name + result type. The JS erases that tag, so we
//! recover it by matching the lifted recipe's op-signature against this
//! catalog. The catalog is fixed per runtime-version, exactly like the
//! natives catalog, so a structural match is authoritative.
//!
//! The op-signature erases argument *values* (the cell payloads pushed
//! into the recipe) but keeps every structural parameter — op order,
//! `dup`/`ins`/`swap`/`branch` depths, and the kernel-slot index each
//! `idx` navigates. Those are distinctive enough that the sixteen kernel
//! operations have sixteen distinct signatures, and no user-field recipe
//! (which reaches the state at `dup n:0`, never the context at `dup n:2`)
//! collides with one.

use moonproof_runtime_ir::ir::{IntLit, TypeDescriptor};
use moonproof_runtime_ir::{RuntimeValue, VmInstr};

use crate::descriptors::Descriptors;

/// A resolved kernel operation: the IR `operation` / `op-class` tags and
/// the type its `popeq` (if any) decodes to.
pub struct KernelOp {
    pub operation: &'static str,
    pub op_class: &'static str,
    pub result_type: TypeDescriptor,
}

/// Match a lifted `queryLedgerState` recipe against the kernel catalog.
/// Returns `None` for a user-ledger-field recipe (the caller then falls
/// back to the ledger-layout lookup).
#[must_use]
pub fn match_kernel(vm_ops: &[VmInstr], desc: &Descriptors) -> Option<KernelOp> {
    let sig: Vec<String> = vm_ops.iter().map(token).collect();
    let sig: Vec<&str> = sig.iter().map(String::as_str).collect();
    let (operation, op_class, result_type) = lookup(&sig, desc)?;
    Some(KernelOp {
        operation,
        op_class,
        result_type,
    })
}

/// Canonical structural token for one VM op — value-erased, structure-kept.
fn token(instr: &VmInstr) -> String {
    let op = instr.op().unwrap_or("");
    match op {
        "swap" | "dup" | "ins" | "concat" => {
            let n = instr
                .0
                .get("n")
                .and_then(RuntimeValue::as_i128)
                .unwrap_or(0);
            format!("{op}:{n}")
        }
        "branch" | "jmp" => {
            let skip = instr
                .0
                .get("skip")
                .and_then(RuntimeValue::as_i128)
                .unwrap_or(0);
            format!("{op}:{skip}")
        }
        "idx" => {
            let kind = instr
                .0
                .get("path")
                .and_then(RuntimeValue::as_array)
                .and_then(|p| p.first())
                .map_or_else(|| "?".to_owned(), path_token);
            format!("idx:{kind}")
        }
        "push" => {
            let kind = instr
                .0
                .get("value")
                .and_then(|v| v.get("kind"))
                .and_then(RuntimeValue::as_str)
                .unwrap_or("?");
            format!("push:{kind}")
        }
        // member / neg / add / lt / pop / size / ckpt / popeq — bare.
        other => other.to_owned(),
    }
}

/// Classify an `idx` path element: a navigation index (`align<N>`), the
/// runtime stack (`stack`), or a runtime value (`ref`).
fn path_token(elt: &RuntimeValue) -> String {
    // The runtime-stack path index is the bare `"@stack"` marker.
    if elt.as_str() == Some("@stack") {
        return "stack".to_owned();
    }
    match elt.get("vm").and_then(RuntimeValue::as_str) {
        Some("align") => format!(
            "align{}",
            elt.get("value")
                .and_then(RuntimeValue::as_i128)
                .unwrap_or(-1)
        ),
        Some("ref") => "ref".to_owned(),
        _ => "?".to_owned(),
    }
}

const VOID: fn() -> TypeDescriptor = || TypeDescriptor::Tuple { types: Vec::new() };

fn uint128() -> TypeDescriptor {
    TypeDescriptor::Uint {
        maxval: IntLit::from_u128(u128::MAX),
        alignment_bytes: None,
    }
}

/// The `ContractAddress` struct descriptor — pulled from the contract's
/// own descriptor table (every contract using `kernel.self()` declares
/// it), with a fixed fallback for the unusual case it is absent.
fn contract_address(desc: &Descriptors) -> TypeDescriptor {
    desc.find_struct("ContractAddress")
        .cloned()
        .unwrap_or_else(|| TypeDescriptor::Struct {
            name: "ContractAddress".to_owned(),
            elements: vec![moonproof_runtime_ir::ir::StructField {
                name: "bytes".to_owned(),
                field_type: TypeDescriptor::Bytes { length: 32 },
            }],
        })
}

/// `Maybe<Either<ContractAddress, UserAddress>>`, what `kernel.caller`
/// returns. Built field by field: the contract's table can hold other
/// instantiations of `Maybe` and `Either` under the same names.
fn maybe_public_address(desc: &Descriptors) -> TypeDescriptor {
    use moonproof_runtime_ir::ir::StructField;
    let field = |name: &str, field_type: TypeDescriptor| StructField {
        name: name.to_owned(),
        field_type,
    };
    let user_address = TypeDescriptor::Struct {
        name: "UserAddress".to_owned(),
        elements: vec![field("bytes", TypeDescriptor::Bytes { length: 32 })],
    };
    let either = TypeDescriptor::Struct {
        name: "Either".to_owned(),
        elements: vec![
            field("is_left", TypeDescriptor::Boolean),
            field("left", contract_address(desc)),
            field("right", user_address),
        ],
    };
    TypeDescriptor::Struct {
        name: "Maybe".to_owned(),
        elements: vec![
            field("is_some", TypeDescriptor::Boolean),
            field("value", either),
        ],
    }
}

/// The mint / inc family share one recipe modulo the kernel-slot index:
/// `swap idx push-cell dup dup member push-cell swap neg branch dup dup
/// idx-stack add ins swap`.
fn mint_shape(slot: i128) -> Vec<String> {
    vec![
        "swap:0".into(),
        format!("idx:align{slot}"),
        "push:cell".into(),
        "dup:1".into(),
        "dup:1".into(),
        "member".into(),
        "push:cell".into(),
        "swap:0".into(),
        "neg".into(),
        "branch:4".into(),
        "dup:2".into(),
        "dup:2".into(),
        "idx:stack".into(),
        "add".into(),
        "ins:2".into(),
        "swap:0".into(),
    ]
}

/// The claim-nullifier / claim-coin family, distinguished only by the
/// slot index. The pushed one-element array is indexed by the claim's
/// own membership, so a repeated claim reads out of bounds and fails.
fn claim_shape(slot: i128) -> Vec<String> {
    vec![
        "swap:0".into(),
        format!("idx:align{slot}"),
        "push:cell".into(),
        "push:array".into(),
        "dup:2".into(),
        "dup:2".into(),
        "member".into(),
        "idx:stack".into(),
        "ins:2".into(),
        "swap:0".into(),
    ]
}

/// Kernel operations whose opcode shape is fixed: the shape, the
/// operation's name and kind, and the type it reads.
type FixedShape = (
    &'static [&'static str],
    &'static str,
    &'static str,
    fn(&Descriptors) -> TypeDescriptor,
);

const FIXED_SHAPES: &[FixedShape] = &[
    (
        &[
            "swap:0",
            "idx:align3",
            "dup:0",
            "size",
            "push:cell",
            "concat:160",
            "push:null",
            "ins:2",
            "swap:0",
        ],
        "claimContractCall",
        "update",
        |_| VOID(),
    ),
    (&["ckpt"], "checkpoint", "update", |_| VOID()),
    (
        &["dup:2", "idx:align0", "popeq"],
        "self",
        "read",
        contract_address,
    ),
    (
        &[
            "dup:2",
            "idx:align5",
            "dup:0",
            "push:cell",
            "member",
            "branch:3",
            "pop",
            "push:cell",
            "jmp:1",
            "idx:ref",
            "popeq",
        ],
        "balance",
        "read",
        |_| uint128(),
    ),
    (
        &[
            "dup:2",
            "idx:align5",
            "dup:0",
            "push:cell",
            "member",
            "branch:3",
            "pop",
            "push:cell",
            "jmp:1",
            "idx:ref",
            "push:cell",
            "lt",
            "popeq",
        ],
        "balanceLessThan",
        "read",
        |_| TypeDescriptor::Boolean,
    ),
    (
        &[
            "push:cell",
            "dup:3",
            "idx:align5",
            "dup:0",
            "push:cell",
            "member",
            "branch:3",
            "pop",
            "push:cell",
            "jmp:1",
            "idx:ref",
            "lt",
            "popeq",
        ],
        "balanceGreaterThan",
        "read",
        |_| TypeDescriptor::Boolean,
    ),
    (
        &[
            "dup:2",
            "idx:align6",
            "dup:0",
            "type",
            "branch:2",
            "push:cell",
            "jmp:3",
            "pop",
            "push:cell",
            "push:cell",
            "popeq",
            "popeq",
        ],
        "caller",
        "read",
        maybe_public_address,
    ),
    (
        &["dup:2", "idx:align2", "push:cell", "lt", "popeq"],
        "blockTimeLessThan",
        "read",
        |_| TypeDescriptor::Boolean,
    ),
    (
        &["push:cell", "dup:3", "idx:align2", "lt", "popeq"],
        "blockTimeGreaterThan",
        "read",
        |_| TypeDescriptor::Boolean,
    ),
];

fn lookup(
    sig: &[&str],
    desc: &Descriptors,
) -> Option<(&'static str, &'static str, TypeDescriptor)> {
    let eq = |pat: &[String]| sig.len() == pat.len() && sig.iter().zip(pat).all(|(a, b)| *a == b);

    // Coin / nullifier claims (slot fixes the operation).
    if eq(&claim_shape(0)) {
        return Some(("claimZswapNullifier", "update", VOID()));
    }
    if eq(&claim_shape(1)) {
        return Some(("claimZswapCoinReceive", "update", VOID()));
    }
    if eq(&claim_shape(2)) {
        return Some(("claimZswapCoinSpend", "update", VOID()));
    }

    // Mint / unshielded-balance accumulation (slot fixes the operation).
    if eq(&mint_shape(4)) {
        return Some(("mintShielded", "update", VOID()));
    }
    if eq(&mint_shape(5)) {
        return Some(("mintUnshielded", "update", VOID()));
    }
    if eq(&mint_shape(6)) {
        return Some(("incUnshieldedInputs", "update", VOID()));
    }
    if eq(&mint_shape(7)) {
        return Some(("incUnshieldedOutputs", "update", VOID()));
    }
    if eq(&mint_shape(8)) {
        return Some(("claimUnshieldedCoinSpend", "update", VOID()));
    }

    FIXED_SHAPES
        .iter()
        .find(|(shape, ..)| sig == *shape)
        .map(|(_, name, kind, ty)| (*name, *kind, ty(desc)))
}
