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

use moonproof_runtime_ir::ir::{Storage, TypeDescriptor};

use crate::error::{CodegenError, IdentifierClashInfo, Result};
use crate::model::BindingModel;

/// Sibling method pattern emitted on a target language's handle/client class.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HandleSiblingStyle {
    /// No handle class with generated sibling methods (e.g. TypeScript).
    None,
    /// Rust `<Name>Client`: `{circuit}`, `prove_{circuit}`, `{historic_merkle}_merkle_path`.
    RustClient,
    /// Python / Ruby `<Cap>Handle`: `{circuit}`, `{stem}_tx`, `prove_{stem}`, `read_{ledger}`, `{merkle}_merkle_path`.
    SnakeHandle,
    /// Kotlin / Swift / Dart `<Cap>Handle`: `{circuit}`, optional `{stem}Tx`, `prove{Pas}`, `read{Pas}`, `{stem}MerklePath`.
    CamelHandle { has_tx: bool },
    /// Go `<Cap>Handle`: `{Pas}`, `{Pas}Tx`, `Prove{Pas}`, `Read{Pas}`, `{Pas}MerklePath`.
    GoHandle,
    /// C# `<Cap>Handle`: `{Pas}Async`, `{Pas}TxAsync`, `Prove{Pas}Async`, `Read{Pas}Async`, `{Pas}MerklePathAsync`.
    CsharpHandle,
}

/// Target-language naming rules checked prior to code emission.
#[derive(Debug, Clone, Copy)]
pub struct LangNameProfile {
    pub lang: &'static str,
    /// Transform applied to circuit, witness, and ledger names.
    pub member: fn(&str) -> String,
    /// Transform applied to nominal type names (`Struct`, `Enum`) and contract names.
    pub type_name: fn(&str) -> String,
    /// Transform applied to struct field and constructor argument names.
    pub field: fn(&str) -> String,
    /// Transform applied to circuit and witness parameter names.
    pub param: fn(&str) -> String,
    /// Transform applied to enum variant names.
    pub enum_variant: fn(&str) -> String,
    /// Reserved member names already owned by the generated contract/handle class
    /// that no circuit may claim.
    pub reserved_circuits: &'static [&'static str],
    /// Handle-class sibling method style for cross-method collision checks.
    pub handle_siblings: HandleSiblingStyle,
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
        if raw.is_empty() || emitted.is_empty() || emitted == "_" {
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

    // 0. Contract name itself.
    let mut contract_reg = NameRegistry::new(contract, profile.lang, "contract name");
    let emitted_contract = (profile.type_name)(contract);
    contract_reg.claim(&emitted_contract, contract)?;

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
            let emitted_arg = (profile.param)(&a.name);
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

    // 4. Witnesses and their arguments.
    let mut witnesses = NameRegistry::new(contract, profile.lang, "witness");
    for w in model.witnesses {
        let emitted = (profile.member)(&w.name);
        witnesses.claim(&emitted, &w.name)?;
        let mut w_params = NameRegistry::new(contract, profile.lang, "witness argument");
        for a in &w.arguments {
            let emitted_arg = (profile.param)(&a.name);
            w_params.claim(&emitted_arg, &a.name)?;
        }
    }

    // 5. Nominal types + struct fields + enum variants.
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
                    let emitted_v = (profile.enum_variant)(v);
                    variants.claim(&emitted_v, v)?;
                }
            }
            _ => {}
        }
    }

    // 6. Generated handle/client sibling methods (`prove_*`, `*_tx`, `read_*`, `*_merkle_path`).
    validate_handle_siblings(model, profile)?;

    Ok(())
}

