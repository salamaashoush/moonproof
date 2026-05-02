//! In-process Rust emitter — turns a [`TypedContractIR`] into a single
//! Rust source file plus the contract's `runtime-ir.cbor` carried as
//! an `include_bytes!`-able sibling artifact.
//!
//! Output shape per contract:
//!
//! - File header naming the source IR + sha256 + compactc versions.
//! - `pub mod types { ... }` — every Compact `Struct` / `Enum`
//!   descriptor as a sibling Rust item.
//! - `pub struct <Name>;` — typed front-end ZST.
//! - `pub struct <Name>Args` — constructor arguments.
//! - `pub trait <Name>Witnesses: moonproof_runtime::Witnesses + 'static`
//!   — host-supplied witness scope.
//! - `pub struct Default<Name>Witnesses` — witness-free ZST.
//! - `pub struct Mock<Name>Witnesses` — scripted-witnesses test helper
//!   (per-witness callback registry + fallback).
//! - `pub type <Name>PrivateState` — opaque alias.
//! - `pub struct Deployed<Name><W>` — handle returned by deploy / join.
//! - `pub struct <Name>Ledger<'a, W>` — typed ledger reader.
//! - `impl <Name> { deploy / deploy_with_witnesses / join /
//!   join_with_witnesses }` — wraps `moonproof_runtime::deploy_contract`
//!   and `moonproof_runtime::find_deployed_contract`.
//! - `impl<W: <Name>Witnesses> Deployed<Name><W>` — typed circuit
//!   methods (one per provable + exported circuit) + `ledger()`.
//!
//! Determinism: the IR's [`indexmap::IndexMap`] iteration order is
//! preserved end-to-end, and `prettyplease` formats output without
//! environment-dependent breaks, so two runs against the same IR
//! produce byte-identical sources.

pub mod decls;
pub mod error;
pub mod header;
pub mod naming;
pub mod surface;

use proc_macro2::TokenStream;
use quote::quote;

use moonproof_codegen_core::TypedContractIR;

pub use error::{Result, RustEmitError};

/// Bundle returned by [`emit`] — generated Rust source plus the
/// runtime-ir CBOR the source needs as a sibling artifact.
#[derive(Debug, Clone)]
pub struct EmittedContract {
    /// Generated Rust source, formatted with `prettyplease`.
    pub source: String,
    /// Filename for the source — `<name>.rs`.
    pub source_filename: String,
    /// CBOR-serialized runtime-ir bytes (the same bytes the generated
    /// source's `RUNTIME_IR_CBOR` constant carries).
    pub runtime_ir_cbor: Vec<u8>,
    /// Filename for the runtime-ir sibling — `<name>.runtime-ir.cbor`.
    pub runtime_ir_filename: String,
}

