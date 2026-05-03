//! JSON decoders for the named types in [`crate::types`]. Mirrors
//! the `Descriptor.fromValue` exports in compactc's
//! `compact/runtime/src/compact-types.ts`, but operates on the JSON
//! shape `runtime::ledger` emits rather than raw `ocrt.Value`
//! atoms.
//!
//! JSON shapes (set by `crates/runtime/src/ir/descriptor.rs`):
//!
//! - Bytes<N> / Field / Opaque<Uint8Array>: hex string.
//! - Field: 32-byte little-endian hex (BLS scalar `Fr` repr).
//! - Boolean: JSON bool.
//! - Uint<…>: JSON number when ≤ 2^53, JSON string otherwise.
//! - Struct: JSON object keyed by field name.
//! - Enum: JSON string (variant name).

use serde_json::Value;

use crate::decode::{
    as_bool, as_hex_array, as_object, as_u128, as_uint, object_field, DecodeError, DecodeResult,
};
use crate::types::{
    ContractAddress, JubjubPoint, MerkleTreeDigest, MerkleTreePath, MerkleTreePathEntry, Recipient,
    ShieldedCoinInfo, ShieldedCoinRecipient, ZswapCoinPublicKey,
};

/// Decode a `Field`-typed value into the 32-byte little-endian
/// representation `Fr` uses on-chain. Runtime emits Field as a
/// 32-byte LE hex string; this is the no-op re-parse.
pub fn decode_field(v: &Value) -> DecodeResult<[u8; 32]> {
    as_hex_array::<32>(v)
}

/// Mirrors `CompactTypeJubjubPoint.fromValue` against the JSON
/// projection.
pub fn decode_jubjub_point(v: &Value) -> DecodeResult<JubjubPoint> {
    let obj = as_object(v)?;
    Ok(JubjubPoint {
        x: decode_field(object_field(obj, "x")?)?,
        y: decode_field(object_field(obj, "y")?)?,
    })
}

/// Mirrors `CompactTypeMerkleTreeDigest.fromValue`. Accepts either
/// a bare hex string (`"deadbeef…"`) or `{ "field": "<hex>" }`.
pub fn decode_merkle_tree_digest(v: &Value) -> DecodeResult<MerkleTreeDigest> {
    if v.is_string() {
        return Ok(MerkleTreeDigest {
            field: decode_field(v)?,
        });
    }
    let obj = as_object(v)?;
    Ok(MerkleTreeDigest {
        field: decode_field(object_field(obj, "field")?)?,
    })
}

/// Mirrors `CompactTypeMerkleTreePathEntry.fromValue`.
pub fn decode_merkle_tree_path_entry(v: &Value) -> DecodeResult<MerkleTreePathEntry> {
    let obj = as_object(v)?;
    Ok(MerkleTreePathEntry {
        sibling: decode_merkle_tree_digest(object_field(obj, "sibling")?)?,
        goes_left: as_bool(object_field(obj, "goes_left")?)?,
    })
}

/// Mirrors `CompactTypeMerkleTreePath.fromValue`.
pub fn decode_merkle_tree_path<A, F>(
    v: &Value,
    decode_leaf: F,
) -> DecodeResult<MerkleTreePath<A>>
where
    F: FnOnce(&Value) -> DecodeResult<A>,
{
    let obj = as_object(v)?;
    let leaf = decode_leaf(object_field(obj, "leaf")?)?;
    let path_raw = object_field(obj, "path")?;
    let arr = match path_raw {
        Value::Array(a) => a,
        other => {
            return Err(DecodeError::new(format!(
                "expected MerkleTreePath.path to be an array, got {}",
                serde_json::to_string(other).unwrap_or_default()
            )));
        }
    };
    let mut path = Vec::with_capacity(arr.len());
    for entry in arr {
        path.push(decode_merkle_tree_path_entry(entry)?);
    }
    Ok(MerkleTreePath { leaf, path })
}