fn validate_handle_siblings(model: &BindingModel<'_>, profile: &LangNameProfile) -> Result<()> {
    let contract = model.meta.name.as_str();
    let mut handle = NameRegistry::new(contract, profile.lang, "handle method");
    match profile.handle_siblings {
        HandleSiblingStyle::None => {}
        HandleSiblingStyle::RustClient => {
            for c in &model.circuits {
                let base = (profile.member)(c.name);
                handle.claim(&base, c.name)?;
                let prove = format!("prove_{}", to_snake(c.name));
                handle.claim(&prove, c.name)?;
            }
            for (_, f) in model.exported_ledger() {
                if matches!(f.storage, Storage::HistoricMerkleTree { .. }) {
                    let mp = format!("{}_merkle_path", to_snake(&f.name));
                    handle.claim(&mp, &f.name)?;
                }
            }
        }
        HandleSiblingStyle::SnakeHandle => {
            for c in &model.circuits {
                let base = (profile.member)(c.name);
                handle.claim(&base, c.name)?;
                let stem = to_snake(c.name);
                handle.claim(&format!("{stem}_tx"), c.name)?;
                handle.claim(&format!("prove_{stem}"), c.name)?;
            }
            for (_, f) in model.exported_ledger() {
                let stem = to_snake(&f.name);
                handle.claim(&format!("read_{stem}"), &f.name)?;
                if matches!(
                    f.storage,
                    Storage::MerkleTree { .. } | Storage::HistoricMerkleTree { .. }
                ) {
                    handle.claim(&format!("{stem}_merkle_path"), &f.name)?;
                }
            }
        }
        HandleSiblingStyle::CamelHandle { has_tx } => {
            for c in &model.circuits {
                let base = (profile.member)(c.name);
                handle.claim(&base, c.name)?;
                if has_tx {
                    handle.claim(&format!("{}Tx", to_camel(c.name)), c.name)?;
                }
                handle.claim(&format!("prove{}", to_pascal(c.name)), c.name)?;
            }
            for (_, f) in model.exported_ledger() {
                handle.claim(&format!("read{}", to_pascal(&f.name)), &f.name)?;
                if matches!(
                    f.storage,
                    Storage::MerkleTree { .. } | Storage::HistoricMerkleTree { .. }
                ) {
                    handle.claim(&format!("{}MerklePath", to_camel(&f.name)), &f.name)?;
                }
            }
        }
        HandleSiblingStyle::GoHandle => {
            for c in &model.circuits {
                let p = (profile.member)(c.name);
                handle.claim(&p, c.name)?;
                handle.claim(&format!("{p}Tx"), c.name)?;
                handle.claim(&format!("Prove{p}"), c.name)?;
            }
            for (_, f) in model.exported_ledger() {
                let p = (profile.member)(&f.name);
                handle.claim(&format!("Read{p}"), &f.name)?;
                if matches!(
                    f.storage,
                    Storage::MerkleTree { .. } | Storage::HistoricMerkleTree { .. }
                ) {
                    handle.claim(&format!("{p}MerklePath"), &f.name)?;
                }
            }
        }
        HandleSiblingStyle::CsharpHandle => {
            for c in &model.circuits {
                let p = (profile.member)(c.name);
                handle.claim(&format!("{p}Async"), c.name)?;
                handle.claim(&format!("{p}TxAsync"), c.name)?;
                handle.claim(&format!("Prove{p}Async"), c.name)?;
            }
            for (_, f) in model.exported_ledger() {
                let p = (profile.member)(&f.name);
                handle.claim(&format!("Read{p}Async"), &f.name)?;
                if matches!(
                    f.storage,
                    Storage::MerkleTree { .. } | Storage::HistoricMerkleTree { .. }
                ) {
                    handle.claim(&format!("{p}MerklePathAsync"), &f.name)?;
                }
            }
        }
    }
    Ok(())
}