/// Emit one contract's Rust bindings.  The result includes both the
/// generated source and the runtime-ir CBOR the source includes via
/// `include_bytes!`.
pub fn emit(typed: &TypedContractIR) -> Result<EmittedContract> {
    let mut runtime_ir_cbor: Vec<u8> = Vec::new();
    ciborium::ser::into_writer(typed.runtime_ir.as_ref(), &mut runtime_ir_cbor)
        .expect("runtime-ir round-trips through ciborium");

    let header = header::emit_header(typed, &runtime_ir_cbor);
    let uses = header::emit_use_block();
    let const_block = surface::emit_const_block(typed);
    let runtime_ir_const = emit_runtime_ir_constant(&typed.contract_name);
    let types_module = decls::emit_types_module(typed)?;
    let args = surface::emit_args_struct(typed)?;
    let trait_decl = surface::emit_witnesses_trait(typed);
    let default_w = surface::emit_default_witnesses(typed);
    let mock_w = surface::emit_mock_witnesses(typed);
    let private_state = surface::emit_private_state_alias(typed);
    let zst_block = surface::emit_contract_struct_and_methods(typed, "")?;
    let deployed = surface::emit_deployed_handle(typed)?;

    // Everything generated lives inside `mod __moonproof_generated { ... }`
    // and is re-exported via a glob `pub use`. Reasons:
    //
    // - Inner attrs (`#![allow]`, `#![doc]`) at file top break the
    //   `pub mod x { include!("counter.rs"); }` consumption pattern
    //   build.rs scaffolds use; outer attrs on a wrapping module work
    //   in both that pattern and the plain `mod x;` (file-as-module)
    //   pattern.
    // - The wrapping module also scopes the `use ...` block so
    //   downstream code that `include!()`s the file doesn't leak
    //   `Arc`, `serde::*`, etc. into its own namespace.
    let module: TokenStream = quote! {
        #header
        mod __moonproof_generated {
            #uses

            #runtime_ir_const

            #const_block

            #types_module

            #args
            #private_state
            #trait_decl
            #default_w
            #mock_w

            #zst_block
            #deployed
        }
        #[allow(unused_imports)]
        pub use __moonproof_generated::*;
    };

    let file: syn::File = syn::parse2(module).map_err(|source| RustEmitError::Syn {
        what: "generated module",
        value: "<token stream>".to_owned(),
        source,
    })?;
    let source = prettyplease::unparse(&file);

    Ok(EmittedContract {
        source,
        source_filename: format!("{}.rs", typed.contract_name),
        runtime_ir_cbor,
        runtime_ir_filename: format!("{}.runtime-ir.cbor", typed.contract_name),
    })
}

fn emit_runtime_ir_constant(contract_name: &str) -> TokenStream {
    let filename = format!("{contract_name}.runtime-ir.cbor");
    let doc = format!(
        "Embedded runtime-ir CBOR for the `{contract_name}` contract — \
         loaded by every deploy / join call so generated code is \
         self-contained at runtime."
    );
    quote! {
        #[doc = #doc]
        const RUNTIME_IR_CBOR: &[u8] = include_bytes!(#filename);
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
    fn counter_emits_clean_source() {
        let typed = load_typed_contract_ir("counter", &fixture_dir("counter")).unwrap();
        let out = emit(&typed).unwrap();
        // Spot-checks against canonical surface elements.
        assert!(out.source.contains("pub struct Counter;"));
        assert!(out.source.contains("pub struct CounterArgs"));
        assert!(out.source.contains("pub trait CounterWitnesses"));
        assert!(out.source.contains("pub struct DefaultCounterWitnesses"));
        assert!(out.source.contains("pub struct MockCounterWitnesses"));
        assert!(out.source.contains("impl MockCounterWitnesses"));
        assert!(out.source.contains("pub fn with"));
        assert!(out.source.contains("pub fn with_const"));
        assert!(out.source.contains("pub fn with_fallback"));
        assert!(out.source.contains("pub type CounterPrivateState = ();"));
        assert!(out.source.contains("pub struct DeployedCounter"));
        assert!(out.source.contains("pub struct CounterLedger"));
        assert!(out.source.contains("pub async fn increment"));
        assert!(out.source.contains("pub async fn round"));
        assert!(out.source.contains("PROVABLE_CIRCUITS"));
    }

    #[test]
    fn registry_marks_private_state_as_value() {
        let typed = load_typed_contract_ir("registry", &fixture_dir("registry")).unwrap();
        let out = emit(&typed).unwrap();
        assert!(out
            .source
            .contains("pub type RegistryPrivateState = ::serde_json::Value;"));
        assert!(out.source.contains("pub async fn increment_by"));
    }

    #[test]
    fn mint_emits_typed_circuit_arguments() {
        let typed = load_typed_contract_ir("mint", &fixture_dir("mint")).unwrap();
        let out = emit(&typed).unwrap();
        // The `mint` circuit takes (Bytes32, u64, Bytes32, ZswapCoinPublicKey).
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
        let out = emit(&typed).unwrap();
        assert!(out.source.contains("pub async fn deposit"));
        assert!(out.source.contains("pub async fn withdraw"));
    }
}
