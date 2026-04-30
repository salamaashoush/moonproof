//! Constant-table witness backend.

use std::collections::BTreeMap;

use moonproof_runtime::ir::error::{IrDriverError, Result};
use moonproof_runtime::ir::witnesses::{WitnessResult, Witnesses};
use serde_json::Value;

/// In-process witness backend that returns a fixed value for each
/// named witness.  Private state passes through unchanged.
///
/// Useful when:
/// - a witness reads a long-lived secret (registry's
///   `localSecretKey()`).
/// - the test driver wants to pin observable witness output without
///   spawning a child process.
#[derive(Debug, Clone, Default)]
pub struct ConstantWitnesses {
    table: BTreeMap<String, Value>,
}

impl ConstantWitnesses {
    /// Build a new constant table from `(name, value)` pairs.
    pub fn new(table: BTreeMap<String, Value>) -> Self {
        Self { table }
    }

    /// Register / overwrite one witness's constant return.
    pub fn insert(&mut self, name: impl Into<String>, value: Value) {
        self.table.insert(name.into(), value);
    }
}

impl Witnesses for ConstantWitnesses {
    fn invoke(
        &self,
        witness_name: &str,
        _args: &Value,
        private_state: &Value,
    ) -> Result<WitnessResult> {
        let observed = self.table.get(witness_name).cloned().ok_or_else(|| {
            IrDriverError::Witness(format!(
                "ConstantWitnesses has no entry for `{witness_name}` — pass --witness {witness_name}=<value>"
            ))
        })?;
        Ok(WitnessResult {
            observed,
            next_private_state: private_state.clone(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn returns_constant_and_passes_ps_through() {
        let mut table = ConstantWitnesses::default();
        table.insert("localCount", json!(42u64));
        let result = table
            .invoke("localCount", &json!([]), &json!({"k": "v"}))
            .unwrap();
        assert_eq!(result.observed, json!(42u64));
        assert_eq!(result.next_private_state, json!({"k": "v"}));
    }

    #[test]
    fn unknown_witness_errors_loudly() {
        let table = ConstantWitnesses::default();
        let err = table
            .invoke("missing", &json!([]), &json!(null))
            .unwrap_err();
        assert!(format!("{err}").contains("missing"));
    }
}
