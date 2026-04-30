//! `<name>.ir.lock.json` — committed structural snapshot of one
//! contract's typed IR.  `moonproof codegen --check` compares the
//! about-to-emit shape against this snapshot and reports per-circuit
//! / per-witness / per-ledger-field changes.
//!
//! Stored as JSON for readable diffs; one file per contract sits next
//! to the generated source.  Schema-version is bumped when the
//! snapshot's shape changes.

use std::collections::BTreeMap;

use indexmap::IndexMap;
use serde::{Deserialize, Serialize};

use crate::ir::TypedContractIR;
use crate::types::{BindingKind, RustBinding};

pub const LOCK_SCHEMA_VERSION: u32 = 1;

/// Top-level structural snapshot.  Round-trips through serde for
/// stable diffs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IrLock {
    pub schema_version: u32,
    pub contract_name: String,
    pub compiler_version: String,
    pub language_version: String,
    pub runtime_version: String,
    pub register_operations: Vec<String>,
    pub circuits: Vec<CircuitLock>,
    pub ledger: Vec<LedgerLock>,
    pub witnesses: Vec<WitnessLock>,
    /// Per-descriptor rendered Rust binding — captures type-mapping
    /// drift across compactc bumps.
    pub descriptor_bindings: BTreeMap<String, String>,
    /// Per-circuit content-addressed digests from `manifest.toml`.
    pub manifest_digests: BTreeMap<String, ManifestDigests>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CircuitLock {
    pub name: String,
    pub exported: bool,
    pub proof: bool,
    pub arguments: Vec<ArgLock>,
    pub result_type: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArgLock {
    pub name: String,
    pub binding: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LedgerLock {
    pub name: String,
    pub storage: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WitnessLock {
    pub name: String,
    pub arguments: Vec<ArgLock>,
    pub result_type: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ManifestDigests {
    pub verifier_sha256: Option<String>,
    pub prover_sha256: Option<String>,
    pub zkir_sha256: Option<String>,
}

impl IrLock {
    /// Build a snapshot from a typed contract IR.
    #[must_use]
    pub fn from_typed(typed: &TypedContractIR) -> Self {
        let circuits = typed
            .runtime_ir
            .circuits
            .iter()
            .map(|c| CircuitLock {
                name: c.name.clone(),
                exported: c.exported,
                proof: c.proof,
                arguments: c
                    .arguments
                    .iter()
                    .map(|a| ArgLock {
                        name: a.name.clone(),
                        binding: render_arg_binding(&a.arg_type, &typed.descriptor_bindings),
                    })
                    .collect(),
                result_type: render_arg_binding(&c.result_type, &typed.descriptor_bindings),
            })
            .collect();
        let ledger = typed
            .runtime_ir
            .ledger
            .iter()
            .map(|f| LedgerLock {
                name: f.name.clone(),
                storage: extract_storage_name(&f.storage),
            })
            .collect();
        let witnesses = typed
            .runtime_ir
            .witnesses
            .iter()
            .map(|w| WitnessLock {
                name: w.name.clone(),
                arguments: w
                    .arguments
                    .iter()
                    .map(|a| ArgLock {
                        name: a.name.clone(),
                        binding: render_arg_binding(&a.arg_type, &typed.descriptor_bindings),
                    })
                    .collect(),
                result_type: render_arg_binding(&w.result_type, &typed.descriptor_bindings),
            })
            .collect();
        let descriptor_bindings = typed
            .descriptor_bindings
            .iter()
            .map(|(id, b)| (id.clone(), b.rendered.clone()))
            .collect();
        let mut manifest_digests: BTreeMap<String, ManifestDigests> = BTreeMap::new();
        for (circuit, e) in &typed.manifest.verifier_keys {
            manifest_digests
                .entry(circuit.clone())
                .or_default()
                .verifier_sha256 = Some(e.sha256.clone());
        }
        for (circuit, e) in &typed.manifest.prover_keys {
            manifest_digests
                .entry(circuit.clone())
                .or_default()
                .prover_sha256 = Some(e.sha256.clone());
        }
        for (circuit, e) in &typed.manifest.zkir {
            manifest_digests
                .entry(circuit.clone())
                .or_default()
                .zkir_sha256 = Some(e.sha256.clone());
        }
        IrLock {
            schema_version: LOCK_SCHEMA_VERSION,
            contract_name: typed.contract_name.clone(),
            compiler_version: typed.runtime_ir.compiler_version.clone(),
            language_version: typed.runtime_ir.language_version.clone(),
            runtime_version: typed.runtime_ir.runtime_version.clone(),
            register_operations: typed.runtime_ir.constructor.register_operations.clone(),
            circuits,
            ledger,
            witnesses,
            descriptor_bindings,
            manifest_digests,
        }
    }

    /// Pretty JSON for committing.
    pub fn to_json_string(&self) -> serde_json::Result<String> {
        serde_json::to_string_pretty(self)
    }

    pub fn from_json_str(s: &str) -> serde_json::Result<Self> {
        serde_json::from_str(s)
    }
}

/// One change between two snapshots.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub enum LockChange {
    /// A new construct appeared.
    Added { kind: &'static str, name: String },
    /// A previously-present construct vanished.
    Removed { kind: &'static str, name: String },
    /// A construct's shape changed.
    Modified {
        kind: &'static str,
        name: String,
        before: String,
        after: String,
    },
}

impl LockChange {
    /// Whether this change is potentially breaking for downstream
    /// callers (added witness, narrowed type, removed circuit).
    #[must_use]
    pub fn is_potentially_breaking(&self) -> bool {
        match self {
            LockChange::Added { kind, .. } => *kind == "witness" || *kind == "circuit-arg",
            LockChange::Removed { .. } => true,
            LockChange::Modified { kind, .. } => {
                *kind == "circuit-arg" || *kind == "circuit-result" || *kind == "ledger-storage"
            }
        }
    }

    pub fn render(&self) -> String {
        match self {
            LockChange::Added { kind, name } => format!("+ {kind}: {name}"),
            LockChange::Removed { kind, name } => format!("- {kind}: {name}"),
            LockChange::Modified {
                kind,
                name,
                before,
                after,
            } => format!("~ {kind}: {name}: {before} -> {after}"),
        }
    }
}

/// Diff `old` against `new`.  Empty result means no structural drift.
#[must_use]
pub fn diff(old: &IrLock, new: &IrLock) -> Vec<LockChange> {
    let mut changes = Vec::new();

    let old_circuits: BTreeMap<&str, &CircuitLock> =
        old.circuits.iter().map(|c| (c.name.as_str(), c)).collect();
    let new_circuits: BTreeMap<&str, &CircuitLock> =
        new.circuits.iter().map(|c| (c.name.as_str(), c)).collect();
    for name in old_circuits.keys() {
        if !new_circuits.contains_key(name) {
            changes.push(LockChange::Removed {
                kind: "circuit",
                name: (*name).to_owned(),
            });
        }
    }
    for (name, new_c) in &new_circuits {
        match old_circuits.get(name) {
            None => changes.push(LockChange::Added {
                kind: "circuit",
                name: (*name).to_owned(),
            }),
            Some(old_c) => {
                if old_c.result_type != new_c.result_type {
                    changes.push(LockChange::Modified {
                        kind: "circuit-result",
                        name: (*name).to_owned(),
                        before: old_c.result_type.clone(),
                        after: new_c.result_type.clone(),
                    });
                }
                let old_args: BTreeMap<&str, &ArgLock> = old_c
                    .arguments
                    .iter()
                    .map(|a| (a.name.as_str(), a))
                    .collect();
                let new_args: BTreeMap<&str, &ArgLock> = new_c
                    .arguments
                    .iter()
                    .map(|a| (a.name.as_str(), a))
                    .collect();
                for arg_name in old_args.keys() {
                    if !new_args.contains_key(arg_name) {
                        changes.push(LockChange::Removed {
                            kind: "circuit-arg",
                            name: format!("{name}.{arg_name}"),
                        });
                    }
                }
                for (arg_name, new_a) in &new_args {
                    match old_args.get(arg_name) {
                        None => changes.push(LockChange::Added {
                            kind: "circuit-arg",
                            name: format!("{name}.{arg_name}"),
                        }),
                        Some(old_a) if old_a.binding != new_a.binding => {
                            changes.push(LockChange::Modified {
                                kind: "circuit-arg",
                                name: format!("{name}.{arg_name}"),
                                before: old_a.binding.clone(),
                                after: new_a.binding.clone(),
                            });
                        }
                        _ => {}
                    }
                }
            }
        }
    }

    let old_ledger: BTreeMap<&str, &LedgerLock> =
        old.ledger.iter().map(|l| (l.name.as_str(), l)).collect();
    let new_ledger: BTreeMap<&str, &LedgerLock> =
        new.ledger.iter().map(|l| (l.name.as_str(), l)).collect();
    for name in old_ledger.keys() {
        if !new_ledger.contains_key(name) {
            changes.push(LockChange::Removed {
                kind: "ledger",
                name: (*name).to_owned(),
            });
        }
    }
    for (name, new_l) in &new_ledger {
        match old_ledger.get(name) {
            None => changes.push(LockChange::Added {
                kind: "ledger",
                name: (*name).to_owned(),
            }),
            Some(old_l) if old_l.storage != new_l.storage => {
                changes.push(LockChange::Modified {
                    kind: "ledger-storage",
                    name: (*name).to_owned(),
                    before: old_l.storage.clone(),
                    after: new_l.storage.clone(),
                });
            }
            _ => {}
        }
    }

    let old_witness: BTreeMap<&str, &WitnessLock> =
        old.witnesses.iter().map(|w| (w.name.as_str(), w)).collect();
    let new_witness: BTreeMap<&str, &WitnessLock> =
        new.witnesses.iter().map(|w| (w.name.as_str(), w)).collect();
    for name in old_witness.keys() {
        if !new_witness.contains_key(name) {
            changes.push(LockChange::Removed {
                kind: "witness",
                name: (*name).to_owned(),
            });
        }
    }
    for (name, new_w) in &new_witness {
        match old_witness.get(name) {
            None => changes.push(LockChange::Added {
                kind: "witness",
                name: (*name).to_owned(),
            }),
            Some(old_w) if old_w.result_type != new_w.result_type => {
                changes.push(LockChange::Modified {
                    kind: "witness-result",
                    name: (*name).to_owned(),
                    before: old_w.result_type.clone(),
                    after: new_w.result_type.clone(),
                });
            }
            _ => {}
        }
    }

    changes
}

fn render_arg_binding(
    desc: &moonproof_runtime_ir::ir::TypeDescriptor,
    table: &IndexMap<String, RustBinding>,
) -> String {
    // Try to find the descriptor by structural-equal lookup against
    // the contract's descriptor table; failing that, fall back to a
    // fresh resolver invocation.
    let _ = table; // descriptor-id lookup would require IR ids on
                   // arguments; the IR doesn't carry those.  Re-run
                   // the resolver against the argument's descriptor
                   // — output is canonical for the table version.
    let table = crate::types::TypesTable::load();
    let mut resolver = crate::types::Resolver::new(&table);
    match resolver.resolve("arg", desc) {
        Ok(b) => match b.kind {
            BindingKind::Struct(d) => d.canonical_name,
            BindingKind::Enum(d) => d.canonical_name,
            _ => b.rendered,
        },
        Err(e) => format!("<unresolved: {e}>"),
    }
}

fn extract_storage_name(value: &serde_json::Value) -> String {
    match value {
        serde_json::Value::Object(o) => o
            .get("storage")
            .and_then(|v| v.as_str())
            .map(|s| s.to_owned())
            .unwrap_or_else(|| "Unknown".to_owned()),
        serde_json::Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn empty_lock(name: &str) -> IrLock {
        IrLock {
            schema_version: LOCK_SCHEMA_VERSION,
            contract_name: name.into(),
            compiler_version: "0.0.0".into(),
            language_version: "0.0.0".into(),
            runtime_version: "0.0.0".into(),
            register_operations: vec![],
            circuits: vec![],
            ledger: vec![],
            witnesses: vec![],
            descriptor_bindings: BTreeMap::new(),
            manifest_digests: BTreeMap::new(),
        }
    }

    #[test]
    fn no_changes_for_identical_locks() {
        let a = empty_lock("counter");
        assert!(diff(&a, &a.clone()).is_empty());
    }

    #[test]
    fn detects_added_circuit() {
        let a = empty_lock("counter");
        let mut b = empty_lock("counter");
        b.circuits.push(CircuitLock {
            name: "increment".into(),
            exported: true,
            proof: true,
            arguments: vec![],
            result_type: "()".into(),
        });
        let changes = diff(&a, &b);
        assert_eq!(changes.len(), 1);
        assert!(matches!(
            changes[0],
            LockChange::Added {
                kind: "circuit",
                ..
            }
        ));
        let _ = a;
    }

    #[test]
    fn detects_added_witness_as_potentially_breaking() {
        let a = empty_lock("counter");
        let mut b = empty_lock("counter");
        b.witnesses.push(WitnessLock {
            name: "localCount".into(),
            arguments: vec![],
            result_type: "u64".into(),
        });
        let changes = diff(&a, &b);
        assert!(changes[0].is_potentially_breaking());
    }

    #[test]
    fn detects_circuit_arg_type_narrowing() {
        let mut a = empty_lock("registry");
        let mut b = empty_lock("registry");
        a.circuits.push(CircuitLock {
            name: "incrementBy".into(),
            exported: true,
            proof: true,
            arguments: vec![ArgLock {
                name: "amount".into(),
                binding: "u64".into(),
            }],
            result_type: "u64".into(),
        });
        b.circuits.push(CircuitLock {
            name: "incrementBy".into(),
            exported: true,
            proof: true,
            arguments: vec![ArgLock {
                name: "amount".into(),
                binding: "u16".into(),
            }],
            result_type: "u64".into(),
        });
        let changes = diff(&a, &b);
        assert_eq!(changes.len(), 1);
        assert!(matches!(
            changes[0],
            LockChange::Modified {
                kind: "circuit-arg",
                ..
            }
        ));
        assert!(changes[0].is_potentially_breaking());
    }
}
