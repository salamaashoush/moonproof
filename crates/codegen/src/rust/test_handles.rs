//! Codegen for the `moonproof-test` integration.
//!
//! Emits, per contract:
//! - `impl<W> ::moonproof_test::Contract for <Name><W>`
//!   — wires the codegen-emitted contract bindings into the test
//!   harness for ANY witness implementation `W: <Name>Witnesses + Clone + Send + Sync + 'static`
//!   (including `Default<Name>Witnesses`, `Mock<Name>Witnesses`, and
//!   user-defined witness structs).
//! - `pub trait <Name>Calls` + `impl<W> <Name>Calls for ::moonproof_test::Deployed<<Name><W>>`
//!   — produces an extension trait + generic impl carrying one typed async
//!   fn per provable circuit. Args + return types are rendered from
//!   the IR walker so the typed test surface mirrors the typed
//!   contract surface emitted by `surface.rs`.
//!
//! The output references `::moonproof::__codegen::test::*`, so the
//! user's crate only needs to depend on `moonproof`.

use moonproof_codegen_core::TypedContractIR;
use moonproof_runtime_ir::ir::{CircuitBody, TypeDescriptor};
use proc_macro2::{Literal, TokenStream};
use quote::quote;

use crate::rust::naming::{ident, to_snake_case};
use crate::rust::surface::{
    encode_circuit_args, needs_custom_codec, project_expr_with, render_rust_type_with,
};

pub fn emit_test_handles(typed: &TypedContractIR) -> TokenStream {
    let zst = ident(&typed.rust_struct_name());
    let trait_name = ident(&typed.witnesses_trait_name());
    let default_w = ident(&typed.default_witnesses_struct_name());
    let args = ident(&typed.args_struct_name());
    let ledger = ident(&typed.ledger_struct_name());
    let calls_trait = ident(&format!("{}Calls", typed.rust_struct_name()));
    let name_lit = Literal::string(&typed.contract_name);

    let (trait_methods, impl_methods): (Vec<TokenStream>, Vec<TokenStream>) = typed
        .runtime_ir
        .circuits
        .iter()
        .filter(|c| c.exported && c.proof)
        .map(|c| emit_one_call_method(c, typed, &name_lit))
        .collect::<Result<Vec<_>, _>>()
        // On any render failure, fall back to no entries — the
        // contract still compiles, just without a typed test
        // surface for that circuit. Keeps codegen unblocked on
        // unknown TypeDescriptor variants until the renderer gains
        // support.
        .unwrap_or_default()
        .into_iter()
        .unzip();

    quote! {
        impl<W> ::moonproof::__codegen::test::Contract for #zst<W>
        where
            W: #trait_name + ::core::clone::Clone + ::core::marker::Send + ::core::marker::Sync + 'static,
        {
            type Witnesses = W;
            type ConstructorArgs = #args;
            type Ledger<'a> = #ledger<'a, W>;

            const NAME: &'static str = #name_lit;
            const PROVABLE_CIRCUITS: &'static [&'static str] = PROVABLE_CIRCUITS;

            fn build_executable() -> ::moonproof::__codegen::test::Result<
                ::std::sync::Arc<::moonproof::__codegen::test::ir::IrExecutable<Self::Witnesses>>,
            > {
                let mut default_w = ::core::option::Option::Some(#default_w);
                if let ::core::option::Option::Some(slot) =
                    (&mut default_w as &mut dyn ::core::any::Any)
                        .downcast_mut::<::core::option::Option<W>>()
                {
                    if let ::core::option::Option::Some(w) = slot.take() {
                        return Self::build_executable_with_witnesses(w);
                    }
                }
                ::core::result::Result::Err(
                    ::moonproof::__codegen::test::TestError::BuildExecutable {
                        contract: #name_lit,
                        source: ::moonproof::__codegen::anyhow::anyhow!(
                            "custom witness type `{}` requires `deploy_with_witnesses`",
                            ::core::any::type_name::<W>(),
                        ),
                    },
                )
            }

            fn build_executable_with_witnesses(
                w: Self::Witnesses,
            ) -> ::moonproof::__codegen::test::Result<
                ::std::sync::Arc<::moonproof::__codegen::test::ir::IrExecutable<Self::Witnesses>>,
            > {
                let contract = #zst::new(w).map_err(|e| {
                    ::moonproof::__codegen::test::TestError::BuildExecutable {
                        contract: #name_lit,
                        source: ::moonproof::__codegen::anyhow::anyhow!("{e}"),
                    }
                })?;
                ::core::result::Result::Ok(contract.executable().clone())
            }

            fn ctor_args_to_runtime_value(
                args: Self::ConstructorArgs,
            ) -> ::moonproof::__codegen::test::ir::RuntimeValue {
                <::moonproof::__codegen::test::ir::RuntimeValue as ::core::convert::From<
                    Self::ConstructorArgs,
                >>::from(args)
            }

            fn ledger<'a>(
                state: &'a ::moonproof::__codegen::test::chain::ContractState<
                    ::moonproof::__codegen::test::chain::InMemoryDB,
                >,
                executable: ::std::sync::Arc<
                    ::moonproof::__codegen::test::ir::IrExecutable<Self::Witnesses>,
                >,
            ) -> Self::Ledger<'a> {
                ledger(state, executable)
            }
        }

        pub trait #calls_trait {
            #( #trait_methods )*
        }

        impl<W> #calls_trait for ::moonproof::__codegen::test::Deployed<#zst<W>>
        where
            W: #trait_name + ::core::clone::Clone + ::core::marker::Send + ::core::marker::Sync + 'static,
        {
            #( #impl_methods )*
        }
    }
}

