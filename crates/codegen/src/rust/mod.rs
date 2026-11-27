//! In-process Rust emitter — turns a [`TypedContractIR`] into a
//! single Rust source file plus the contract's `runtime-ir.cbor`
//! carried as an `include_bytes!`-able sibling artifact.
//!
//! Output shape per contract — see top-level [`crate`] docs.
//!
//! Determinism: the IR's [`indexmap::IndexMap`] iteration order is
//! preserved end-to-end, and `prettyplease` formats output without
//! environment-dependent breaks, so two runs against the same IR
//! produce byte-identical sources.

pub(crate) mod client_handle;
pub(crate) mod decls;
pub(crate) mod error;
pub(crate) mod header;
pub(crate) mod naming;
pub(crate) mod surface;
pub(crate) mod test_handles;

use proc_macro2::TokenStream;
use quote::quote;

use moonproof_codegen_core::TypedContractIR;

pub use error::{Result, RustEmitError};

use crate::EmittedContract;

/// Emit one contract's Rust bindings. The result includes both the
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
    let ledger_view = surface::emit_ledger_reader(typed)?;
    let client_handle = client_handle::emit_client_handle(typed)?;
    let test_handles = test_handles::emit_test_handles(typed);

    // Everything generated lives inside `mod <contract>_impl { ... }`
    // and is re-exported via a glob `pub use`. Reasons:
    //
    // - Inner attrs (`#![allow]`, `#![doc]`) at file top break the
    //   `pub mod x { include!("counter.rs"); }` consumption pattern
    //   build.rs scaffolds use; outer attrs on a wrapping module work
    //   in both that pattern and the plain `mod x;` (file-as-module)
    //   pattern.
    // - Contract-named wrapper makes the inner module discoverable in
    //   error messages and trace dumps.
    let inner_mod_ident = quote::format_ident!("{}_impl", typed.contract_name);
    let module: TokenStream = quote! {
        #header
        mod #inner_mod_ident {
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
            #ledger_view
            #client_handle

            #test_handles
        }
        #[allow(unused_imports)]
        pub use #inner_mod_ident::*;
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
        pub const RUNTIME_IR_CBOR: &[u8] = include_bytes!(#filename);
    }
}