pub fn decode_zswap_coin_public_key(v: &Value) -> DecodeResult<ZswapCoinPublicKey> {
    let obj = as_object(v)?;
    Ok(ZswapCoinPublicKey {
        bytes: as_hex_array::<32>(object_field(obj, "bytes")?)?,
    })
}

pub fn decode_contract_address(v: &Value) -> DecodeResult<ContractAddress> {
    let obj = as_object(v)?;
    Ok(ContractAddress {
        bytes: as_hex_array::<32>(object_field(obj, "bytes")?)?,
    })
}

pub fn decode_shielded_coin_info(v: &Value) -> DecodeResult<ShieldedCoinInfo> {
    let obj = as_object(v)?;
    Ok(ShieldedCoinInfo {
        nonce: as_hex_array::<32>(object_field(obj, "nonce")?)?,
        color: as_hex_array::<32>(object_field(obj, "color")?)?,
        value: as_u128(object_field(obj, "value")?)?,
    })
}

pub fn decode_shielded_coin_recipient(v: &Value) -> DecodeResult<ShieldedCoinRecipient> {
    let obj = as_object(v)?;
    Ok(ShieldedCoinRecipient {
        is_left: as_bool(object_field(obj, "is_left")?)?,
        left: decode_zswap_coin_public_key(object_field(obj, "left")?)?,
        right: decode_contract_address(object_field(obj, "right")?)?,
    })
}

pub fn decode_recipient(v: &Value) -> DecodeResult<Recipient> {
    let obj = as_object(v)?;
    Ok(Recipient {
        is_left: as_bool(object_field(obj, "is_left")?)?,
        left: decode_zswap_coin_public_key(object_field(obj, "left")?)?,
        right: decode_contract_address(object_field(obj, "right")?)?,
    })
}

/// Helper: decode a `Uint<…>` value into the picked Rust integer
/// type. Re-export of [`crate::decode::as_uint`] under a name that
/// matches the `Descriptor.fromValue` upstream convention.
#[inline]
pub fn decode_uint<T>(v: &Value) -> DecodeResult<T>
where
    T: TryFrom<u128>,
    <T as TryFrom<u128>>::Error: std::fmt::Display,
{
    as_uint::<T>(v)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn field_round_trips_le_hex() {
        let hex = "0102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f20";
        let bytes = decode_field(&json!(hex)).unwrap();
        assert_eq!(bytes[0], 0x01);
        assert_eq!(bytes[31], 0x20);
    }

    #[test]
    fn jubjub_point_decodes() {
        let p = decode_jubjub_point(&json!({
            "x": "00".repeat(32),
            "y": "01".to_owned() + &"00".repeat(31),
        }))
        .unwrap();
        assert_eq!(p.x, [0u8; 32]);
        assert_eq!(p.y[0], 1);
    }

    #[test]
    fn merkle_tree_digest_accepts_both_shapes() {
        let bare = decode_merkle_tree_digest(&json!("ff".repeat(32))).unwrap();
        assert_eq!(bare.field[0], 0xff);
        let wrapped =
            decode_merkle_tree_digest(&json!({"field": "ff".repeat(32)})).unwrap();
        assert_eq!(wrapped.field[0], 0xff);
    }

    #[test]
    fn shielded_coin_info_decodes() {
        let v = json!({
            "nonce": "00".repeat(32),
            "color": "00".repeat(32),
            "value": "1234567890",
        });
        let coin = decode_shielded_coin_info(&v).unwrap();
        assert_eq!(coin.value, 1234567890);
    }

    #[test]
    fn recipient_decodes() {
        let v = json!({
            "is_left": true,
            "left":  { "bytes": "00".repeat(32) },
            "right": { "bytes": "11".repeat(32) },
        });
        let r = decode_recipient(&v).unwrap();
        assert!(r.is_left);
        assert_eq!(r.right.bytes[0], 0x11);
    }
}
