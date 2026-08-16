//! Compact stdlib native catalog.
//!
//! Mirrors `compiler/midnight-natives.ss` (`declare-native-entry`). Each
//! native is a host primitive compactc routes through a generated wrapper
//! method (`_persistentHash_0`, `_createZswapOutput_0`, …) whose body is
//! essentially one `__compactRuntime.<name>(...)` call. The fork emits a
//! `natives` entry per wrapper; we reproduce it by name.
//!
//! Argument and result types are fixed by the native declaration (the
//! same stdlib types the descriptor table carries), except the
//! polymorphic `value` argument of the hash/commit family, whose type is
//! the type-parameter descriptor the wrapper passes as the host call's
//! first argument.

use moonproof_runtime_ir::ir::{Argument, IntLit, StructField, TypeDescriptor};

/// One declared argument of a native.
pub enum NArg {
    /// The polymorphic type-parameter argument — its type is the
    /// `_descriptor_N` the wrapper passes to the host call.
    Poly(&'static str),
    /// A fixed-type argument.
    Fixed(&'static str, fn() -> TypeDescriptor),
}

/// A native's fixed signature.
pub struct NativeSpec {
    pub class: &'static str,
    /// The host call leads with a `_descriptor_N` type-parameter argument.
    pub poly: bool,
    pub args: Vec<NArg>,
    pub result: fn() -> TypeDescriptor,
}

/// Every native source name in the catalog.
pub const NAMES: &[&str] = &[
    "transientHash",
    "transientCommit",
    "persistentHash",
    "persistentCommit",
    "degradeToTransient",
    "upgradeFromTransient",
    "keccak256",
    "jubjubPointX",
    "jubjubPointY",
    "ecAdd",
    "ecNeg",
    "ecMul",
    "ecMulGenerator",
    "hashToCurve",
    "constructJubjubPoint",
    "jubjubScalarFromNative",
    // secp256k1 — ZKIR v3 only (compiler/zkir-v3-natives.ss).
    "secp256k1PointX",
    "secp256k1PointY",
    "secp256k1Add",
    "secp256k1Mul",
    "secp256k1MulGenerator",
    "secp256k1ScalarNeg",
    "secp256k1ScalarInv",
    "secp256k1BaseNeg",
    "secp256k1BaseInv",
    "ownPublicKey",
    "createZswapInput",
    "createZswapOutput",
];

#[must_use]
pub fn is_native(name: &str) -> bool {
    spec(name).is_some()
}

/// The native's signature for type inference: argument + result types,
/// with the polymorphic argument left `Unknown` (it is type-parametric;
/// its concrete type is recovered from the wrapper's descriptor argument
/// elsewhere). The fixed arguments and result drive call-site
/// back-propagation.
#[must_use]
pub fn inference_sig(name: &str) -> Option<(Vec<TypeDescriptor>, TypeDescriptor)> {
    let spec = spec(name)?;
    let args = spec
        .args
        .iter()
        .map(|a| match a {
            NArg::Poly(_) => TypeDescriptor::Unknown,
            NArg::Fixed(_, ty) => ty(),
        })
        .collect();
    Some((args, (spec.result)()))
}

/// The signature for a native by source name, or `None` if unknown.
#[must_use]
pub fn spec(name: &str) -> Option<NativeSpec> {
    use NArg::{Fixed, Poly};
    let s = |class, poly, args, result| {
        Some(NativeSpec {
            class,
            poly,
            args,
            result,
        })
    };
    match name {
        "transientHash" => s("circuit", true, vec![Poly("value")], field),
        "transientCommit" => s(
            "circuit",
            true,
            vec![Poly("value"), Fixed("rand", field)],
            field,
        ),
        "persistentHash" => s("circuit", true, vec![Poly("value")], bytes32),
        "persistentCommit" => s(
            "circuit",
            true,
            vec![Poly("value"), Fixed("rand", bytes32)],
            bytes32,
        ),
        "degradeToTransient" => s("circuit", false, vec![Fixed("x", bytes32)], field),
        "upgradeFromTransient" => s("circuit", false, vec![Fixed("x", field)], bytes32),
        "keccak256" => s("circuit", true, vec![Poly("value")], bytes32),
        "jubjubPointX" => s("circuit", false, vec![Fixed("pt", jubjub_point)], field),
        "jubjubPointY" => s("circuit", false, vec![Fixed("pt", jubjub_point)], field),
        "ecAdd" => s(
            "circuit",
            false,
            vec![Fixed("a", jubjub_point), Fixed("b", jubjub_point)],
            jubjub_point,
        ),
        "ecNeg" => s(
            "circuit",
            false,
            vec![Fixed("a", jubjub_point)],
            jubjub_point,
        ),
        // Since 0.33 the scalar argument is a `JubjubScalar`, not a
        // `Field` — see `ecMul` in compiler/midnight-natives.ss.
        "ecMul" => s(
            "circuit",
            false,
            vec![Fixed("a", jubjub_point), Fixed("b", jubjub_scalar)],
            jubjub_point,
        ),
        "ecMulGenerator" => s(
            "circuit",
            false,
            vec![Fixed("b", jubjub_scalar)],
            jubjub_point,
        ),
        "hashToCurve" => s("circuit", true, vec![Poly("value")], jubjub_point),
        "constructJubjubPoint" => s(
            "circuit",
            false,
            vec![Fixed("x", field), Fixed("y", field)],
            jubjub_point,
        ),
        "jubjubScalarFromNative" => s("circuit", false, vec![Fixed("x", field)], jubjub_scalar),
        // secp256k1, ZKIR v3 only (compiler/zkir-v3-natives.ss). The JS
        // names differ from the Compact spellings — Compact's `ecMul`
        // on a secp point emits `__compactRuntime.secp256k1Mul` — and
        // the lifter keys off the JS name.
        "secp256k1PointX" => s(
            "circuit",
            false,
            vec![Fixed("pt", secp256k1_point)],
            secp256k1_base,
        ),
        "secp256k1PointY" => s(
            "circuit",
            false,
            vec![Fixed("pt", secp256k1_point)],
            secp256k1_base,
        ),
        "secp256k1Add" => s(
            "circuit",
            false,
            vec![Fixed("a", secp256k1_point), Fixed("b", secp256k1_point)],
            secp256k1_point,
        ),
        "secp256k1Mul" => s(
            "circuit",
            false,
            vec![Fixed("a", secp256k1_point), Fixed("b", secp256k1_scalar)],
            secp256k1_point,
        ),
        "secp256k1MulGenerator" => s(
            "circuit",
            false,
            vec![Fixed("b", secp256k1_scalar)],
            secp256k1_point,
        ),
        "secp256k1ScalarNeg" => s(
            "circuit",
            false,
            vec![Fixed("s", secp256k1_scalar)],
            secp256k1_scalar,
        ),
        "secp256k1ScalarInv" => s(
            "circuit",
            false,
            vec![Fixed("s", secp256k1_scalar)],
            secp256k1_scalar,
        ),
        // `secp256k1{Base,Scalar}{Add,Sub,Mul}` are deliberately absent:
        // they are not `declare-native-entry` natives but the lowering
        // of `+`, `-` and `*` on a secp operand (print-typescript.ss).
        // They lift to a `Binop` carrying the operand type, which is
        // the shape the runtime-ir fork emits for the same source.
        "secp256k1BaseNeg" => s(
            "circuit",
            false,
            vec![Fixed("s", secp256k1_base)],
            secp256k1_base,
        ),
        "secp256k1BaseInv" => s(
            "circuit",
            false,
            vec![Fixed("s", secp256k1_base)],
            secp256k1_base,
        ),
        "ownPublicKey" => s("witness", false, vec![], zswap_coin_public_key),
        "createZswapInput" => s(
            "witness",
            false,
            vec![Fixed("coin", qualified_shielded_coin_info)],
            void,
        ),
        "createZswapOutput" => s(
            "witness",
            false,
            vec![
                Fixed("coin", shielded_coin_info),
                Fixed("recipient", either_zswap_contract),
            ],
            void,
        ),
        _ => None,
    }
}

/// Build the IR `arguments` list for a native, resolving its polymorphic
/// argument against `poly_type` (the type-parameter descriptor the
/// wrapper passed, or `Unknown` for non-polymorphic natives).
#[must_use]
pub fn arguments(spec: &NativeSpec, poly_type: TypeDescriptor) -> Vec<Argument> {
    spec.args
        .iter()
        .map(|a| match a {
            NArg::Poly(name) => Argument {
                name: (*name).to_owned(),
                arg_type: poly_type.clone(),
            },
            NArg::Fixed(name, ty) => Argument {
                name: (*name).to_owned(),
                arg_type: ty(),
            },
        })
        .collect()
}

// --- Fixed stdlib types (resolved identically to the descriptor table) ---

fn field() -> TypeDescriptor {
    TypeDescriptor::Field
}

fn bytes32() -> TypeDescriptor {
    TypeDescriptor::Bytes { length: 32 }
}

fn uint(maxval: u128) -> TypeDescriptor {
    TypeDescriptor::Uint {
        maxval: IntLit::from_u128(maxval),
        alignment_bytes: None,
    }
}

fn void() -> TypeDescriptor {
    TypeDescriptor::Tuple { types: Vec::new() }
}

fn field_struct(name: &str, fields: Vec<(&str, TypeDescriptor)>) -> TypeDescriptor {
    TypeDescriptor::Struct {
        name: name.to_owned(),
        elements: fields
            .into_iter()
            .map(|(n, t)| StructField {
                name: n.to_owned(),
                field_type: t,
            })
            .collect(),
    }
}

fn zswap_coin_public_key() -> TypeDescriptor {
    field_struct("ZswapCoinPublicKey", vec![("bytes", bytes32())])
}

fn contract_address() -> TypeDescriptor {
    field_struct("ContractAddress", vec![("bytes", bytes32())])
}

fn shielded_coin_info() -> TypeDescriptor {
    field_struct(
        "ShieldedCoinInfo",
        vec![
            ("nonce", bytes32()),
            ("color", bytes32()),
            ("value", uint(u128::MAX)),
        ],
    )
}

fn qualified_shielded_coin_info() -> TypeDescriptor {
    field_struct(
        "QualifiedShieldedCoinInfo",
        vec![
            ("nonce", bytes32()),
            ("color", bytes32()),
            ("value", uint(u128::MAX)),
            ("mt_index", uint(u128::from(u64::MAX))),
        ],
    )
}

fn either_zswap_contract() -> TypeDescriptor {
    field_struct(
        "Either",
        vec![
            ("is_left", TypeDescriptor::Boolean),
            ("left", zswap_coin_public_key()),
            ("right", contract_address()),
        ],
    )
}

fn jubjub_point() -> TypeDescriptor {
    TypeDescriptor::JubjubPoint
}

fn jubjub_scalar() -> TypeDescriptor {
    TypeDescriptor::JubjubScalar
}

fn secp256k1_point() -> TypeDescriptor {
    TypeDescriptor::Secp256k1Point
}

fn secp256k1_base() -> TypeDescriptor {
    TypeDescriptor::Secp256k1Base
}

fn secp256k1_scalar() -> TypeDescriptor {
    TypeDescriptor::Secp256k1Scalar
}