/// Split an arbitrary IR identifier into alphanumeric word slices.
///
/// Splits on any non-ASCII-alphanumeric separator (`-`, `_`, `?`, `!`, `.`,
/// `/`, whitespace, etc.) and respects existing `camelCase` / `PascalCase`
/// boundaries (`attestAgeGte` -> `["attest", "Age", "Gte"]`,
/// `Ed25519Signature` -> `["Ed25519", "Signature"]`, `BBoard` ->
/// `["B", "Board"]`, `transfer-crosschain` -> `["transfer", "crosschain"]`).
fn split_words(s: &str) -> Vec<&str> {
    let bytes = s.as_bytes();
    let len = bytes.len();
    let mut words = Vec::new();
    let mut i = 0;

    while i < len {
        // Skip any non-ASCII-alphanumeric separator.
        while i < len && !bytes[i].is_ascii_alphanumeric() {
            i += 1;
        }
        if i >= len {
            break;
        }

        // Find end of this contiguous alphanumeric run.
        let run_start = i;
        while i < len && bytes[i].is_ascii_alphanumeric() {
            i += 1;
        }
        let run_end = i;

        // Split the alphanumeric run at camelCase / PascalCase boundaries.
        let mut word_start = run_start;
        for pos in (run_start + 1)..run_end {
            let prev = bytes[pos - 1];
            let curr = bytes[pos];
            let next = bytes.get(pos + 1).copied();

            let lower_or_digit_to_upper =
                (prev.is_ascii_lowercase() || prev.is_ascii_digit()) && curr.is_ascii_uppercase();
            let acronym_to_word = prev.is_ascii_uppercase()
                && curr.is_ascii_uppercase()
                && next.is_some_and(|n| n.is_ascii_lowercase());

            if lower_or_digit_to_upper || acronym_to_word {
                words.push(&s[word_start..pos]);
                word_start = pos;
            }
        }
        words.push(&s[word_start..run_end]);
    }

    words
}

/// Prefix `_` when an identifier would start with an ASCII digit.
fn guard_leading_digit(mut out: String) -> String {
    if out.as_bytes().first().is_some_and(u8::is_ascii_digit) {
        out.insert(0, '_');
    }
    out
}

/// Return `true` if `s` is already a valid ASCII identifier (`[A-Za-z_][A-Za-z0-9_]*`).
#[must_use]
pub fn is_ascii_ident(s: &str) -> bool {
    let mut bytes = s.bytes();
    let Some(first) = bytes.next() else {
        return false;
    };
    (first.is_ascii_alphabetic() || first == b'_')
        && bytes.all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

/// Return `true` if `s` is already a valid JavaScript / TypeScript identifier
/// (`[A-Za-z_$][A-Za-z0-9_$]*`).
#[must_use]
pub fn is_js_ident(s: &str) -> bool {
    let mut bytes = s.bytes();
    let Some(first) = bytes.next() else {
        return false;
    };
    (first.is_ascii_alphabetic() || first == b'_' || first == b'$')
        && bytes.all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'$')
}

/// Convert an identifier to `snake_case`, splitting on non-alphanumeric
/// separators and camelCase boundaries. Leading digits get a `_` prefix and
/// separator-only / empty inputs fall back to `"_"`.
#[must_use]
pub fn to_snake(s: &str) -> String {
    let words = split_words(s);
    if words.is_empty() {
        return "_".to_owned();
    }
    let mut out = String::with_capacity(s.len() + 2);
    for (idx, word) in words.iter().enumerate() {
        if idx > 0 {
            out.push('_');
        }
        for ch in word.chars() {
            out.push(ch.to_ascii_lowercase());
        }
    }
    guard_leading_digit(out)
}

/// Convert an identifier to `lowerCamelCase`, splitting on non-alphanumeric
/// separators and camelCase boundaries. Leading digits get a `_` prefix and
/// separator-only / empty inputs fall back to `"_"`.
#[must_use]
pub fn to_camel(s: &str) -> String {
    let words = split_words(s);
    if words.is_empty() {
        return "_".to_owned();
    }
    let mut out = String::with_capacity(s.len() + 1);
    for (idx, word) in words.iter().enumerate() {
        let mut chars = word.chars();
        if let Some(first) = chars.next() {
            if idx == 0 {
                out.push(first.to_ascii_lowercase());
            } else {
                out.push(first.to_ascii_uppercase());
            }
            for ch in chars {
                out.push(ch.to_ascii_lowercase());
            }
        }
    }
    guard_leading_digit(out)
}

