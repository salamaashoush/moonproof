//! Typed high-level dApp client handle (`<Name>Client`) and owned
//! zero-boilerplate ledger view (`<Name>LedgerView`).
//!
//! Shared lifecycle / state / schema-caching boilerplate lives once in
//! `moonproof_dapp::impl_typed_client_base!`; generated code emits only the
//! contract-specific ledger getters, historic Merkle path helpers, and typed
//! circuit callers.

use proc_macro2::{Literal, TokenStream};
use quote::{format_ident, quote};

use moonproof_codegen_core::TypedContractIR;
use moonproof_runtime_ir::ir::{CircuitBody, Storage, TypeDescriptor};

use crate::rust::error::Result;
use crate::rust::naming::{ident, to_snake_case};
use crate::rust::surface::{
    encode_circuit_args, needs_custom_codec, projector_closure_with, render_rust_type_with,
};

/// Reserved method names on `<Name>Client`. If a contract happens to export a
/// provable circuit whose `snake_case` name collides with one of these, the
/// emitted circuit method gets a `_circuit` suffix so the module always
/// compiles cleanly.
const RESERVED_CLIENT_METHODS: &[&str] = &[
    "deploy",
    "deploy_stateless",
    "attach",
    "attach_stateless",
    "from_handle",
    "raw",
    "address",
    "address_bytes",
    "state",
    "ledger",
    "snapshot",
];

pub fn emit_client_handle(typed: &TypedContractIR) -> Result<TokenStream> {
    let struct_prefix = typed.rust_struct_name();
    let client_name = format_ident!("{struct_prefix}Client");
    let args_name = format_ident!("{}", typed.args_struct_name());
    let default_w = format_ident!("{}", typed.default_witnesses_struct_name());
    let ledger_name = format_ident!("{}", typed.ledger_struct_name());
    let ledger_view_name = format_ident!("{struct_prefix}LedgerView");

    let ledger_view_methods = emit_ledger_view_delegates(typed)?;
    let merkle_methods = emit_historic_merkle_helpers(typed);
    let circuit_methods = emit_client_circuit_methods(typed)?;

    let ledger_view_impl = if ledger_view_methods.is_empty() {
        TokenStream::new()
    } else {
        quote! {
            impl #ledger_view_name {
                #( #ledger_view_methods )*
            }
        }
    };

    let client_impl = if merkle_methods.is_empty() && circuit_methods.is_empty() {
        TokenStream::new()
    } else {
        quote! {
            impl #client_name {
                #( #merkle_methods )*
                #( #circuit_methods )*
            }
        }
    };

    Ok(quote! {
        ::moonproof::__codegen::dapp::impl_typed_client_base! {
            contract_name = CONTRACT_NAME,
            cbor = RUNTIME_IR_CBOR,
            args = #args_name,
            default_witnesses = #default_w,
            ledger = #ledger_name,
            ledger_fn = ledger,
            ledger_view = #ledger_view_name,
            client = #client_name,
        }

        #ledger_view_impl
        #client_impl
    })
}

