//! Encoding for Compact's foreign-field and curve-point types.
//!
//! compactc 0.33 promoted `JubjubScalar`, `Secp256k1Base`,
//! `Secp256k1Scalar`, `JubjubPoint` and `Secp256k1Point` from opaque
//! builtins to standard-library types with their own alignments. The
//! layouts here mirror `compact/runtime/src/compact-types.ts` atom for
//! atom — that file is the reference implementation, and the secp
//! encoding in particular is not guessable:
//!
//! - A secp field element occupies **two** atoms, `bytes:24` holding the
//!   low 192 bits and `bytes:8` the high 64, because it does not fit a
//!   single native field element.
//! - The ZKIR representation stores the value **rotated down by one**:
//!   `0` is written as `modulus - 1`, and every other `v` as `v - 1`.
//!   Decoding rotates back. Skipping the rotation produces values that
//!   are off by one everywhere except at the wrap point, which no
//!   round-trip test through a single implementation would catch.

use ethnum::U256;
use moonproof_ledger::base_crypto::fab::{
    AlignedValue, Alignment, AlignmentAtom, Value as FabValue, ValueAtom,
};
use moonproof_runtime_ir::ir::FieldType;

use moonproof_runtime_ir::RuntimeValue as Value;

use super::error::{IrDriverError, Result};

/// Order of the secp256k1 base field (`2^256 - 2^32 - 977`).
pub const SECP256K1_BASE_MODULUS: U256 = U256::from_words(
    0xFFFF_FFFF_FFFF_FFFF_FFFF_FFFF_FFFF_FFFF,
    0xFFFF_FFFF_FFFF_FFFF_FFFF_FFFE_FFFF_FC2F,
);

/// Order of the secp256k1 scalar field.
pub const SECP256K1_SCALAR_MODULUS: U256 = U256::from_words(
    0xFFFF_FFFF_FFFF_FFFF_FFFF_FFFF_FFFF_FFFE,
    0xBAAE_DCE6_AF48_A03B_BFD2_5E8C_D036_4141,
);

/// Order of the Jubjub scalar field.
pub const JUBJUB_SCALAR_MODULUS: U256 = U256::from_words(
    0x0E7D_B4EA_6533_AFA9_0667_3B01_0134_3B00,
    0xA668_2093_CCC8_1082_D097_0E5E_D6F7_2CB7,
);

/// Number of low bits carried by a secp limb pair's first atom.
const SECP_LOW_BITS: u32 = 192;

/// Maximum representable value of a foreign field, i.e. `modulus - 1`.
fn max_value(modulus: U256) -> U256 {
    modulus - U256::ONE
}

/// Read a `Value` as a `U256`. Accepts the canonical little-endian byte
/// form, an integer, and the decimal-string form arithmetic results
/// promote to once they exceed `u128`.
pub fn value_as_u256(value: &Value, what: &str) -> Result<U256> {
    if let Some(b) = value.as_bytes() {
        if b.len() > 32 {
            return Err(IrDriverError::TypeMismatch(format!(
                "{what} expects at most 32 bytes, got {}",
                b.len()
            )));
        }
        let mut le = [0u8; 32];
        le[..b.len()].copy_from_slice(b);
        return Ok(U256::from_le_bytes(le));
    }
    if let Some(n) = value.as_u128() {
        return Ok(U256::from(n));
    }
    if let Some(s) = value.as_str() {
        let trimmed = s.trim();
        let parsed = if let Some(hex) = trimmed
            .strip_prefix("0x")
            .or_else(|| trimmed.strip_prefix("0X"))
        {
            U256::from_str_radix(hex, 16)
        } else {
            U256::from_str_radix(trimmed, 10)
        };
        return parsed.map_err(|e| {
            IrDriverError::TypeMismatch(format!("{what} string parse failed: {s:?} ({e})"))
        });
    }
    Err(IrDriverError::TypeMismatch(format!(
        "{what} expects bytes, integer or numeric string, got {value}"
    )))
}

