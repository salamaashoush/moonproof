//! Ledger state diffs and emitted-event inspection helpers for circuit tests.
//!
//! Pairs with [`crate::ledger_inspect::inspect_ledger`] to compute structured,
//! Foundry-style diffs (`+`, `-`, `~`) between before/after ledger snapshots,
//! and provides concise assertions over [`ExecuteCircuitResult::emitted_events`].

use std::collections::BTreeMap;
use std::fmt::Write as _;

use moonproof_ledger::base_crypto::fab::AlignedValue;
use moonproof_ledger::onchain_runtime::state::StateValue;
use moonproof_ledger::storage::db::InMemoryDB;
use moonproof_runtime::contract_address_to_hex;
use moonproof_runtime::ir::interp::EmittedEvent;
use moonproof_runtime::ExecuteCircuitResult;

use crate::ledger_inspect::LedgerValue;

/// Per-field delta between two inspected ledger snapshots.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub enum FieldChange {
    /// Field was present in `after` but absent in `before`.
    Added(LedgerValue),
    /// Field was present in `before` but absent in `after`.
    Removed(LedgerValue),
    /// Field was present in both snapshots with different values.
    Modified {
        before: LedgerValue,
        after: LedgerValue,
    },
}

/// Deterministic set of ledger field changes between two snapshots.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize)]
pub struct StateDiff {
    /// Changed fields keyed alphabetically by ledger field name.
    pub changes: BTreeMap<String, FieldChange>,
}

impl StateDiff {
    /// Returns `true` when no ledger field changed between snapshots.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.changes.is_empty()
    }

    /// Number of fields that were added, removed, or modified.
    #[must_use]
    pub fn len(&self) -> usize {
        self.changes.len()
    }

    /// Format a crisp Foundry-style diff showing `+` (added), `-` (removed),
    /// and `~` (modified) lines with exact before/after values.
    #[must_use]
    pub fn pretty(&self) -> String {
        if self.changes.is_empty() {
            return "(no state changes)".to_owned();
        }
        let mut out = String::new();
        for (idx, (field, change)) in self.changes.iter().enumerate() {
            if idx > 0 {
                out.push('\n');
            }
            match change {
                FieldChange::Added(val) => {
                    let _ = write!(out, "+ {field}: {}", val.pretty());
                }
                FieldChange::Removed(val) => {
                    let _ = write!(out, "- {field}: {}", val.pretty());
                }
                FieldChange::Modified { before, after } => {
                    let _ = write!(out, "~ {field}: {} -> {}", before.pretty(), after.pretty());
                }
            }
        }
        out
    }
}

impl std::fmt::Display for StateDiff {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.pretty())
    }
}

/// Compute the deterministic diff between two inspected ledger snapshots.
#[must_use]
pub fn diff_ledger(
    before: &BTreeMap<String, LedgerValue>,
    after: &BTreeMap<String, LedgerValue>,
) -> StateDiff {
    let mut changes = BTreeMap::new();

    for (name, before_val) in before {
        match after.get(name) {
            Some(after_val) if after_val != before_val => {
                changes.insert(
                    name.clone(),
                    FieldChange::Modified {
                        before: before_val.clone(),
                        after: after_val.clone(),
                    },
                );
            }
            Some(_) => {}
            None => {
                changes.insert(name.clone(), FieldChange::Removed(before_val.clone()));
            }
        }
    }

    for (name, after_val) in after {
        if !before.contains_key(name) {
            changes.insert(name.clone(), FieldChange::Added(after_val.clone()));
        }
    }

    StateDiff { changes }
}

/// Return the number of contract events emitted during circuit execution.
#[must_use]
pub fn event_count(res: &ExecuteCircuitResult) -> usize {
    res.emitted_events.len()
}

/// Return `true` if any emitted event in `res` matches `needle`.
///
/// Matches case-sensitively against:
/// - the event's emitting contract address hex, `tag=<n>`, `version=<n>`, and
///   debug representation;
/// - every atom inside `event.value` decoded as UTF-8 text, lowercase hex
///   (with or without `0x`), and decimal `u128` (for atoms up to 16 bytes).
#[must_use]
pub fn has_event_matching(res: &ExecuteCircuitResult, needle: &str) -> bool {
    res.emitted_events
        .iter()
        .any(|event| event_matches(event, needle))
}

fn event_matches(event: &EmittedEvent, needle: &str) -> bool {
    if needle.is_empty() {
        return true;
    }
    if contract_address_to_hex(&event.contract_address).contains(needle) {
        return true;
    }
    if format!("tag={}", event.tag).contains(needle)
        || format!("version={}", event.version).contains(needle)
    {
        return true;
    }
    if state_value_contains(&event.value, needle) {
        return true;
    }
    format!("{event:?}").contains(needle)
}

