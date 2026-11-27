//! Cross-language identifier collision detection for codegen.
//!
//! Compact identifiers can collide once normalized to a target language's
//! naming convention (for example `fooBar` and `foo_bar` both becoming
//! `foo_bar` in `snake_case` Rust/Python/Ruby or `FooBar` in `PascalCase`
//! Go/C#), or collide with reserved methods on the generated contract class
//! (`ledger`, `witnesses`, `circuits`, `deploy`, `join`, ...).
//!
//! Checking every scope centrally before emitting guarantees no emitter can
//! silently produce duplicate methods, fields, or type declarations.

use std::collections::BTreeMap;

use moonproof_runtime_ir::ir::TypeDescriptor;

use crate::error::{CodegenError, IdentifierClashInfo, Result};
use crate::model::BindingModel;

/// Target-language naming rules checked prior to code emission.
#[derive(Debug, Clone, Copy)]
pub struct LangNameProfile {
    pub lang: &'static str,
    /// Transform applied to circuit, witness, ledger, and parameter names.
    pub member: fn(&str) -> String,
    /// Transform applied to nominal type names (`Struct`, `Enum`).
    pub type_name: fn(&str) -> String,
    /// Transform applied to struct field names.
    pub field: fn(&str) -> String,
    /// Reserved member names already owned by the generated contract/handle class
    /// that no circuit may claim.
    pub reserved_circuits: &'static [&'static str],
}

/// Tracks emitted identifiers within one lexical scope and fails loudly on
/// empty or colliding targets.
pub struct NameRegistry<'a> {
    contract: &'a str,
    lang: &'static str,
    scope: &'static str,
    claimed: BTreeMap<String, String>,
}

impl<'a> NameRegistry<'a> {
    #[must_use]
    pub fn new(contract: &'a str, lang: &'static str, scope: &'static str) -> Self {
        Self {
            contract,
            lang,
            scope,
            claimed: BTreeMap::new(),
        }
    }

    /// Reserve a fixed built-in member name (e.g. `ledger`, `circuits`).
    pub fn reserve(&mut self, name: &str) {
        self.claimed
            .insert(name.to_owned(), format!("<reserved:{name}>"));
    }

    /// Claim `emitted` on behalf of source identifier `raw`.
    pub fn claim(&mut self, emitted: &str, raw: &str) -> Result<()> {
        if emitted.is_empty() {
            return Err(CodegenError::EmptyIdentifier {
                contract: self.contract.to_owned(),
                lang: self.lang,
                scope: self.scope,
                raw: raw.to_owned(),
            });
        }
        if let Some(first) = self.claimed.get(emitted) {
            return Err(CodegenError::IdentifierClash(Box::new(
                IdentifierClashInfo {
                    contract: self.contract.to_owned(),
                    lang: self.lang,
                    scope: self.scope,
                    emitted: emitted.to_owned(),
                    first: first.clone(),
                    second: raw.to_owned(),
                },
            )));
        }
        self.claimed.insert(emitted.to_owned(), raw.to_owned());
        Ok(())
    }
}

/// Validate all identifier scopes in `model` against `profile`.
pub fn validate_binding_names(model: &BindingModel<'_>, profile: &LangNameProfile) -> Result<()> {
    let contract = model.meta.name.as_str();

    // 1. Circuits (against each other + reserved class/handle methods).
    let mut circuits = NameRegistry::new(contract, profile.lang, "circuit");
    for r in profile.reserved_circuits {
        circuits.reserve(r);
    }
    for c in &model.circuits {
        let emitted = (profile.member)(c.name);
        circuits.claim(&emitted, c.name)?;

        // Per-circuit arguments.
        let mut params = NameRegistry::new(contract, profile.lang, "circuit argument");
        for a in c.arguments {
            let emitted_arg = (profile.field)(&a.name);
            params.claim(&emitted_arg, &a.name)?;
        }
    }

    // 2. Constructor arguments.
    let mut ctor_args = NameRegistry::new(contract, profile.lang, "constructor argument");
    for a in model.constructor.arguments {
        let emitted = (profile.field)(&a.name);
        ctor_args.claim(&emitted, &a.name)?;
    }

    // 3. Exported ledger fields.
    let mut ledger = NameRegistry::new(contract, profile.lang, "ledger field");
    for (_, f) in model.exported_ledger() {
        let emitted = (profile.member)(&f.name);
        ledger.claim(&emitted, &f.name)?;
    }

    // 4. Witnesses.
    let mut witnesses = NameRegistry::new(contract, profile.lang, "witness");
    for w in model.witnesses {
        let emitted = (profile.member)(&w.name);
        witnesses.claim(&emitted, &w.name)?;
    }

    // 5. Nominal types + struct fields.
    let mut nominals = NameRegistry::new(contract, profile.lang, "nominal type");
    for desc in &model.nominals {
        match desc {
            TypeDescriptor::Struct { name, elements } => {
                let emitted = (profile.type_name)(name);
                nominals.claim(&emitted, name)?;
                let mut fields = NameRegistry::new(contract, profile.lang, "struct field");
                for f in elements {
                    let emitted_f = (profile.field)(&f.name);
                    fields.claim(&emitted_f, &f.name)?;
                }
            }
            TypeDescriptor::Enum { name, elements } => {
                let emitted = (profile.type_name)(name);
                nominals.claim(&emitted, name)?;
                let mut variants = NameRegistry::new(contract, profile.lang, "enum variant");
                for v in elements {
                    let emitted_v = (profile.type_name)(v);
                    variants.claim(&emitted_v, v)?;
                }
            }
            _ => {}
        }
    }

    Ok(())
}