/// Emit the trait signature and impl method for one provable circuit.
fn emit_one_call_method(
    c: &CircuitBody,
    typed: &TypedContractIR,
    contract_lit: &Literal,
) -> Result<(TokenStream, TokenStream), crate::rust::error::RustEmitError> {
    let method = ident(&to_snake_case(&c.name));
    let circuit_lit = Literal::string(&c.name);
    let (params, args_expr) = encode_circuit_args(c, typed)?;
    let ret_ty = render_rust_type_with(&c.result_type, Some(typed))?;

    let is_unit = matches!(&c.result_type, TypeDescriptor::Tuple { types } if types.is_empty());
    let decode_body = if is_unit {
        quote! {
            let _ = __result_value;
            ::core::result::Result::Ok(())
        }
    } else if needs_custom_codec(&c.result_type) {
        let val_ident = quote! { __v };
        let proj = project_expr_with(&c.result_type, &val_ident, Some(typed))?;
        quote! {
            let decoded: ::core::result::Result<
                #ret_ty,
                ::moonproof::__codegen::runtime::ValueProjectionError,
            > = (|__v| ::core::result::Result::Ok(#proj))(__result_value);
            decoded.map_err(|e| ::moonproof::__codegen::test::TestError::Call {
                contract: #contract_lit,
                circuit: #circuit_lit.to_owned(),
                source: ::moonproof::__codegen::anyhow::anyhow!(
                    "decode return value as `{}`: {e:?}",
                    ::core::stringify!(#ret_ty),
                ),
            })
        }
    } else {
        quote! {
            let decoded: ::core::result::Result<#ret_ty, _> =
                ::core::convert::TryFrom::try_from(__result_value);
            decoded.map_err(|e| ::moonproof::__codegen::test::TestError::Call {
                contract: #contract_lit,
                circuit: #circuit_lit.to_owned(),
                source: ::moonproof::__codegen::anyhow::anyhow!(
                    "decode return value as `{}`: {e:?}",
                    ::core::stringify!(#ret_ty),
                ),
            })
        }
    };

    let trait_sig = quote! {
        fn #method(
            &mut self
            #( , #params )*
        ) -> impl ::core::future::Future<
            Output = ::moonproof::__codegen::test::Result<#ret_ty>,
        > + ::core::marker::Send;
    };

    let impl_fn = quote! {
        fn #method(
            &mut self
            #( , #params )*
        ) -> impl ::core::future::Future<
            Output = ::moonproof::__codegen::test::Result<#ret_ty>,
        > + ::core::marker::Send {
            async move {
                let __args_value = #args_expr;
                let __result_value: ::moonproof::__codegen::test::ir::RuntimeValue =
                    self.call_named(#circuit_lit, __args_value).await?;
                #decode_body
            }
        }
    };

    Ok((trait_sig, impl_fn))
}