fn emit_ledger_view_delegates(typed: &TypedContractIR) -> Result<Vec<TokenStream>> {
    let mut out = Vec::new();
    for f in &typed.runtime_ir.ledger {
        if !f.exported {
            continue;
        }
        let name = ident(&to_snake_case(&f.name));
        let doc = format!(
            "Read the `{}` ledger field (`{}`).",
            f.name,
            f.storage.kind()
        );
        let ret_ty: TokenStream = match &f.storage {
            Storage::Counter => quote! { u64 },
            Storage::Cell { of } => render_rust_type_with(of, Some(typed))?,
            Storage::Map { key, value } => {
                let k = render_rust_type_with(key, Some(typed))?;
                let v = render_rust_type_with(value, Some(typed))?;
                quote! { compact_rt::CompactMap<#k, #v> }
            }
            Storage::Set { of } => {
                let t = render_rust_type_with(of, Some(typed))?;
                quote! { compact_rt::CompactSet<#t> }
            }
            Storage::List { of } => {
                let t = render_rust_type_with(of, Some(typed))?;
                quote! { compact_rt::CompactList<#t> }
            }
            Storage::MerkleTree { .. } => quote! { ledger::MerkleTreeSnapshot },
            Storage::HistoricMerkleTree { .. } => quote! { ledger::HistoricMerkleTreeSnapshot },
        };
        out.push(quote! {
            #[doc = #doc]
            pub fn #name(&self) -> ::std::result::Result<#ret_ty, ContractRuntimeError> {
                self.as_ledger().#name()
            }
        });
    }
    Ok(out)
}

fn emit_historic_merkle_helpers(typed: &TypedContractIR) -> Vec<TokenStream> {
    let mut out = Vec::new();
    for (idx, f) in typed.runtime_ir.ledger.iter().enumerate() {
        if !f.exported {
            continue;
        }
        if matches!(f.storage, Storage::HistoricMerkleTree { .. }) {
            let snake = to_snake_case(&f.name);
            let method = ident(&format!("{snake}_merkle_path"));
            let field_lit = Literal::string(&f.name);
            let idx_lit = Literal::usize_unsuffixed(idx);
            let doc = format!(
                "Fetch a live Merkle inclusion proof for `leaf` from `{}` (index `{idx}`).",
                f.name
            );
            out.push(quote! {
                #[doc = #doc]
                pub async fn #method(
                    &self,
                    leaf: &[u8; 32],
                ) -> ::moonproof::__codegen::dapp::SdkResult<::std::option::Option<RuntimeValue>> {
                    self.handle.historic_merkle_path(#field_lit, #idx_lit, leaf).await
                }
            });
        }
    }
    out
}

fn emit_client_circuit_methods(typed: &TypedContractIR) -> Result<Vec<TokenStream>> {
    let mut out = Vec::new();
    for c in &typed.runtime_ir.circuits {
        if !c.exported || !c.proof {
            continue;
        }
        out.push(emit_one_client_circuit(c, typed)?);
    }
    Ok(out)
}

fn emit_one_client_circuit(c: &CircuitBody, typed: &TypedContractIR) -> Result<TokenStream> {
    let raw_snake = to_snake_case(&c.name);
    let call_method_name = if RESERVED_CLIENT_METHODS.contains(&raw_snake.as_str()) {
        format!("{raw_snake}_circuit")
    } else {
        raw_snake.clone()
    };
    let call_method = ident(&call_method_name);
    let prove_method = ident(&format!("prove_{raw_snake}"));
    let circuit_id_lit = Literal::string(&c.name);
    let (params, args_expr) = encode_circuit_args(c, typed)?;

    let is_unit_ret = matches!(&c.result_type, TypeDescriptor::Tuple { types } if types.is_empty());
    let ret_ty = render_rust_type_with(&c.result_type, Some(typed))?;
    let call_body = if is_unit_ret {
        quote! { self.handle.call_unit(#circuit_id_lit, #args_expr).await }
    } else if needs_custom_codec(&c.result_type) {
        let proj = projector_closure_with(&c.result_type, Some(typed))?;
        quote! { self.handle.call_typed_with(#circuit_id_lit, #args_expr, #proj).await }
    } else {
        quote! { self.handle.call_typed(#circuit_id_lit, #args_expr).await }
    };

    let call_doc = format!(
        "Invoke the `{}` circuit and decode its typed result.",
        c.name
    );
    let prove_doc = format!(
        "Generate an unbalanced ZK-proven transaction for the `{}` circuit.",
        c.name
    );

    Ok(quote! {
        #[doc = #call_doc]
        pub async fn #call_method(
            &self,
            #( #params, )*
        ) -> ::moonproof::__codegen::dapp::SdkResult<#ret_ty> {
            #call_body
        }

        #[doc = #prove_doc]
        pub async fn #prove_method(
            &self,
            #( #params, )*
        ) -> ::moonproof::__codegen::dapp::SdkResult<::moonproof::__codegen::dapp::ProvenTx> {
            self.handle.prove(#circuit_id_lit, #args_expr).await
        }
    })
}
