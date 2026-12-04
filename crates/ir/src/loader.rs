//! Load + parse `contract.mpir` into typed [`crate::ir::MoonIr`].
//!
//! Wire format is RFC 8949 CBOR of the [`crate::ir`] types.

use std::path::Path;

use crate::error::{IrError, Result};
use crate::ir::MoonIr;

/// Canonical filename for a compiled Moonproof IR artifact inside a contract
/// build directory (`<out>/contract.mpir`).
pub const MOON_IR_FILENAME: &str = "contract.mpir";

/// The `MoonIr` schema version this build reads and writes. A
/// `contract.mpir` of any other version is refused; `moonproof build`
/// relifts it.
pub const SCHEMA_VERSION: u32 = 3;

/// Parse a `MoonIr` CBOR byte slice using the zero-copy single-pass decoder.
pub fn from_cbor_slice(bytes: &[u8]) -> Result<MoonIr> {
    let ir = crate::cbor_fast::decode_mpir_slice(bytes)?;
    check_schema_version(&ir)?;
    Ok(ir)
}

/// Encode a [`MoonIr`] into RFC 8949 CBOR bytes using the direct fast encoder.
#[must_use]
pub fn to_cbor_vec(ir: &MoonIr) -> Vec<u8> {
    crate::cbor_fast::encode_mpir_vec(ir)
}

/// Append a [`MoonIr`]'s RFC 8949 CBOR bytes into `out`.
pub fn write_cbor(ir: &MoonIr, out: &mut Vec<u8>) {
    crate::cbor_fast::encode_mpir_into(ir, out);
}

/// Read + parse a `MoonIr` CBOR file.
pub fn from_path(path: impl AsRef<Path>) -> Result<MoonIr> {
    let bytes = std::fs::read(path.as_ref())?;
    from_cbor_slice(&bytes)
}

fn check_schema_version(ir: &MoonIr) -> Result<()> {
    if ir.schema_version == SCHEMA_VERSION {
        Ok(())
    } else {
        Err(IrError::UnsupportedSchemaVersion {
            actual: ir.schema_version,
            supported: SCHEMA_VERSION,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ir_with_version(v: u32) -> MoonIr {
        let mut ir: MoonIr = serde_json::from_str(
            r#"{"schema-version":1,"compiler-version":"x","language-version":"x",
                "runtime-version":"x","constructor":{"arguments":[],"initial-state":
                {"kind":"null"},"init-ops":[],"register-operations":[],
                "body":{"stmt":"seq","items":[]}}}"#,
        )
        .expect("fixture parses");
        ir.schema_version = v;
        ir
    }

    #[test]
    fn reads_only_its_own_schema_version() {
        assert!(check_schema_version(&ir_with_version(SCHEMA_VERSION)).is_ok());
        for v in [SCHEMA_VERSION - 1, SCHEMA_VERSION + 1] {
            assert!(
                check_schema_version(&ir_with_version(v)).is_err(),
                "schema {v} must be refused"
            );
        }
    }
}
