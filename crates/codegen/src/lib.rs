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
    /// `moonproof_runtime_ffi`. Snake_case fields/methods.
    Python,
    /// Kotlin — `class Contract` against the UniFFI bindgen output of
    /// `moonproof_runtime_ffi`.
    Kotlin,
    /// Swift — `final class Contract` against the UniFFI bindgen
    /// output.
    Swift,
    /// C# — `sealed class Contract` (NordSecurity bindgen).
    Csharp,
    /// Go — `type Contract struct` (NordSecurity bindgen).
    Go,
    /// Ruby — `class Contract` against the UniFFI bindgen output.
    Ruby,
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

/// Emit `typed` for `lang`. Dispatches to the matching submodule's
/// in-process emitter.
pub fn emit(typed: &TypedContractIR, lang: Lang) -> Result<EmittedContract> {
    match lang {
        Lang::Rust => Ok(rust::emit(typed)?),
        Lang::Ts => Ok(ts::emit(typed)?),
        Lang::Python => python::emit(typed),
        Lang::Kotlin => kotlin::emit(typed),
        Lang::Swift => swift::emit(typed),
        Lang::Csharp => csharp::emit(typed),
        Lang::Go => go::emit(typed),
        Lang::Ruby => ruby::emit(typed),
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
        assert!(out.source.contains("pub struct Counter<W: CounterWitnesses>"));
        assert!(out.source.contains("pub struct CounterArgs"));
        assert!(out.source.contains("pub trait CounterWitnesses"));
        assert!(out.source.contains("pub struct DefaultCounterWitnesses"));
        assert!(out.source.contains("pub struct MockCounterWitnesses"));
        assert!(out.source.contains("impl MockCounterWitnesses"));
        assert!(out.source.contains("pub fn with"));
        assert!(out.source.contains("pub fn with_const"));
        assert!(out.source.contains("pub fn with_fallback"));
        assert!(out.source.contains("pub type CounterPrivateState = ();"));
        assert!(out.source.contains("pub fn ledger<"));
        assert!(out.source.contains("pub struct CounterLedger"));
        assert!(out.source.contains("pub async fn increment"));
        assert!(out.source.contains("pub fn round"));
        assert!(out.source.contains("PROVABLE_CIRCUITS"));
        // Generated code must NOT pull in moonproof_contracts as a dep —
        // pure compute only, mirrors upstream compactc TS emit. Doc
        // comments may mention host (as guidance for the caller); the
        // load-bearing check is that no `use ::moonproof_contracts` import
        // and no `::moonproof_contracts::` path expression appears.
        assert!(!out.source.contains("use ::moonproof_contracts"));
        assert!(!out.source.contains("::moonproof_contracts::"));
    }

    #[test]
    fn registry_marks_private_state_as_value() {
        let typed = load_typed_contract_ir("registry", &fixture_dir("registry")).unwrap();
        let out = emit(&typed, Lang::Rust).unwrap();
        assert!(out
            .source
            .contains("pub type RegistryPrivateState = ::moonproof_runtime_ir::RuntimeValue;"));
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
        // Upstream-shape Contract<PS, W> + circuits + initialState +
        // free ledger() + pureCircuits.
        assert!(out.source.contains("export class Contract<PS"));
        assert!(out.source.contains("readonly witnesses: W"));
        assert!(out.source.contains("readonly circuits: Circuits<PS>"));
        assert!(out.source.contains("readonly impureCircuits: ImpureCircuits<PS>"));
        assert!(out.source.contains("readonly provableCircuits: ProvableCircuits<PS>"));
        assert!(out.source.contains("async initialState"));
        // ledger() is now a method on the Contract class (drops the
        // free fn) so it can close over the parsed-once schemas.
        assert!(out.source.contains("ledger(state: Uint8Array | ContractStateHandle)"));
        assert!(out.source.contains("export const pureCircuits"));
        assert!(out.source.contains("PROVABLE_CIRCUITS"));
        assert!(out.source.contains("RUNTIME_IR_CBOR_BASE64"));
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
}
