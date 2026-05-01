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

/// The schema version this consumer understands.
pub const SUPPORTED_SCHEMA_VERSION: u32 = 1;

/// Parse a runtime-ir CBOR byte slice.
pub fn from_cbor_slice(bytes: &[u8]) -> Result<RuntimeIr> {
    let ir: RuntimeIr = ciborium::de::from_reader(bytes)
        .map_err(|e| IrError::Cbor(format!("{e}")))?;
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
    if ir.schema_version == SUPPORTED_SCHEMA_VERSION {
        Ok(())
    } else {
        Err(IrError::UnsupportedSchemaVersion {
            actual: ir.schema_version,
            supported: SUPPORTED_SCHEMA_VERSION,
        })
    }
}
