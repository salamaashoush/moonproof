//! [`TypedContractIR`] — the bundle that flows from the loader into
//! the per-language emitters.
//!
//! Holds the parsed runtime IR, the per-descriptor Rust binding map,
//! the content-addressed manifest, and the contract's user-facing
//! name (the key used in `[contracts.<name>]`).

use std::sync::Arc;

use indexmap::IndexMap;
use moonproof_runtime_ir::ir::RuntimeIr;

use crate::manifest::ContentAddressedManifest;
use crate::types::RustBinding;

/// Loader output.  Threaded into per-language emitters.
#[derive(Debug, Clone)]
pub struct TypedContractIR {
    /// User-facing identifier — `"counter"` / `"mint"` / etc.  Drives
    /// generated module + struct names (`Counter` / `DeployedCounter` /
    /// `CounterArgs`).
    pub contract_name: String,

    /// `[project] name` from the user's `moonproof.toml`. Used by
    /// the per-language emitters that need a project-scoped namespace
    /// (Kotlin package, C# namespace) so multiple moonproof projects
    /// on the same classpath / assembly don't collide. Empty when
    /// the loader couldn't read a project name (e.g. running codegen
    /// against an ad-hoc fixture); emitters fall back to a generic
    /// prefix in that case.
    pub project_name: String,

    /// The full parsed IR.  Shared by reference so emitters can walk
    /// circuit bodies + ledger schemas + constructor metadata without
    /// extra allocation.
    pub runtime_ir: Arc<RuntimeIr>,

    /// Per-descriptor Rust binding.  Iteration order matches the IR's
    /// `descriptors` table — emitters that walk the table produce
    /// byte-identical output across runs.
    pub descriptor_bindings: IndexMap<String, RustBinding>,

    /// Content-addressed manifest of the contract's binary key
    /// material.  Empty manifests are valid for IR-only walks (e.g.
    /// `--check`); emitters that need to reference the keys panic
    /// loudly when an expected entry is missing.
    pub manifest: ContentAddressedManifest,
}

impl TypedContractIR {
    /// Capitalise the contract name into the canonical Rust struct
    /// name — `counter` → `Counter`, `mint` → `Mint`.  Idempotent for
    /// already-capitalised inputs.
    #[must_use]
    pub fn rust_struct_name(&self) -> String {
        capitalise(&self.contract_name)
    }

    /// `<rust_struct_name>Args` — the typed constructor-args struct.
    #[must_use]
    pub fn args_struct_name(&self) -> String {
        format!("{}Args", self.rust_struct_name())
    }

    /// `Default<rust_struct_name>Witnesses` — the witness-free ZST.
    #[must_use]
    pub fn default_witnesses_struct_name(&self) -> String {
        format!("Default{}Witnesses", self.rust_struct_name())
    }

    /// `Mock<rust_struct_name>Witnesses` — scripted-witnesses test helper.
    #[must_use]
    pub fn mock_witnesses_struct_name(&self) -> String {
        format!("Mock{}Witnesses", self.rust_struct_name())
    }

    /// `<rust_struct_name>Witnesses` — the witnesses trait.
    #[must_use]
    pub fn witnesses_trait_name(&self) -> String {
        format!("{}Witnesses", self.rust_struct_name())
    }

    /// `Deployed<rust_struct_name>` — the post-deploy handle struct.
    #[must_use]
    pub fn deployed_struct_name(&self) -> String {
        format!("Deployed{}", self.rust_struct_name())
    }

    /// `<rust_struct_name>Ledger` — the typed ledger reader.
    #[must_use]
    pub fn ledger_struct_name(&self) -> String {
        format!("{}Ledger", self.rust_struct_name())
    }

    /// `<rust_struct_name>PrivateState` — the opaque private-state
    /// alias.
    #[must_use]
    pub fn private_state_alias_name(&self) -> String {
        format!("{}PrivateState", self.rust_struct_name())
    }
}

#[must_use]
/// Convert a contract name to `PascalCase` for use as a class /
/// type / namespace identifier in emitted source. Splits on `_`,
/// `-`, and whitespace; uppercases the first character of each
/// segment. Mirrors `moonproof_codegen::pascal_case` (kept in sync
/// for the rust emit path which depends on this crate, not on
/// `moonproof-codegen` directly).
fn capitalise(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut up = true;
    for ch in s.chars() {
        if ch == '_' || ch == '-' || ch.is_whitespace() {
            up = true;
        } else if up {
            out.extend(ch.to_uppercase());
            up = false;
        } else {
            out.push(ch);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn typed(name: &str) -> TypedContractIR {
        TypedContractIR {
            contract_name: name.to_owned(),
            project_name: String::new(),
            runtime_ir: Arc::new(RuntimeIr {
                contracts: Vec::new(),
                schema_version: 1,
                compiler_version: "0.0.0".into(),
                language_version: "0.0.0".into(),
                runtime_version: "0.0.0".into(),
                ledger: vec![],
                witnesses: vec![],
                natives: vec![],
                circuits: vec![],
                descriptors: IndexMap::new(),
                constructor: moonproof_runtime_ir::ir::Constructor {
                    arguments: vec![],
                    initial_state: moonproof_runtime_ir::ir::StateValue::Null,
                    init_ops: vec![],
                    register_operations: vec![],
                    body: moonproof_runtime_ir::ir::Statement::Noop,
                },
                external_contracts: vec![],
                pure_circuits: vec![],
            }),
            descriptor_bindings: IndexMap::new(),
            manifest: ContentAddressedManifest::default(),
        }
    }

    #[test]
    fn names_capitalise_consistently() {
        let t = typed("counter");
        assert_eq!(t.rust_struct_name(), "Counter");
        assert_eq!(t.args_struct_name(), "CounterArgs");
        assert_eq!(t.deployed_struct_name(), "DeployedCounter");
        assert_eq!(t.ledger_struct_name(), "CounterLedger");
        assert_eq!(t.witnesses_trait_name(), "CounterWitnesses");
        assert_eq!(t.default_witnesses_struct_name(), "DefaultCounterWitnesses");
        assert_eq!(t.private_state_alias_name(), "CounterPrivateState");
    }

    #[test]
    fn capitalise_handles_already_capital() {
        let t = typed("BBoard");
        assert_eq!(t.rust_struct_name(), "BBoard");
    }
}
