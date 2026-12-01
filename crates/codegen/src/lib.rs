//! Multi-language contract codegen.
//!
//! Single in-process crate that emits per-contract typed bindings in
//! every supported host language. One submodule per language under
//! `src/<lang>/`. Adding a new language is a new submodule + a new
//! [`Lang`] variant — no plugin protocol, no subprocess marshalling,
//! no external config plumbing.
//!
//! Public API:
//!
//! ```ignore
//! use moonproof_codegen::{emit, Lang};
//! let typed = moonproof_codegen_core::load_typed_contract_ir(name, dir)?;
//! let out = emit(&typed, Lang::Rust)?;       // or Lang::Ts, …
//! std::fs::write(out.source_filename, &out.source)?;
//! ```
//!
//! ## Rust output
//!
//! - File header naming the source IR + sha256 + compactc versions.
//! - `pub mod types { ... }` — every Compact `Struct` / `Enum`
//!   descriptor as a sibling Rust item.
//! - `pub struct <Name>;` — typed front-end ZST.
//! - `pub struct <Name>Args` — constructor arguments.
//! - `pub trait <Name>Witnesses: moonproof_runtime::Witnesses + 'static`
//!   — host-supplied witness scope.
//! - `pub struct Default<Name>Witnesses` — witness-free ZST.
//! - `pub struct Mock<Name>Witnesses` — scripted-witnesses test helper.
//! - `pub type <Name>PrivateState` — opaque alias.
//! - `pub struct Deployed<Name><W>` — handle returned by deploy / join.
//! - `pub struct <Name>Ledger<'a, W>` — typed ledger reader.
//! - `impl <Name>` — `deploy`/`join` (+`_with_witnesses` overloads).
//! - `impl<W: <Name>Witnesses> Deployed<Name><W>` — typed circuit
//!   methods + `ledger()`.
//!
//! ## TypeScript output
//!
//! Mirrors upstream compactc's TS emit shape exactly:
//!
//! - `class Contract<PS, W extends Witnesses<PS>>` with `witnesses` /
//!   `circuits` / `impureCircuits` / `provableCircuits` fields and an
//!   async `initialState(constructorContext)` method.
//! - free `function ledger(state): Ledger` with one sync getter per
//!   ledger field (decoded native-side via `ContractStateHandle`).
//! - `Witnesses<PS>` / `Circuits<PS>` / `ImpureCircuits<PS>` /
//!   `ProvableCircuits<PS>` / `PureCircuits` / `Ledger` type aliases.
//! - `pureCircuits` const + `contractReferenceLocations` const.
//! - Inlined runtime-ir CBOR (base64) so the generated module is
//!   self-contained.
//! - Imports come ONLY from `@moonproof/runtime`. Lifecycle (deploy /
//!   call / find / submit) lives in `@moonproof/sdk` + `@moonproof/node`
//!   and is invoked by users against `contract.rawExecutable`.
//!
//! Both emitters share the same [`EmittedContract`] envelope so the
//! CLI's writer is language-agnostic.

pub mod csharp;
pub mod dart;
pub mod go;
pub mod kotlin;
pub mod python;
pub mod ruby;
pub mod rust;
pub mod swift;
pub mod ts;

use moonproof_codegen_core::TypedContractIR;
use thiserror::Error;

/// Target language for [`emit`]. Adding a new language is one variant
/// + one submodule under `src/<lang>/`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lang {
    /// Rust — typed deploy / join / call surface targeting
    /// `moonproof_runtime` directly. The flagship emitter.
    Rust,
    /// TypeScript — pure-compute `Contract<PS, W>` matching upstream
    /// compactc's emit shape; depends only on `@moonproof/runtime`.
    Ts,
    /// Python — pure-compute `Contract` class targeting
    /// `moonproof-ffi`. `Snake_case` fields/methods.
    Python,
    /// Kotlin — `class Contract` against the `UniFFI` bindgen output of
    /// `moonproof-ffi`.
    Kotlin,
    /// Swift — `final class Contract` against the `UniFFI` bindgen
    /// output.
    Swift,
    /// C# — `sealed class Contract` (`NordSecurity` bindgen).
    Csharp,
    /// Go — `type Contract struct` (`NordSecurity` bindgen).
    Go,
    /// Ruby — `class Contract` against the `UniFFI` bindgen output.
    Ruby,
    /// Dart / Flutter — typed `MoonproofChain` handle targeting `moonproof_sdk`.
    Dart,
}