/// Convert an identifier to `snake_case` using `heck`.
#[must_use]
pub fn to_snake(s: &str) -> String {
    use heck::ToSnakeCase as _;
    s.to_snake_case()
}

/// Convert an identifier to `lowerCamelCase` using `heck`.
#[must_use]
pub fn to_camel(s: &str) -> String {
    use heck::ToLowerCamelCase as _;
    s.to_lower_camel_case()
}

/// Convert an identifier to `UpperCamelCase` using `heck`.
#[must_use]
pub fn to_pascal(s: &str) -> String {
    use heck::ToUpperCamelCase as _;
    s.to_upper_camel_case()
}

/// Keep an identifier verbatim (trimmed of empty checks).
#[must_use]
pub fn verbatim(s: &str) -> String {
    s.to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::TypedContractIR;
    use crate::manifest::ContentAddressedManifest;
    use indexmap::IndexMap;
    use moonproof_runtime_ir::ir::{
        Argument, CircuitBody, Constructor, RuntimeIr, StateValue, Statement,
    };
    use std::sync::Arc;

    fn make_ir(circuits: Vec<CircuitBody>) -> TypedContractIR {
        let ir = RuntimeIr {
            contracts: Vec::new(),
            schema_version: 1,
            compiler_version: "test".into(),
            language_version: "test".into(),
            runtime_version: "test".into(),
            ledger: Vec::new(),
            witnesses: Vec::new(),
            natives: Vec::new(),
            circuits,
            descriptors: IndexMap::new(),
            constructor: Constructor {
                arguments: Vec::new(),
                initial_state: StateValue::Null,
                init_ops: Vec::new(),
                register_operations: Vec::new(),
                body: Statement::Noop,
            },
            external_contracts: Vec::new(),
            pure_circuits: Vec::new(),
        };
        TypedContractIR {
            contract_name: "demo".into(),
            project_name: String::new(),
            runtime_ir: Arc::new(ir),
            descriptor_bindings: IndexMap::new(),
            manifest: ContentAddressedManifest::default(),
        }
    }

    fn circuit(name: &str, args: Vec<Argument>) -> CircuitBody {
        CircuitBody {
            name: name.into(),
            internal_name: name.into(),
            internal_uniq: None,
            exported: true,
            pure: false,
            proof: true,
            arguments: args,
            result_type: TypeDescriptor::Tuple { types: Vec::new() },
            body: Statement::Noop,
        }
    }

    const SNAKE_PROFILE: LangNameProfile = LangNameProfile {
        lang: "rust",
        member: to_snake,
        type_name: to_pascal,
        field: to_snake,
        reserved_circuits: &["ledger", "address", "deploy", "join"],
    };

    #[test]
    fn detects_case_normalization_clash_between_circuits() {
        let typed = make_ir(vec![
            circuit("fooBar", Vec::new()),
            circuit("foo_bar", Vec::new()),
        ]);
        let model = BindingModel::build(&typed).unwrap();
        let err = validate_binding_names(&model, &SNAKE_PROFILE).unwrap_err();
        assert!(
            matches!(
                err,
                CodegenError::IdentifierClash(ref info)
                    if info.emitted == "foo_bar"
                        && info.first == "fooBar"
                        && info.second == "foo_bar"
            ),
            "unexpected error: {err:?}"
        );
    }

    #[test]
    fn detects_reserved_circuit_name_clash() {
        let typed = make_ir(vec![circuit("ledger", Vec::new())]);
        let model = BindingModel::build(&typed).unwrap();
        let err = validate_binding_names(&model, &SNAKE_PROFILE).unwrap_err();
        assert!(
            matches!(err, CodegenError::IdentifierClash(ref info) if info.emitted == "ledger"),
            "unexpected error: {err:?}"
        );
    }

    #[test]
    fn detects_circuit_argument_clash() {
        let typed = make_ir(vec![circuit(
            "transfer",
            vec![
                Argument {
                    name: "toAddr".into(),
                    arg_type: TypeDescriptor::Boolean,
                },
                Argument {
                    name: "to_addr".into(),
                    arg_type: TypeDescriptor::Boolean,
                },
            ],
        )]);
        let model = BindingModel::build(&typed).unwrap();
        let err = validate_binding_names(&model, &SNAKE_PROFILE).unwrap_err();
        assert!(
            matches!(err, CodegenError::IdentifierClash(ref info) if info.scope == "circuit argument"),
            "unexpected error: {err:?}"
        );
    }

    #[test]
    fn allows_clean_non_colliding_identifiers() {
        let typed = make_ir(vec![
            circuit("deposit", Vec::new()),
            circuit("withdrawAll", Vec::new()),
        ]);
        let model = BindingModel::build(&typed).unwrap();
        validate_binding_names(&model, &SNAKE_PROFILE).unwrap();
    }
}
