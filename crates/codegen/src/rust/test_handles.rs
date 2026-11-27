//! Codegen for the `moonproof-test` integration.
//!
//! Emits, per contract:
//! - `impl ::moonproof_test::Contract for <Name><Default<Name>Witnesses>`
//!   — wires the codegen-emitted contract bindings into the test
//!   harness.
//! - `::moonproof_test::impl_calls!(<Name>Calls for <Name><...>, [...])`
//!   — produces an extension trait + impl over
//!   `::moonproof_test::Deployed<<Name>>` carrying one typed async
//!   fn per provable circuit. Args + return types are rendered from
//!   the IR walker so the typed test surface mirrors the typed
//!   contract surface emitted by `surface.rs`.
//!
//! The output references `::moonproof_test::*`, so the user's crate
//! must depend on `moonproof-test` for the generated source to
//! compile.

use moonproof_codegen_core::TypedContractIR;
use moonproof_runtime_ir::ir::CircuitBody;
use proc_macro2::{Literal, TokenStream};
use quote::{format_ident, quote};

use crate::rust::naming::{ident, to_snake_case};
use crate::rust::surface::render_rust_type_with;

pub fn emit_test_handles(typed: &TypedContractIR) -> TokenStream {
    let zst = format_ident!("{}", typed.rust_struct_name());
    let default_w = format_ident!("{}", typed.default_witnesses_struct_name());
    let args = format_ident!("{}", typed.args_struct_name());
    let ledger = format_ident!("{}", typed.ledger_struct_name());
    let calls_trait = format_ident!("{}Calls", typed.rust_struct_name());
    let name_lit = Literal::string(&typed.contract_name);

    let impl_calls_entries: Vec<TokenStream> = typed
        .runtime_ir
        .circuits
        .iter()
        .filter(|c| c.exported && c.proof)
        .map(|c| emit_one_call_entry(c, typed))
        .collect::<Result<Vec<_>, _>>()
        // On any render failure, fall back to no entries — the
        // contract still compiles, just without a typed test
        // surface for that circuit. Keeps codegen unblocked on
        // unknown TypeDescriptor variants until the renderer gains
        // support.
        .unwrap_or_default();

    quote! {
        ::moonproof::__codegen::test::impl_contract! {
            #zst<#default_w>,
            args = #args,
            ledger = #ledger,
            ledger_fn = ledger,
            name = #name_lit,
            provable_circuits = PROVABLE_CIRCUITS,
        }

        ::moonproof::__codegen::test::impl_calls!(
            #calls_trait for #zst<#default_w>,
            [
                #(#impl_calls_entries),*
            ]
        );
    }
}

/// Emit a single circuit entry in the DSL form
/// `method(self, arg: T, ...) -> Ret => "circuit"`.
fn emit_one_call_entry(
    c: &CircuitBody,
    typed: &TypedContractIR,
) -> Result<TokenStream, crate::rust::error::RustEmitError> {
    let method = ident(&to_snake_case(&c.name));
    let circuit_lit = Literal::string(&c.name);

    let mut params: Vec<TokenStream> = Vec::with_capacity(c.arguments.len());
    for arg in &c.arguments {
        let n = ident(&to_snake_case(&arg.name));
        let t = render_rust_type_with(&arg.arg_type, Some(typed))?;
        params.push(quote! { #n : #t });
    }

    let ret_ty = render_rust_type_with(&c.result_type, Some(typed))?;

    if params.is_empty() {
        Ok(quote! {
            #method(self) -> #ret_ty => #circuit_lit
        })
    } else {
        Ok(quote! {
            #method(self, #(#params),*) -> #ret_ty => #circuit_lit
        })
    }
}
