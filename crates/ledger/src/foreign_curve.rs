//! Point arithmetic on the foreign curves Compact exposes: secp256k1,
//! secp256r1 (P-256) and Curve25519 in Edwards form.
//!
//! Points cross this boundary as affine coordinates in little-endian
//! bytes, so callers on either ledger generation see one API. The
//! arithmetic is ZKIR v3's own off-circuit implementation, the values
//! the prover recomputes in-circuit; ledger 8 has no ZKIR v3, and every
//! operation there fails with [`ForeignCurveError`].

/// A curve whose points Compact can compute with off the native field.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ForeignCurve {
    Secp256k1,
    Secp256r1,
    Curve25519,
}

/// A point in affine coordinates, each a little-endian base-field
/// element. `None` is the point at infinity of a Weierstrass curve;
/// Curve25519's identity is the ordinary point `(0, 1)`.
pub type AffinePoint = Option<([u8; 32], [u8; 32])>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForeignCurveError(pub String);

impl std::fmt::Display for ForeignCurveError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ForeignCurveError {}

pub type Result<T> = std::result::Result<T, ForeignCurveError>;

/// `a + b`.
///
/// # Errors
///
/// When either point is not on the curve, or on ledger 8.
pub fn add(curve: ForeignCurve, a: &AffinePoint, b: &AffinePoint) -> Result<AffinePoint> {
    imp::add(curve, a, b)
}

/// `scalar * p`, `scalar` a little-endian element of the curve's
/// scalar field.
///
/// # Errors
///
/// When the point is not on the curve, or on ledger 8.
pub fn mul(curve: ForeignCurve, p: &AffinePoint, scalar: &[u8; 32]) -> Result<AffinePoint> {
    imp::mul(curve, p, scalar)
}

/// `scalar * G` for the curve's standard generator.
///
/// # Errors
///
/// On ledger 8.
pub fn mul_generator(curve: ForeignCurve, scalar: &[u8; 32]) -> Result<AffinePoint> {
    imp::mul_generator(curve, scalar)
}

/// Decode a point from its canonical compressed byte representation:
/// 33-byte SEC1 compressed for secp256k1 / secp256r1 (33 zero bytes for
/// identity), or 32-byte RFC 8032 compressed for Curve25519.
///
/// # Errors
///
/// When `bytes` is not a canonical compressed point encoding on `curve`,
/// or on ledger 8.
pub fn from_bytes(curve: ForeignCurve, bytes: &[u8]) -> Result<AffinePoint> {
    imp::from_bytes(curve, bytes)
}

/// Encode a point into its canonical compressed byte representation.
///
/// # Errors
///
/// When `point` is not on `curve`, or on ledger 8.
pub fn to_bytes(curve: ForeignCurve, point: &AffinePoint) -> Result<Vec<u8>> {
    imp::to_bytes(curve, point)
}

#[cfg(not(feature = "ledger8"))]
mod imp {
    use super::{AffinePoint, ForeignCurve, ForeignCurveError, Result};
    use crate::zkir_v3::ir_instructions::{
        add::add_offcircuit, ec_mul::ec_mul_offcircuit, from_bytes::from_bytes_offcircuit,
        from_coordinates::from_coordinates_offcircuit,
        into_coordinates::into_coordinates_offcircuit, neg::neg_offcircuit,
        to_bytes::to_bytes_offcircuit,
    };
    use crate::zkir_v3::ir_types::{IrType, IrValue};

    fn err(e: impl std::fmt::Display) -> ForeignCurveError {
        ForeignCurveError(e.to_string())
    }

    fn base_type(curve: ForeignCurve) -> IrType {
        match curve {
            ForeignCurve::Secp256k1 => IrType::Secp256k1Base,
            ForeignCurve::Secp256r1 => IrType::Secp256r1Base,
            ForeignCurve::Curve25519 => IrType::Curve25519Base,
        }
    }

    fn scalar_type(curve: ForeignCurve) -> IrType {
        match curve {
            ForeignCurve::Secp256k1 => IrType::Secp256k1Scalar,
            ForeignCurve::Secp256r1 => IrType::Secp256r1Scalar,
            ForeignCurve::Curve25519 => IrType::Curve25519Scalar,
        }
    }

    fn point_type(curve: ForeignCurve) -> IrType {
        match curve {
            ForeignCurve::Secp256k1 => IrType::Secp256k1Point,
            ForeignCurve::Secp256r1 => IrType::Secp256r1Point,
            ForeignCurve::Curve25519 => IrType::Curve25519Point,
        }
    }

    /// A big-endian hex constant as little-endian bytes.
    fn le_from_be_hex(hex: &str) -> [u8; 32] {
        let mut out = [0u8; 32];
        for (i, pair) in hex.as_bytes().chunks(2).rev().enumerate() {
            let nibble = |c: u8| match c {
                b'0'..=b'9' => c - b'0',
                b'a'..=b'f' => c - b'a' + 10,
                _ => unreachable!("generator constants are lowercase hex"),
            };
            out[i] = (nibble(pair[0]) << 4) | nibble(pair[1]);
        }
        out
    }