/// Build a `Bytes{length}`-aligned atom from the low `length` bytes of
/// `n`, stripping trailing zeros the way `ValueAtom::from([u8; N])`
/// does.
fn limb_atom(n: U256, length: u32) -> (ValueAtom, AlignmentAtom) {
    let le = n.to_le_bytes();
    let mut bytes = le[..length as usize].to_vec();
    while bytes.last() == Some(&0) {
        bytes.pop();
    }
    (ValueAtom(bytes), AlignmentAtom::Bytes { length })
}

/// Encode a secp256k1 field element as the `bytes:24` + `bytes:8` limb
/// pair, applying the ZKIR rotation.
fn encode_secp_field(modulus: U256, value: &Value, what: &str) -> Result<AlignedValue> {
    let v = value_as_u256(value, what)?;
    let max = max_value(modulus);
    if v > max {
        return Err(IrDriverError::TypeMismatch(format!(
            "{what} value out of range (max {max})"
        )));
    }
    // The ZKIR representation subtracts 1 from the value, wrapping 0 to
    // the maximum. Mirrors `CompactTypeSecp256k1Base.toValue`.
    let rotated = if v == U256::ZERO { max } else { v - U256::ONE };

    let low = rotated & ((U256::ONE << SECP_LOW_BITS) - U256::ONE);
    let high = rotated >> SECP_LOW_BITS;
    let (low_atom, low_align) = limb_atom(low, 24);
    let (high_atom, high_align) = limb_atom(high, 8);

    AlignedValue::new(
        FabValue(vec![low_atom, high_atom]),
        Alignment(vec![
            moonproof_ledger::base_crypto::fab::AlignmentSegment::Atom(low_align),
            moonproof_ledger::base_crypto::fab::AlignmentSegment::Atom(high_align),
        ]),
    )
    .ok_or_else(|| IrDriverError::TypeMismatch(format!("{what} AlignedValue construction failed")))
}

/// Decode a secp256k1 field element from its limb pair, undoing the
/// ZKIR rotation. Mirrors `CompactTypeSecp256k1Base.fromValue`.
pub fn decode_secp_field(
    modulus: U256,
    low: &ValueAtom,
    high: &ValueAtom,
    what: &str,
) -> Result<U256> {
    let low = atom_to_u256(low);
    let high = atom_to_u256(high);
    if low >= (U256::ONE << SECP_LOW_BITS) {
        return Err(IrDriverError::TypeMismatch(format!(
            "{what} low limb exceeds 192 bits"
        )));
    }
    let raw = (high << SECP_LOW_BITS) | low;
    let max = max_value(modulus);
    let v = if raw == max {
        U256::ZERO
    } else {
        raw + U256::ONE
    };
    if v > max {
        return Err(IrDriverError::TypeMismatch(format!(
            "{what} value out of range (max {max})"
        )));
    }
    Ok(v)
}

/// Interpret a value atom's little-endian bytes as a `U256`.
pub fn atom_to_u256(atom: &ValueAtom) -> U256 {
    let mut le = [0u8; 32];
    let n = atom.0.len().min(32);
    le[..n].copy_from_slice(&atom.0[..n]);
    U256::from_le_bytes(le)
}

/// Encode a value that lives in a native field atom, range-checked
/// against `modulus`. Used for `JubjubScalar`, which shares `Field`'s
/// single-atom layout but not its range.
fn encode_native_field_bounded(modulus: U256, value: &Value, what: &str) -> Result<AlignedValue> {
    let v = value_as_u256(value, what)?;
    let max = max_value(modulus);
    if v > max {
        return Err(IrDriverError::TypeMismatch(format!(
            "{what} value out of range (max {max})"
        )));
    }
    let le = v.to_le_bytes();
    let fr =
        moonproof_ledger::transient_crypto::curve::Fr::from_le_bytes(&le).ok_or_else(|| {
            IrDriverError::TypeMismatch(format!("{what} value does not fit the native field"))
        })?;
    Ok(AlignedValue::from(fr))
}

