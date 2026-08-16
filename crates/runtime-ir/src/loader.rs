//! Load + parse `runtime-ir.cbor` into typed [`crate::ir::RuntimeIr`].
//!
//! Wire format is RFC 8949 CBOR.  See the patched compactc fork's
//! `compiler/cbor.ss` and `compiler/runtime-ir-passes.ss` for the
//! emitter side; the schema itself is unchanged from the JSON era and
//! is documented in `compact/doc/runtime-ir.md`.

use std::io::{BufReader, Read};
use std::path::Path;

use crate::error::{IrError, Result};
use crate::ir::RuntimeIr;

/// The newest schema version this consumer understands.
///
/// 2 added the curve-typed fields and points, the operand type on the
/// arithmetic binops, the `cast-to-field` / `cast-from-field` / `emit`
/// expressions, and the `contracts` section — all of it additive, so a
/// schema-1 file still reads cleanly.
pub const SUPPORTED_SCHEMA_VERSION: u32 = 2;

/// The oldest schema version this consumer understands. Contracts
/// compiled by a pre-0.33 toolchain stay readable.
pub const MIN_SCHEMA_VERSION: u32 = 1;

/// Parse a runtime-ir CBOR byte slice.
pub fn from_cbor_slice(bytes: &[u8]) -> Result<RuntimeIr> {
    let ir: RuntimeIr =
        ciborium::de::from_reader(bytes).map_err(|e| IrError::Cbor(format!("{e}")))?;
    check_schema_version(&ir)?;
    Ok(ir)
}

/// Read + parse a runtime-ir CBOR file.
pub fn from_path(path: impl AsRef<Path>) -> Result<RuntimeIr> {
    let f = std::fs::File::open(path.as_ref())?;
    let mut r = BufReader::new(f);
    // Read the whole file once; ciborium's reader API allocates per
    // call anyway, and these IR blobs are small (< few hundred KB
    // even for big contracts -- counter is ~2 KB, election ~35 KB).
    let mut bytes = Vec::new();
    r.read_to_end(&mut bytes)?;
    from_cbor_slice(&bytes)
}

fn check_schema_version(ir: &RuntimeIr) -> Result<()> {
    if (MIN_SCHEMA_VERSION..=SUPPORTED_SCHEMA_VERSION).contains(&ir.schema_version) {
        Ok(())
    } else {
        Err(IrError::UnsupportedSchemaVersion {
            actual: ir.schema_version,
            supported: SUPPORTED_SCHEMA_VERSION,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ir_with_version(v: u32) -> RuntimeIr {
        let mut ir: RuntimeIr = serde_json::from_str(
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
    fn accepts_every_released_schema_version() {
        for v in MIN_SCHEMA_VERSION..=SUPPORTED_SCHEMA_VERSION {
            assert!(
                check_schema_version(&ir_with_version(v)).is_ok(),
                "schema {v} must stay readable"
            );
        }
    }

    #[test]
    fn rejects_a_newer_schema_than_this_build_knows() {
        let err = check_schema_version(&ir_with_version(SUPPORTED_SCHEMA_VERSION + 1));
        assert!(err.is_err(), "a future schema must not be read as if known");
    }
}