    /// The standard generators: SEC 2's for secp256k1, FIPS 186's for
    /// P-256, and RFC 8032's base point for Curve25519.
    fn generator(curve: ForeignCurve) -> Result<IrValue> {
        let (x, y) = match curve {
            ForeignCurve::Secp256k1 => (
                "79be667ef9dcbbac55a06295ce870b07029bfcdb2dce28d959f2815b16f81798",
                "483ada7726a3c4655da4fbfc0e1108a8fd17b448a68554199c47d08ffb10d4b8",
            ),
            ForeignCurve::Secp256r1 => (
                "6b17d1f2e12c4247f8bce6e563a440f277037d812deb33a0f4a13945d898c296",
                "4fe342e2fe1a7f9b8ee7eb4a7c0f9e162bce33576b315ececbb6406837bf51f5",
            ),
            ForeignCurve::Curve25519 => (
                "216936d3cd6e53fec0a4e231fdd6dc5c692cc7609525a7b2c9562d608f25d51a",
                "6666666666666666666666666666666666666666666666666666666666666658",
            ),
        };
        point_from_coordinates(curve, &le_from_be_hex(x), &le_from_be_hex(y))
    }

    fn point_from_coordinates(curve: ForeignCurve, x: &[u8; 32], y: &[u8; 32]) -> Result<IrValue> {
        let base = base_type(curve);
        let x = from_bytes_offcircuit(&base, x).map_err(err)?;
        let y = from_bytes_offcircuit(&base, y).map_err(err)?;
        from_coordinates_offcircuit(&x, &y).map_err(err)
    }

    /// The Weierstrass point at infinity, which has no coordinates to
    /// build it from: `G + (-G)`.
    fn infinity(curve: ForeignCurve) -> Result<IrValue> {
        let g = generator(curve)?;
        add_offcircuit(&g, &neg_offcircuit(&g).map_err(err)?).map_err(err)
    }

    fn to_ir(curve: ForeignCurve, p: &AffinePoint) -> Result<IrValue> {
        match (curve, p) {
            (ForeignCurve::Curve25519, None) => Err(ForeignCurveError(
                "Curve25519 has no point at infinity; its identity is (0, 1)".into(),
            )),
            (_, None) => infinity(curve),
            (_, Some((x, y))) => point_from_coordinates(curve, x, y),
        }
    }

    fn le32(v: &IrValue) -> Result<[u8; 32]> {
        let IrValue::Bytes(bytes) = to_bytes_offcircuit(v).map_err(err)? else {
            return Err(ForeignCurveError(
                "coordinate did not encode to bytes".into(),
            ));
        };
        bytes.try_into().map_err(|b: Vec<u8>| {
            ForeignCurveError(format!("coordinate encoded to {} bytes", b.len()))
        })
    }

    fn from_ir(curve: ForeignCurve, p: &IrValue) -> Result<AffinePoint> {
        if curve != ForeignCurve::Curve25519 && *p == infinity(curve)? {
            return Ok(None);
        }
        let (x, y) = into_coordinates_offcircuit(p).map_err(err)?;
        Ok(Some((le32(&x)?, le32(&y)?)))
    }

    pub(super) fn add(
        curve: ForeignCurve,
        a: &AffinePoint,
        b: &AffinePoint,
    ) -> Result<AffinePoint> {
        let sum = add_offcircuit(&to_ir(curve, a)?, &to_ir(curve, b)?).map_err(err)?;
        from_ir(curve, &sum)
    }

    pub(super) fn mul(
        curve: ForeignCurve,
        p: &AffinePoint,
        scalar: &[u8; 32],
    ) -> Result<AffinePoint> {
        let s = from_bytes_offcircuit(&scalar_type(curve), scalar).map_err(err)?;
        let product = ec_mul_offcircuit(&to_ir(curve, p)?, &s).map_err(err)?;
        from_ir(curve, &product)
    }

    pub(super) fn mul_generator(curve: ForeignCurve, scalar: &[u8; 32]) -> Result<AffinePoint> {
        let s = from_bytes_offcircuit(&scalar_type(curve), scalar).map_err(err)?;
        let product = ec_mul_offcircuit(&generator(curve)?, &s).map_err(err)?;
        from_ir(curve, &product)
    }

    pub(super) fn from_bytes(curve: ForeignCurve, bytes: &[u8]) -> Result<AffinePoint> {
        let pt = from_bytes_offcircuit(&point_type(curve), bytes).map_err(err)?;
        from_ir(curve, &pt)
    }

    pub(super) fn to_bytes(curve: ForeignCurve, point: &AffinePoint) -> Result<Vec<u8>> {
        let ir = to_ir(curve, point)?;
        let IrValue::Bytes(bytes) = to_bytes_offcircuit(&ir).map_err(err)? else {
            return Err(ForeignCurveError("point did not encode to bytes".into()));
        };
        Ok(bytes)
    }
}

#[cfg(feature = "ledger8")]
mod imp {
    use super::{AffinePoint, ForeignCurve, ForeignCurveError, Result};

    fn unsupported(curve: ForeignCurve) -> ForeignCurveError {
        ForeignCurveError(format!(
            "{curve:?} point arithmetic needs ZKIR v3, which ledger 8 does not have"
        ))
    }

    pub(super) fn add(
        curve: ForeignCurve,
        _: &AffinePoint,
        _: &AffinePoint,
    ) -> Result<AffinePoint> {
        Err(unsupported(curve))
    }

    pub(super) fn mul(curve: ForeignCurve, _: &AffinePoint, _: &[u8; 32]) -> Result<AffinePoint> {
        Err(unsupported(curve))
    }

    pub(super) fn mul_generator(curve: ForeignCurve, _: &[u8; 32]) -> Result<AffinePoint> {
        Err(unsupported(curve))
    }

    pub(super) fn from_bytes(curve: ForeignCurve, _: &[u8]) -> Result<AffinePoint> {
        Err(unsupported(curve))
    }

    pub(super) fn to_bytes(curve: ForeignCurve, _: &AffinePoint) -> Result<Vec<u8>> {
        Err(unsupported(curve))
    }
}
