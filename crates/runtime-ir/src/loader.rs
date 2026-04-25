//! Load + parse `runtime-ir.json` into typed [`crate::ir::RuntimeIr`].

use std::path::Path;

use crate::error::{IrError, Result};
use crate::ir::RuntimeIr;

/// The schema version this consumer understands.
pub const SUPPORTED_SCHEMA_VERSION: u32 = 1;

/// Parse a runtime-ir JSON string.
pub fn from_json_str(json: &str) -> Result<RuntimeIr> {
    let ir: RuntimeIr = serde_json::from_str(json)?;
    check_schema_version(&ir)?;
    Ok(ir)
}

/// Read + parse a runtime-ir JSON file.
pub fn from_path(path: impl AsRef<Path>) -> Result<RuntimeIr> {
    let bytes = std::fs::read(path.as_ref())?;
    let s = std::str::from_utf8(&bytes)
        .map_err(|e| IrError::Interp(format!("non-UTF-8 input: {e}")))?;
    from_json_str(s)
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