/// Convert an identifier to `PascalCase`, splitting on non-alphanumeric
/// separators and camelCase boundaries. Leading digits get a `_` prefix and
/// separator-only / empty inputs fall back to `"_"`.
#[must_use]
pub fn to_pascal(s: &str) -> String {
    let words = split_words(s);
    if words.is_empty() {
        return "_".to_owned();
    }
    let mut out = String::with_capacity(s.len() + 1);
    for word in &words {
        let mut chars = word.chars();
        if let Some(first) = chars.next() {
            out.push(first.to_ascii_uppercase());
            for ch in chars {
                out.push(ch.to_ascii_lowercase());
            }
        }
    }
    guard_leading_digit(out)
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
    use moonproof_runtime_ir::ir::{Argument, CircuitBody, RuntimeIr, Statement};
    use std::sync::Arc;

    fn make_ir(circuits: Vec<CircuitBody>) -> TypedContractIR {
        let mut ir = RuntimeIr::new_v3("test", "test", "test");
        ir.schema_version = 1;
        ir.circuits = circuits;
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
        param: to_snake,
        enum_variant: to_pascal,
        reserved_circuits: &["ledger", "address", "deploy", "join"],
        handle_siblings: HandleSiblingStyle::RustClient,
    };

    #[test]
    fn rejects_wildcard_and_separator_only_identifiers() {
        for bad in ["_", "---", "???"] {
            let typed = make_ir(vec![circuit(bad, Vec::new())]);
            let model = BindingModel::build(&typed).unwrap();
            let err = validate_binding_names(&model, &SNAKE_PROFILE).unwrap_err();
            assert!(
                matches!(err, CodegenError::EmptyIdentifier { ref raw, .. } if raw == bad),
                "expected EmptyIdentifier for `{bad}`, got {err:?}"
            );
        }
    }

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

    #[test]
    fn normalizer_handles_kebab_punctuation_camel_digits_and_empty() {
        assert_eq!(to_snake("transfer-crosschain"), "transfer_crosschain");
        assert_eq!(to_camel("transfer-crosschain"), "transferCrosschain");
        assert_eq!(to_pascal("transfer-crosschain"), "TransferCrosschain");

        assert_eq!(to_snake("enforce-unit?"), "enforce_unit");
        assert_eq!(to_camel("enforce-unit?"), "enforceUnit");
        assert_eq!(to_pascal("enforce-unit?"), "EnforceUnit");

        assert_eq!(to_snake("guard-key"), "guard_key");
        assert_eq!(to_camel("guard-key"), "guardKey");
        assert_eq!(to_pascal("guard-key"), "GuardKey");

        assert_eq!(to_camel("attestAgeGte"), "attestAgeGte");
        assert_eq!(to_pascal("attestAgeGte"), "AttestAgeGte");
        assert_eq!(to_snake("attestAgeGte"), "attest_age_gte");

        assert_eq!(to_camel("isPaused"), "isPaused");
        assert_eq!(to_pascal("isPaused"), "IsPaused");
        assert_eq!(to_snake("isPaused"), "is_paused");

        assert_eq!(to_pascal("BBoard"), "BBoard");
        assert_eq!(to_pascal("Ed25519Signature"), "Ed25519Signature");
        assert_eq!(to_snake("swapK1"), "swap_k1");
        assert_eq!(to_pascal("swapK1"), "SwapK1");
        assert_eq!(to_camel("swapK1"), "swapK1");

        assert_eq!(to_snake("1foo"), "_1foo");
        assert_eq!(to_camel("1foo"), "_1foo");
        assert_eq!(to_pascal("1foo"), "_1foo");

        assert_eq!(to_snake(""), "_");
        assert_eq!(to_camel("???"), "_");
        assert_eq!(to_pascal("---"), "_");

        assert!(is_js_ident("attestAgeGte"));
        assert!(is_js_ident("$foo_1"));
        assert!(!is_js_ident("transfer-crosschain"));
        assert!(!is_js_ident("enforce-unit?"));
        assert!(!is_js_ident("1foo"));
        assert!(!is_js_ident(""));

        assert!(is_ascii_ident("mt_index"));
        assert!(!is_ascii_ident("$foo"));
        assert!(!is_ascii_ident("guard-key"));
    }
}