fn state_value_contains(sv: &StateValue<InMemoryDB>, needle: &str) -> bool {
    match sv {
        StateValue::Null => "null".contains(needle),
        StateValue::Cell(av) => aligned_value_contains(av, needle),
        StateValue::Array(arr) => arr.iter().any(|item| state_value_contains(&item, needle)),
        StateValue::Map(map) => map.iter().any(|entry| {
            let (k_sp, v_sp) = &*entry;
            aligned_value_contains(k_sp, needle) || state_value_contains(v_sp, needle)
        }),
        StateValue::BoundedMerkleTree(tree) => {
            let root_bytes = moonproof_runtime::ledger::merkle_root_bytes(&tree.rehash());
            let hex_root = hex::encode(&root_bytes);
            hex_root.contains(needle) || format!("0x{hex_root}").contains(needle)
        }
        other => format!("{other:?}").contains(needle),
    }
}

fn aligned_value_contains(av: &AlignedValue, needle: &str) -> bool {
    for atom in &av.value.0 {
        let bytes = atom.0.as_slice();
        if std::str::from_utf8(bytes).is_ok_and(|s| s.contains(needle)) {
            return true;
        }
        let encoded_hex = hex::encode(bytes);
        if encoded_hex.contains(needle) || format!("0x{encoded_hex}").contains(needle) {
            return true;
        }
        if bytes.len() <= 16 && u128::try_from(atom).is_ok_and(|n| n.to_string().contains(needle)) {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use moonproof_ledger::base_crypto::hash::HashOutput;
    use moonproof_ledger::coin_structure::contract::ContractAddress;
    use moonproof_ledger::storage::arena::Sp;
    use moonproof_runtime_ir::RuntimeValue;

    #[test]
    fn diff_ledger_reports_added_removed_and_modified_fields() {
        let mut before = BTreeMap::new();
        before.insert("count".to_owned(), LedgerValue::Counter(1));
        before.insert(
            "legacy".to_owned(),
            LedgerValue::Cell(RuntimeValue::Bool(true)),
        );
        before.insert("unchanged".to_owned(), LedgerValue::Counter(42));

        let mut after = BTreeMap::new();
        after.insert("count".to_owned(), LedgerValue::Counter(2));
        after.insert("added".to_owned(), LedgerValue::Cell(RuntimeValue::Int(9)));
        after.insert("unchanged".to_owned(), LedgerValue::Counter(42));

        let diff = diff_ledger(&before, &after);
        assert!(!diff.is_empty());
        assert_eq!(diff.len(), 3);
        assert_eq!(
            diff.changes.get("added"),
            Some(&FieldChange::Added(LedgerValue::Cell(RuntimeValue::Int(9))))
        );
        assert_eq!(
            diff.changes.get("legacy"),
            Some(&FieldChange::Removed(LedgerValue::Cell(
                RuntimeValue::Bool(true)
            )))
        );
        assert_eq!(
            diff.changes.get("count"),
            Some(&FieldChange::Modified {
                before: LedgerValue::Counter(1),
                after: LedgerValue::Counter(2),
            })
        );
        assert!(!diff.changes.contains_key("unchanged"));

        let rendered = diff.pretty();
        assert_eq!(rendered, "+ added: 9\n~ count: 1 -> 2\n- legacy: true");
    }

    #[test]
    fn empty_diff_renders_clean_message() {
        let mut snap = BTreeMap::new();
        snap.insert("count".to_owned(), LedgerValue::Counter(5));
        let diff = diff_ledger(&snap, &snap);
        assert!(diff.is_empty());
        assert_eq!(diff.len(), 0);
        assert_eq!(diff.pretty(), "(no state changes)");
    }

    #[test]
    fn event_matches_utf8_numeric_hex_and_tag() {
        let event = EmittedEvent {
            contract_address: ContractAddress(HashOutput([0xab; 32])),
            version: 1,
            tag: 7,
            value: StateValue::Cell(Sp::new(AlignedValue::concat([
                &AlignedValue::from(b"Transfer".to_vec()),
                &AlignedValue::from(500u64),
            ]))),
        };
        assert!(event_matches(&event, "Transfer"));
        assert!(event_matches(&event, "500"));
        assert!(event_matches(&event, "tag=7"));
        assert!(event_matches(&event, "version=1"));
        assert!(event_matches(&event, "ababab"));
        assert!(!event_matches(&event, "Mint"));
    }
}