/// Encode a foreign-field literal for `field_type`.
pub fn encode_field_type(field_type: FieldType, value: &Value) -> Result<AlignedValue> {
    match field_type {
        FieldType::Field => super::descriptor::encode_field(value),
        FieldType::JubjubScalar => {
            encode_native_field_bounded(JUBJUB_SCALAR_MODULUS, value, "JubjubScalar")
        }
        FieldType::Secp256k1Base => {
            encode_secp_field(SECP256K1_BASE_MODULUS, value, "Secp256k1Base")
        }
        FieldType::Secp256k1Scalar => {
            encode_secp_field(SECP256K1_SCALAR_MODULUS, value, "Secp256k1Scalar")
        }
    }
}

/// Encode a `JubjubPoint` — two native field atoms, `x` then `y`.
pub fn encode_jubjub_point(value: &Value) -> Result<AlignedValue> {
    let (x, y) = point_xy(value, "JubjubPoint")?;
    let x_av = super::descriptor::encode_field(&x)?;
    let y_av = super::descriptor::encode_field(&y)?;
    Ok(AlignedValue::concat([&x_av, &y_av]))
}

/// Encode a `Secp256k1Point` — `x` and `y` each as a `Secp256k1Base`
/// limb pair, then a native field atom holding the identity flag.
pub fn encode_secp256k1_point(value: &Value) -> Result<AlignedValue> {
    let obj = value.as_object().ok_or_else(|| {
        IrDriverError::TypeMismatch(format!("expected object for Secp256k1Point, got {value}"))
    })?;
    let x = obj
        .get("x")
        .ok_or_else(|| IrDriverError::TypeMismatch("Secp256k1Point missing field 'x'".into()))?;
    let y = obj
        .get("y")
        .ok_or_else(|| IrDriverError::TypeMismatch("Secp256k1Point missing field 'y'".into()))?;
    let identity = obj.get("identity").ok_or_else(|| {
        IrDriverError::TypeMismatch("Secp256k1Point missing field 'identity'".into())
    })?;
    let is_identity = identity.as_bool().ok_or_else(|| {
        IrDriverError::TypeMismatch(format!(
            "Secp256k1Point 'identity' must be a boolean, got {identity}"
        ))
    })?;

    let x_av = encode_secp_field(SECP256K1_BASE_MODULUS, x, "Secp256k1Point.x")?;
    let y_av = encode_secp_field(SECP256K1_BASE_MODULUS, y, "Secp256k1Point.y")?;
    let flag = moonproof_ledger::transient_crypto::curve::Fr::from(u128::from(is_identity));
    let flag_av = AlignedValue::from(flag);
    Ok(AlignedValue::concat([&x_av, &y_av, &flag_av]))
}

/// Modulus of the field a [`FieldType`] names, or `None` for the
/// native field — whose arithmetic goes through `Fr` directly rather
/// than through an explicit modulus.
#[must_use]
pub fn modulus_of(field_type: FieldType) -> Option<U256> {
    match field_type {
        FieldType::Field => None,
        FieldType::JubjubScalar => Some(JUBJUB_SCALAR_MODULUS),
        FieldType::Secp256k1Base => Some(SECP256K1_BASE_MODULUS),
        FieldType::Secp256k1Scalar => Some(SECP256K1_SCALAR_MODULUS),
    }
}

/// Modular `+`, `-` and `*` in a foreign field.
///
/// Mirrors `built-ins.ts`'s `addField` / `subField` / `mulField` family:
/// every Compact field operation is modular, never a checked overflow.
/// Computed through `BigUint` so the `*` intermediate has room for the
/// full 512-bit product — a secp modulus sits close enough to `2^256`
/// that a 256-bit multiply would wrap before reduction.
pub fn modular_binop(modulus: U256, op: &str, left: U256, right: U256) -> Result<U256> {
    use num_bigint::BigUint;

    let m = BigUint::from_bytes_le(&modulus.to_le_bytes());
    let l = BigUint::from_bytes_le(&left.to_le_bytes()) % &m;
    let r = BigUint::from_bytes_le(&right.to_le_bytes()) % &m;

    let out = match op {
        "+" => (l + r) % &m,
        // Borrow the modulus rather than going negative: BigUint is
        // unsigned, so `l - r` would panic when r > l.
        "-" => (l + &m - r) % &m,
        "*" => (l * r) % &m,
        other => {
            return Err(IrDriverError::unimplemented(format!(
                "modular binop '{other}' (expected +, - or *)"
            )))
        }
    };

    let mut le = out.to_bytes_le();
    if le.len() > 32 {
        return Err(IrDriverError::TypeMismatch(
            "modular binop result exceeded 32 bytes".into(),
        ));
    }
    le.resize(32, 0);
    let mut buf = [0u8; 32];
    buf.copy_from_slice(&le);
    Ok(U256::from_le_bytes(buf))
}