/// Bundle returned by every emitter.
#[derive(Debug, Clone)]
pub struct EmittedContract {
    /// Generated source.
    pub source: String,
    /// Filename for the source — `<name>.<ext>`.
    pub source_filename: String,
    /// CBOR-serialized runtime-ir bytes the source loads at runtime.
    /// Some emitters (TS today) don't include the CBOR alongside the
    /// source — those leave this empty and the CLI skips writing.
    pub runtime_ir_cbor: Vec<u8>,
    /// Filename for the runtime-ir sibling.
    pub runtime_ir_filename: String,
}

#[derive(Debug, Error)]
pub enum CodegenError {
    #[error(transparent)]
    Core(#[from] moonproof_codegen_core::CodegenError),
    #[error(transparent)]
    Rust(#[from] rust::RustEmitError),
    #[error(transparent)]
    Ts(#[from] ts::TsEmitError),
    #[error(transparent)]
    Render(#[from] RenderError),
}

/// Render errors raised by every host-language emitter that uses the
/// shared descriptor walker. The variant carries a free-form context
/// string so per-emitter call sites can be terse.
#[derive(Debug, Error)]
#[error("emit `{lang}` source: {message}")]
pub struct RenderError {
    pub lang: &'static str,
    pub message: String,
}

impl RenderError {
    #[must_use]
    pub fn new(lang: &'static str, message: impl Into<String>) -> Self {
        Self {
            lang,
            message: message.into(),
        }
    }
}

pub type Result<T> = std::result::Result<T, CodegenError>;

/// Convert a contract name to `PascalCase` for use as a class /
/// type / namespace identifier in emitted source. Splits on `_`,
/// `-`, and whitespace; uppercases the first character of each
/// segment. Empty input yields the empty string. Used by every
/// emitter so the class name disambiguates per-contract emit
/// (e.g. `counter` → `Counter`, `identity_registry` →
/// `IdentityRegistry`, `issuer-registry` → `IssuerRegistry`).
#[must_use]
pub fn pascal_case(s: &str) -> String {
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

/// `snake_case` form of a contract name: lowercases letters, drops
/// non-alphanumeric runs to single underscores, no leading/trailing
/// underscore. Mainly for go-package and python-module names where
/// ASCII-lowercase is required and the source `name` is already snake.
#[must_use]
pub fn snake_case(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut prev_break = true;
    for ch in s.chars() {
        if ch.is_ascii_alphanumeric() {
            out.extend(ch.to_lowercase());
            prev_break = false;
        } else if !prev_break {
            out.push('_');
            prev_break = true;
        }
    }
    while out.ends_with('_') {
        out.pop();
    }
    out
}

/// Detect the canonical `OpenZeppelin` `Either<ZswapCoinPublicKey, ContractAddress>`
/// struct shape so codegen emitters can attach `.coinPublicKey` / `.contract`
/// convenience factories.
#[must_use]
pub(crate) fn is_oz_either_struct(
    name: &str,
    elements: &[moonproof_runtime_ir::ir::StructField],
) -> bool {
    use moonproof_runtime_ir::ir::TypeDescriptor;
    if name != "Either" || elements.len() != 3 {
        return false;
    }
    let is_left_ok =
        elements[0].name == "is_left" && matches!(elements[0].field_type, TypeDescriptor::Boolean);
    let left_ok = elements[1].name == "left"
        && matches!(
            &elements[1].field_type,
            TypeDescriptor::Struct { name, elements }
                if name == "ZswapCoinPublicKey"
                    && elements.len() == 1
                    && elements[0].name == "bytes"
                    && matches!(elements[0].field_type, TypeDescriptor::Bytes { length: 32 })
        );
    let right_ok = elements[2].name == "right"
        && matches!(
            &elements[2].field_type,
            TypeDescriptor::Struct { name, elements }
                if name == "ContractAddress"
                    && elements.len() == 1
                    && elements[0].name == "bytes"
                    && matches!(elements[0].field_type, TypeDescriptor::Bytes { length: 32 })
        );
    is_left_ok && left_ok && right_ok
}

#[cfg(test)]
mod case_tests {
    use super::*;

    #[test]
    fn pascal_case_handles_separators() {
        assert_eq!(pascal_case("counter"), "Counter");
        assert_eq!(pascal_case("identity_registry"), "IdentityRegistry");
        assert_eq!(pascal_case("issuer-registry"), "IssuerRegistry");
        assert_eq!(pascal_case("micro dao"), "MicroDao");
        assert_eq!(pascal_case(""), "");
    }

    #[test]
    fn snake_case_normalizes_separators() {
        assert_eq!(snake_case("Counter"), "counter");
        assert_eq!(snake_case("identity-registry"), "identity_registry");
        assert_eq!(snake_case("MicroDao"), "microdao");
        assert_eq!(snake_case("a__b"), "a_b");
    }
}

/// Return the target-language identifier normalization & reserved-member
/// profile used to catch name collisions before emission.
#[must_use]
pub fn name_profile(lang: Lang) -> moonproof_codegen_core::LangNameProfile {
    use moonproof_codegen_core::{to_camel, to_pascal, to_snake, verbatim, LangNameProfile};
    match lang {
        Lang::Rust => LangNameProfile {
            lang: "rust",
            member: to_snake,
            type_name: to_pascal,
            field: to_snake,
            reserved_circuits: &["ledger", "address", "deploy", "join", "new"],
        },
        Lang::Ts => LangNameProfile {
            lang: "ts",
            member: verbatim,
            type_name: verbatim,
            field: verbatim,
            reserved_circuits: &[
                "initialState",
                "ledger",
                "rawExecutable",
                "witnesses",
                "circuits",
            ],
        },
        Lang::Python => LangNameProfile {
            lang: "python",
            member: to_snake,
            type_name: to_pascal,
            field: to_snake,
            reserved_circuits: &[
                "ledger",
                "address",
                "initial_state",
                "witnesses",
                "circuits",
            ],
        },
        Lang::Ruby => LangNameProfile {
            lang: "ruby",
            member: to_snake,
            type_name: to_pascal,
            field: to_snake,
            reserved_circuits: &[
                "ledger",
                "address",
                "initial_state",
                "witnesses",
                "circuits",
            ],
        },
        Lang::Swift => LangNameProfile {
            lang: "swift",
            member: to_camel,
            type_name: to_pascal,
            field: to_camel,
            reserved_circuits: &["ledger", "address", "initialState", "witnesses", "circuits"],
        },
        Lang::Kotlin => LangNameProfile {
            lang: "kotlin",
            member: to_camel,
            type_name: to_pascal,
            field: to_camel,
            reserved_circuits: &["ledger", "address", "initialState", "witnesses", "circuits"],
        },
        Lang::Dart => LangNameProfile {
            lang: "dart",
            member: to_camel,
            type_name: to_pascal,
            field: to_camel,
            reserved_circuits: &["ledger", "address", "witnesses", "deploy", "join"],
        },
        Lang::Go => LangNameProfile {
            lang: "go",
            member: to_pascal,
            type_name: to_pascal,
            field: to_pascal,
            reserved_circuits: &["Ledger", "Address", "InitialState", "Witnesses", "Circuits"],
        },
        Lang::Csharp => LangNameProfile {
            lang: "csharp",
            member: to_pascal,
            type_name: to_pascal,
            field: to_pascal,
            reserved_circuits: &["Ledger", "Address", "InitialState", "Witnesses", "Circuits"],
        },
    }
}

/// Emit `typed` for `lang`. Validates identifier uniqueness across the
/// target language's case convention before dispatching to the matching
/// submodule's in-process emitter.
pub fn emit(typed: &TypedContractIR, lang: Lang) -> Result<EmittedContract> {
    let model = moonproof_codegen_core::BindingModel::build(typed)?;
    moonproof_codegen_core::validate_binding_names(&model, &name_profile(lang))?;
    match lang {
        Lang::Rust => Ok(rust::emit(typed)?),
        Lang::Ts => Ok(ts::emit(typed)?),
        Lang::Python => python::emit(typed),
        Lang::Kotlin => kotlin::emit(typed),
        Lang::Swift => swift::emit(typed),
        Lang::Csharp => csharp::emit(typed),
        Lang::Go => go::emit(typed),
        Lang::Ruby => ruby::emit(typed),
        Lang::Dart => dart::emit(typed),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use moonproof_codegen_core::load_typed_contract_ir;
    use std::path::PathBuf;

    fn fixture_dir(name: &str) -> PathBuf {
        let mut p = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        p.pop();
        p.push("test-fixtures/contracts");
        p.push(name);
        p
    }

    #[test]
    fn counter_emits_clean_rust_source() {
        let typed = load_typed_contract_ir("counter", &fixture_dir("counter")).unwrap();
        let out = emit(&typed, Lang::Rust).unwrap();
        assert!(out.source.contains("define_contract_wrapper!"));
        assert!(out.source.contains("CounterWitnesses"));
        assert!(out.source.contains("pub struct CounterArgs"));
        assert!(out.source.contains("pub trait CounterWitnesses"));
        assert!(out
            .source
            .contains("NoWitnesses as DefaultCounterWitnesses"));
        assert!(out
            .source
            .contains("ScriptedWitnesses as MockCounterWitnesses"));
        assert!(out.source.contains("pub type CounterPrivateState = ();"));
        assert!(out.source.contains("pub fn ledger<"));
        assert!(out.source.contains("pub struct CounterLedger"));
        assert!(out.source.contains("impl_typed_client_base!"));
        assert!(out.source.contains("CounterLedgerView"));
        assert!(out.source.contains("CounterClient"));
        assert!(out.source.contains("pub const RUNTIME_IR_CBOR: &[u8]"));
        assert!(out.source.contains("pub async fn increment"));
        assert!(out.source.contains("pub async fn prove_increment"));
        assert!(out.source.contains("pub fn round"));
        assert!(out.source.contains("PROVABLE_CIRCUITS"));
        assert!(!out.source.contains("use ::moonproof_contracts"));
        assert!(!out.source.contains("::moonproof_contracts::"));
    }

    #[test]
    fn registry_marks_private_state_as_value() {
        let typed = load_typed_contract_ir("registry", &fixture_dir("registry")).unwrap();
        let out = emit(&typed, Lang::Rust).unwrap();
        assert!(out
            .source
            .contains("pub type RegistryPrivateState = RuntimeValue;"));
        assert!(out.source.contains("pub async fn increment_by"));
    }

    #[test]
    fn mint_emits_typed_circuit_arguments() {
        let typed = load_typed_contract_ir("mint", &fixture_dir("mint")).unwrap();
        let out = emit(&typed, Lang::Rust).unwrap();
        assert!(out.source.contains("pub async fn mint"));
        assert!(out.source.contains("[u8; 32]"));
        assert!(
            out.source.contains("types :: ZswapCoinPublicKey")
                || out.source.contains("types::ZswapCoinPublicKey")
        );
        // Unused Compact stdlib descriptors (e.g. `Either`, `UserAddress`) must not be emitted.
        assert!(!out.source.contains("pub struct Either"));
        assert!(!out.source.contains("pub struct UserAddress"));
    }

    #[test]
    fn vault_emits_circuit_methods() {
        let typed = load_typed_contract_ir("vault", &fixture_dir("vault")).unwrap();
        let out = emit(&typed, Lang::Rust).unwrap();
        assert!(out.source.contains("pub async fn deposit"));
        assert!(out.source.contains("pub async fn withdraw"));
    }

    #[test]
    fn counter_emits_typescript_client() {
        let typed = load_typed_contract_ir("counter", &fixture_dir("counter")).unwrap();
        let out = emit(&typed, Lang::Ts).unwrap();
        assert_eq!(out.source_filename, "counter.ts");
        // Per-contract class name (PascalCase of `counter`) and the
        // standard `<Cap><PS, W>` generic surface.
        assert!(out.source.contains("export class Counter<PS"));
        assert!(out.source.contains("readonly witnesses: W"));
        assert!(out.source.contains("readonly circuits: Circuits<PS>"));
        assert!(out
            .source
            .contains("readonly impureCircuits: ImpureCircuits<PS>"));
        assert!(out
            .source
            .contains("readonly provableCircuits: ProvableCircuits<PS>"));
        assert!(out.source.contains("async initialState"));
        // ledger() is a method on the Counter class so it can close
        // over the parsed-once schemas.
        assert!(out
            .source
            .contains("ledger(state: Uint8Array | ContractStateHandle)"));
        assert!(out.source.contains("export const pureCircuits"));
        // Metadata lives as static readonly fields on the class —
        // `Counter.PROVABLE_CIRCUITS` etc. — so multi-contract
        // imports don't collide on bare module-level exports.
        assert!(out.source.contains("static readonly PROVABLE_CIRCUITS"));
        assert!(out
            .source
            .contains("static readonly RUNTIME_IR_CBOR_BASE64"));
        // Imports come from @moonproof/runtime ONLY — no
        // @moonproof/sdk / @moonproof/node coupling in generated code.
        // Check `from "..."` import-target strings rather than arbitrary
        // substring matches so doc comments referencing host packages
        // for guidance don't trip the test.
        assert!(out.source.contains("from \"@moonproof/runtime\""));
        assert!(!out.source.contains("from \"@moonproof/sdk\""));
        assert!(!out.source.contains("from \"@moonproof/node\""));
        assert!(!out.source.contains("from \"@moonproof/native-runtime\""));
        assert!(!out.source.contains("from \"@moonproof/codegen-ts-rt\""));
    }

    #[test]
    fn cross_contract_adder_caller_emits_all_languages() {
        let typed = load_typed_contract_ir("adder_caller", &fixture_dir("adder_caller")).unwrap();
        for lang in [
            Lang::Rust,
            Lang::Ts,
            Lang::Python,
            Lang::Kotlin,
            Lang::Swift,
            Lang::Csharp,
            Lang::Go,
            Lang::Ruby,
            Lang::Dart,
        ] {
            let out = emit(&typed, lang)
                .unwrap_or_else(|e| panic!("adder_caller emit failed for {lang:?}: {e}"));
            assert!(!out.source.is_empty(), "empty emitted source for {lang:?}");
        }
        let rust = emit(&typed, Lang::Rust).unwrap();
        assert!(rust.source.contains("pub struct AdderCallerArgs"));
        assert!(rust.source.contains("pub a: [u8; 32]"));
        assert!(rust.source.contains("pub async fn add_via"));
        let dart = emit(&typed, Lang::Dart).unwrap();
        assert!(dart
            .source
            .contains("MoonproofObject({'bytes': MoonproofBytes("));
        let swift = emit(&typed, Lang::Swift).unwrap();
        assert!(swift
            .source
            .contains("RuntimeValueEntry(key: \"bytes\", value: RuntimeValue.bytes(value:"));
    }

    #[test]
    #[expect(
        clippy::default_trait_access,
        reason = "indexmap is a transitive dependency not imported directly in moonproof-codegen"
    )]
    fn emit_rejects_colliding_circuit_names_across_case_normalizing_languages() {
        use moonproof_codegen_core::ContentAddressedManifest;
        use moonproof_runtime_ir::ir::{
            CircuitBody, Constructor, RuntimeIr, StateValue, Statement, TypeDescriptor,
        };
        let make_circuit = |name: &str| CircuitBody {
            name: name.into(),
            internal_name: name.into(),
            internal_uniq: None,
            exported: true,
            pure: false,
            proof: true,
            arguments: Vec::new(),
            result_type: TypeDescriptor::Tuple { types: Vec::new() },
            body: Statement::Noop,
        };
        let ir = RuntimeIr {
            contracts: Vec::new(),
            schema_version: 1,
            compiler_version: "test".into(),
            language_version: "test".into(),
            runtime_version: "test".into(),
            ledger: Vec::new(),
            witnesses: Vec::new(),
            natives: Vec::new(),
            circuits: vec![make_circuit("fooBar"), make_circuit("foo_bar")],
            descriptors: Default::default(),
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
        let typed = TypedContractIR {
            contract_name: "clash_demo".into(),
            project_name: String::new(),
            runtime_ir: std::sync::Arc::new(ir),
            descriptor_bindings: Default::default(),
            manifest: ContentAddressedManifest::default(),
        };
        for lang in [
            Lang::Rust,
            Lang::Python,
            Lang::Ruby,
            Lang::Swift,
            Lang::Kotlin,
            Lang::Dart,
            Lang::Go,
            Lang::Csharp,
        ] {
            let err = emit(&typed, lang).unwrap_err();
            assert!(
                matches!(
                    err,
                    CodegenError::Core(moonproof_codegen_core::CodegenError::IdentifierClash(_))
                ),
                "expected IdentifierClash for {lang:?}, got {err:?}"
            );
        }
    }
}
