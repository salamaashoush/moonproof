//! Signatures of the standard library's token, coin and time circuits.
//!
//! compactc emits each standard-library circuit a contract reaches as an
//! ordinary helper method, with its types erased. Most helpers' types are
//! recovered from their bodies and call sites, but not these: their
//! arguments are structs that share a shape (`ZswapCoinPublicKey`,
//! `ContractAddress` and `UserAddress` are all `{ bytes }`), so nothing in
//! the emit tells them apart. Their declarations in
//! `standard-library.compact` are fixed per compiler release, like the
//! natives' signatures, so they are written down here.

use moonproof_runtime_ir::ir::{IntLit, StructField, TypeDescriptor};

use crate::infer::Sig;

fn bytes32() -> TypeDescriptor {
    TypeDescriptor::Bytes { length: 32 }
}

fn uint(max: u128) -> TypeDescriptor {
    TypeDescriptor::Uint {
        maxval: IntLit::from_u128(max),
        alignment_bytes: None,
    }
}

fn uint64() -> TypeDescriptor {
    uint(u128::from(u64::MAX))
}

fn uint128() -> TypeDescriptor {
    uint(u128::MAX)
}

fn structure(name: &str, fields: &[(&str, TypeDescriptor)]) -> TypeDescriptor {
    TypeDescriptor::Struct {
        name: name.to_owned(),
        elements: fields
            .iter()
            .map(|(field, ty)| StructField {
                name: (*field).to_owned(),
                field_type: ty.clone(),
            })
            .collect(),
    }
}

fn address(name: &str) -> TypeDescriptor {
    structure(name, &[("bytes", bytes32())])
}

fn either(left: TypeDescriptor, right: TypeDescriptor) -> TypeDescriptor {
    structure(
        "Either",
        &[
            ("is_left", TypeDescriptor::Boolean),
            ("left", left),
            ("right", right),
        ],
    )
}

fn maybe(of: TypeDescriptor) -> TypeDescriptor {
    structure(
        "Maybe",
        &[("is_some", TypeDescriptor::Boolean), ("value", of)],
    )
}

fn coin() -> TypeDescriptor {
    structure(
        "ShieldedCoinInfo",
        &[
            ("nonce", bytes32()),
            ("color", bytes32()),
            ("value", uint128()),
        ],
    )
}

fn qualified_coin() -> TypeDescriptor {
    structure(
        "QualifiedShieldedCoinInfo",
        &[
            ("nonce", bytes32()),
            ("color", bytes32()),
            ("value", uint128()),
            ("mt_index", uint64()),
        ],
    )
}

fn shielded_recipient() -> TypeDescriptor {
    either(address("ZswapCoinPublicKey"), address("ContractAddress"))
}

fn unshielded_recipient() -> TypeDescriptor {
    either(address("ContractAddress"), address("UserAddress"))
}

fn send_result() -> TypeDescriptor {
    structure(
        "ShieldedSendResult",
        &[("change", maybe(coin())), ("sent", coin())],
    )
}

fn unit() -> TypeDescriptor {
    TypeDescriptor::Tuple { types: Vec::new() }
}

/// The declared signature of the standard-library circuit `name`, when
/// it is one of these.
#[must_use]
pub fn signature(name: &str) -> Option<Sig> {
    let (args, result) = match name {
        "nativeToken" => (vec![], bytes32()),
        "tokenType" => (vec![bytes32(), address("ContractAddress")], bytes32()),
        "mintShieldedToken" => (
            vec![bytes32(), uint64(), bytes32(), shielded_recipient()],
            coin(),
        ),
        "evolveNonce" => (vec![uint128(), bytes32()], bytes32()),
        "shieldedBurnAddress" => (vec![], shielded_recipient()),
        "receiveShielded" => (vec![coin()], unit()),
        "sendShielded" => (
            vec![qualified_coin(), shielded_recipient(), uint128()],
            send_result(),
        ),
        "sendImmediateShielded" => (vec![coin(), shielded_recipient(), uint128()], send_result()),
        "mergeCoin" => (vec![qualified_coin(), qualified_coin()], coin()),
        "mergeCoinImmediate" => (vec![qualified_coin(), coin()], coin()),
        "downcastQualifiedCoin" => (vec![qualified_coin()], coin()),
        "upcastQualifiedCoin" => (vec![coin()], qualified_coin()),
        "coinCommitment" => (vec![coin(), shielded_recipient()], bytes32()),
        "coinNullifier" => (vec![coin(), address("ContractAddress")], bytes32()),
        "blockTimeLt" | "blockTimeGte" | "blockTimeGt" | "blockTimeLte" => {
            (vec![uint64()], TypeDescriptor::Boolean)
        }
        "mintUnshieldedToken" => (vec![bytes32(), uint64(), unshielded_recipient()], bytes32()),
        "sendUnshielded" => (vec![bytes32(), uint128(), unshielded_recipient()], unit()),
        "receiveUnshielded" => (vec![bytes32(), uint128()], unit()),
        "unshieldedBalance" => (vec![bytes32()], uint128()),
        "unshieldedBalanceLt"
        | "unshieldedBalanceGte"
        | "unshieldedBalanceGt"
        | "unshieldedBalanceLte" => (vec![bytes32(), uint128()], TypeDescriptor::Boolean),
        _ => return None,
    };
    Some(Sig { args, result })
}