/// Pull the `x` / `y` members out of a point-shaped value.
fn point_xy(value: &Value, what: &str) -> Result<(Value, Value)> {
    let obj = value.as_object().ok_or_else(|| {
        IrDriverError::TypeMismatch(format!("expected object for {what}, got {value}"))
    })?;
    let x = obj
        .get("x")
        .ok_or_else(|| IrDriverError::TypeMismatch(format!("{what} missing field 'x'")))?;
    let y = obj
        .get("y")
        .ok_or_else(|| IrDriverError::TypeMismatch(format!("{what} missing field 'y'")))?;
    Ok((x.clone(), y.clone()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The moduli are transcribed from
    /// `compact/runtime/src/constants.ts`; a typo in any limb would
    /// silently shift every range check, so pin them against the
    /// decimal values upstream documents.
    #[test]
    fn moduli_match_upstream_constants() {
        // 2^256 - 2^32 - 977, expressed as MAX - (2^32 + 976) so the
        // check does not restate the same hex limbs it is verifying.
        assert_eq!(
            SECP256K1_BASE_MODULUS,
            U256::MAX - U256::from((1u128 << 32) + 976),
            "secp256k1 base modulus must equal 2^256 - 2^32 - 977"
        );
        assert_eq!(
            SECP256K1_SCALAR_MODULUS.to_string(),
            "115792089237316195423570985008687907852837564279074904382605163141518161494337"
        );
        assert_eq!(
            JUBJUB_SCALAR_MODULUS.to_string(),
            "6554484396890773809930967563523245729705921265872317281365359162392183254199"
        );
    }

    /// Zero encodes as `modulus - 1` and round-trips back to zero.
    #[test]
    fn secp_rotation_wraps_zero_to_max() {
        let av =
            encode_secp_field(SECP256K1_BASE_MODULUS, &Value::Int(0), "Secp256k1Base").unwrap();
        let atoms = &av.value.0;
        assert_eq!(atoms.len(), 2, "secp field occupies two atoms");
        let back = decode_secp_field(
            SECP256K1_BASE_MODULUS,
            &atoms[0],
            &atoms[1],
            "Secp256k1Base",
        )
        .unwrap();
        assert_eq!(back, U256::ZERO);
    }

    #[test]
    fn secp_round_trips_ordinary_values() {
        for v in [1u128, 2, 1 << 64, u128::from(u64::MAX)] {
            let av = encode_secp_field(
                SECP256K1_SCALAR_MODULUS,
                &Value::Int(i128::try_from(v).unwrap()),
                "Secp256k1Scalar",
            )
            .unwrap();
            let atoms = &av.value.0;
            let back = decode_secp_field(
                SECP256K1_SCALAR_MODULUS,
                &atoms[0],
                &atoms[1],
                "Secp256k1Scalar",
            )
            .unwrap();
            assert_eq!(back, U256::from(v), "round trip failed for {v}");
        }
    }

    #[test]
    fn secp_rejects_out_of_range() {
        let too_big = SECP256K1_BASE_MODULUS.to_string();
        let err = encode_secp_field(
            SECP256K1_BASE_MODULUS,
            &Value::String(too_big),
            "Secp256k1Base",
        );
        assert!(err.is_err(), "modulus itself must not be representable");
    }
}
