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
//! - `class <Name>` wrapping `@moonproof/native-runtime`'s
//!   `DeployedFromIr`. One async method per provable circuit, one
//!   async accessor per exported ledger field.
//! - `interface <Name>Args`, `interface <Name>Witnesses`, struct/enum
//!   nominals as TS interfaces / discriminated unions.
//! - `PROVABLE_CIRCUITS`, `CONTRACT_NAME`, `VERIFIER_KEY_DIGESTS`
//!   const exports.
//!
//! Both emitters share the same [`EmittedContract`] envelope so the
//! CLI's writer is language-agnostic.

pub mod rust;
pub mod ts;
pub(crate) mod ts_atom_walker;

use moonproof_codegen_core::TypedContractIR;
use thiserror::Error;

/// Target language for [`emit`]. Adding a new language is one variant
/// + one submodule under `src/<lang>/`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lang {
    /// Rust — typed deploy / join / call surface targeting
    /// `moonproof_runtime` directly. The flagship emitter.
    Rust,
    /// TypeScript — typed client targeting `@moonproof/sdk` +
    /// `@moonproof/native-runtime` (NAPI bindings).
    Ts,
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
}

pub type Result<T> = std::result::Result<T, CodegenError>;

/// Emit `typed` for `lang`. Dispatches to the matching submodule's
/// in-process emitter.
pub fn emit(typed: &TypedContractIR, lang: Lang) -> Result<EmittedContract> {
    match lang {
        Lang::Rust => Ok(rust::emit(typed)?),
        Lang::Ts => Ok(ts::emit(typed)?),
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
        // Generated code must NOT pull in moonproof_host as a dep —
        // pure compute only, mirrors upstream compactc TS emit. Doc
        // comments may mention host (as guidance for the caller); the
        // load-bearing check is that no `use ::moonproof_host` import
        // and no `::moonproof_host::` path expression appears.
        assert!(!out.source.contains("use ::moonproof_host"));
        assert!(!out.source.contains("::moonproof_host::"));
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
        assert!(out.source.contains("export class Counter"));
        assert!(out.source.contains("PROVABLE_CIRCUITS"));
        assert!(out.source.contains("async increment"));
        assert!(out.source.contains("@moonproof/native-runtime"));
    }
}
