//! Typed high-level dApp client handle (`<Name>Client`) and owned
//! zero-boilerplate ledger view (`<Name>LedgerView`).
//!
//! Eliminates manual `include_bytes!("*.runtime-ir.cbor")`, manual
//! `RuntimeValue::Array(...)` packing, string circuit names, and manual
//! `Contract::new(DefaultWitnesses)` ledger reader setup.

use proc_macro2::{Literal, TokenStream};
use quote::{format_ident, quote};

use moonproof_codegen_core::TypedContractIR;
use moonproof_runtime_ir::ir::{CircuitBody, LedgerField, Storage, TypeDescriptor};

use crate::rust::error::Result;
use crate::rust::naming::{ident, to_snake_case};
use crate::rust::surface::{encode_call_with, project_call_with, render_rust_type_with};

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
    let ledger_block = emit_ledger_view_block(typed)?;
    let client_block = emit_client_struct_block(typed)?;
    Ok(quote! {
        #ledger_block
        #client_block
    })
}

fn emit_ledger_view_block(typed: &TypedContractIR) -> Result<TokenStream> {
    let struct_prefix = typed.rust_struct_name();
    let client_name = format_ident!("{struct_prefix}Client");
    let default_w = format_ident!("{}", typed.default_witnesses_struct_name());
    let ledger_name = format_ident!("{}", typed.ledger_struct_name());
    let ledger_view_name = format_ident!("{struct_prefix}LedgerView");
    let ledger_view_methods = emit_ledger_view_delegates(typed)?;

    let artifact_doc = format!(
        "Build an in-memory [`Artifact`](::moonproof::__codegen::dapp::Artifact) \
         for `{}` from its embedded `RUNTIME_IR_CBOR` (no disk files required).",
        typed.contract_name
    );
    let view_doc = format!(
        "Owned, `'static` typed ledger view over a `{}` `ContractState`. \
         Constructed via [`ledger_from_state`] or [`{client_name}::ledger`].",
        typed.contract_name
    );
    let from_state_doc = format!(
        "Decode an owned `ContractState` for `{}` into a typed [`{ledger_view_name}`] \
         using a lazily cached schema executable.",
        typed.contract_name
    );

    Ok(quote! {
        #[doc = #artifact_doc]
        pub fn artifact() -> ::moonproof::__codegen::dapp::SdkResult<::moonproof::__codegen::dapp::Artifact> {
            ::moonproof::__codegen::dapp::Artifact::from_bytes(
                CONTRACT_NAME,
                RUNTIME_IR_CBOR,
                ::std::collections::HashMap::new(),
            )
            .map_err(::moonproof::__codegen::dapp::SdkError::from)
        }

        fn shared_schema_executable(
        ) -> ::moonproof::__codegen::dapp::SdkResult<::std::sync::Arc<IrExecutable<#default_w>>> {
            static EXEC: ::std::sync::OnceLock<::std::sync::Arc<IrExecutable<#default_w>>> =
                ::std::sync::OnceLock::new();
            if let ::std::option::Option::Some(exec) = EXEC.get() {
                return ::std::result::Result::Ok(::std::sync::Arc::clone(exec));
            }
            let exec = ::std::sync::Arc::new(
                IrExecutable::from_cbor_slice(
                    RUNTIME_IR_CBOR,
                    ::std::sync::Arc::new(#default_w),
                )
                .map_err(|e| {
                    ::moonproof::__codegen::dapp::SdkError::Chain(format!(
                        "load embedded IR for `{CONTRACT_NAME}`: {e}"
                    ))
                })?,
            );
            ::std::result::Result::Ok(::std::sync::Arc::clone(EXEC.get_or_init(|| exec)))
        }

        #[doc = #view_doc]
        pub struct #ledger_view_name {
            state: ContractState<InMemoryDB>,
            executable: ::std::sync::Arc<IrExecutable<#default_w>>,
        }

        impl #ledger_view_name {
            #[doc = "Borrow the underlying ledger reader view."]
            #[must_use]
            pub fn as_ledger(&self) -> #ledger_name<'_, #default_w> {
                ledger(&self.state, ::std::sync::Arc::clone(&self.executable))
            }

            #[doc = "Inspect the underlying raw `ContractState`."]
            #[must_use]
            pub fn state(&self) -> &ContractState<InMemoryDB> {
                &self.state
            }

            #( #ledger_view_methods )*
        }

        #[doc = #from_state_doc]
        pub fn ledger_from_state(
            state: ContractState<InMemoryDB>,
        ) -> ::moonproof::__codegen::dapp::SdkResult<#ledger_view_name> {
            let executable = shared_schema_executable()?;
            ::std::result::Result::Ok(#ledger_view_name { state, executable })
        }
    })
}

fn emit_client_struct_block(typed: &TypedContractIR) -> Result<TokenStream> {
    let struct_prefix = typed.rust_struct_name();
    let client_name = format_ident!("{struct_prefix}Client");
    let args_name = format_ident!("{}", typed.args_struct_name());
    let ledger_view_name = format_ident!("{struct_prefix}LedgerView");
    let lifecycle_methods = emit_client_lifecycle_methods(&args_name);
    let state_methods = emit_client_state_methods(&ledger_view_name);
    let merkle_methods = emit_historic_merkle_helpers(typed);
    let circuit_methods = emit_client_circuit_methods(typed)?;

    let client_doc = format!(
        "Typed high-level handle for the `{}` contract over a Moonproof \
         [`Client`](::moonproof::__codegen::dapp::Client) (simulator or live network).",
        typed.contract_name
    );

    Ok(quote! {
        #[doc = #client_doc]
        #[derive(::std::fmt::Debug, ::std::clone::Clone)]
        pub struct #client_name {
            handle: ::moonproof::__codegen::dapp::ContractHandle,
        }

        impl #client_name {
            #lifecycle_methods
            #state_methods
            #( #merkle_methods )*
            #( #circuit_methods )*
        }
    })
}

fn emit_client_lifecycle_methods(args_name: &proc_macro2::Ident) -> TokenStream {
    quote! {
        #[doc = "Deploy this contract on a simulator [`Client`](::moonproof::__codegen::dapp::Client) with custom witnesses using embedded `RUNTIME_IR_CBOR`."]
        pub async fn deploy<W: RuntimeWitnesses + 'static>(
            client: &::moonproof::__codegen::dapp::Client,
            args: #args_name,
            witnesses: W,
        ) -> ::moonproof::__codegen::dapp::SdkResult<Self> {
            let handle = client
                .deploy_from_ir(
                    CONTRACT_NAME,
                    RUNTIME_IR_CBOR,
                    <RuntimeValue as ::std::convert::From<#args_name>>::from(args),
                    ::std::sync::Arc::new(witnesses),
                )
                .await?;
            ::std::result::Result::Ok(Self { handle })
        }

        #[doc = "Deploy this contract on a simulator [`Client`](::moonproof::__codegen::dapp::Client) without witnesses."]
        pub async fn deploy_stateless(
            client: &::moonproof::__codegen::dapp::Client,
            args: #args_name,
        ) -> ::moonproof::__codegen::dapp::SdkResult<Self> {
            Self::deploy(client, args, ::moonproof::__codegen::dapp::NoWitnesses).await
        }

        #[doc = "Attach to a deployed contract address on a live network [`Client`](::moonproof::__codegen::dapp::Client) with custom witnesses using embedded `RUNTIME_IR_CBOR`."]
        pub fn attach<W: RuntimeWitnesses + 'static>(
            client: &::moonproof::__codegen::dapp::Client,
            address: impl ::std::convert::Into<::std::string::String>,
            witnesses: W,
        ) -> ::moonproof::__codegen::dapp::SdkResult<Self> {
            let handle = client.attach(
                CONTRACT_NAME,
                address,
                RUNTIME_IR_CBOR,
                ::std::sync::Arc::new(witnesses),
            )?;
            ::std::result::Result::Ok(Self { handle })
        }

        #[doc = "Attach to a deployed contract address on a live network [`Client`](::moonproof::__codegen::dapp::Client) without witnesses."]
        pub fn attach_stateless(
            client: &::moonproof::__codegen::dapp::Client,
            address: impl ::std::convert::Into<::std::string::String>,
        ) -> ::moonproof::__codegen::dapp::SdkResult<Self> {
            Self::attach(client, address, ::moonproof::__codegen::dapp::NoWitnesses)
        }

        #[doc = "Wrap an existing low-level [`ContractHandle`](::moonproof::__codegen::dapp::ContractHandle)."]
        #[must_use]
        pub fn from_handle(handle: ::moonproof::__codegen::dapp::ContractHandle) -> Self {
            Self { handle }
        }

        #[doc = "Access the underlying low-level [`ContractHandle`](::moonproof::__codegen::dapp::ContractHandle)."]
        #[must_use]
        pub fn raw(&self) -> &::moonproof::__codegen::dapp::ContractHandle {
            &self.handle
        }
    }
}

fn emit_client_state_methods(ledger_view_name: &proc_macro2::Ident) -> TokenStream {
    quote! {
        #[doc = "Lowercase 64-char hex contract address."]
        #[must_use]
        pub fn address(&self) -> &str {
            self.handle.address()
        }

        #[doc = "Decoded 32-byte contract address."]
        pub fn address_bytes(&self) -> ::moonproof::__codegen::dapp::SdkResult<[u8; 32]> {
            self.handle.address_bytes()
        }

        #[doc = "Fetch the contract's current on-chain `ContractState`."]
        pub async fn state(
            &self,
        ) -> ::moonproof::__codegen::dapp::SdkResult<::std::option::Option<ContractState<InMemoryDB>>> {
            self.handle.state().await
        }

        #[doc = "Fetch and decode the contract's current typed ledger view."]
        pub async fn ledger(
            &self,
        ) -> ::moonproof::__codegen::dapp::SdkResult<::std::option::Option<#ledger_view_name>> {
            match self.handle.state().await? {
                ::std::option::Option::Some(state) => {
                    ::std::result::Result::Ok(::std::option::Option::Some(
                        ledger_from_state(state)?,
                    ))
                }
                ::std::option::Option::None => {
                    ::std::result::Result::Ok(::std::option::Option::None)
                }
            }
        }

        #[doc = "Fetch a tagged-serialized snapshot for off-chain/holder proving."]
        pub async fn snapshot(
            &self,
        ) -> ::moonproof::__codegen::dapp::SdkResult<::moonproof::__codegen::dapp::ContractSnapshot> {
            self.handle.snapshot().await
        }
    }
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
                "Fetch a live Merkle inclusion proof for `leaf` from the `{}` \
                 `HistoricMerkleTree` field (index `{idx}`).",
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

    let mut params: Vec<TokenStream> = Vec::with_capacity(c.arguments.len());
    let mut arg_encodes: Vec<TokenStream> = Vec::with_capacity(c.arguments.len());
    for arg in &c.arguments {
        let n = ident(&to_snake_case(&arg.name));
        let t = render_rust_type_with(&arg.arg_type, Some(typed))?;
        params.push(quote! { #n: #t });
        let enc = encode_call_with(&arg.arg_type, Some(typed))?;
        arg_encodes.push(quote! {{
            let x: #t = #n;
            #enc
        }});
    }

    let args_expr: TokenStream = match c.arguments.len() {
        0 => quote! { RuntimeValue::Null },
        1 => {
            let only = &arg_encodes[0];
            quote! { #only }
        }
        _ => quote! {
            RuntimeValue::Array(::std::vec![ #( #arg_encodes ),* ])
        },
    };

    let is_unit_ret = matches!(&c.result_type, TypeDescriptor::Tuple { types } if types.is_empty());
    let ret_ty = render_rust_type_with(&c.result_type, Some(typed))?;
    let decode_expr: TokenStream = if is_unit_ret {
        quote! {
            let _ = __raw;
            ::std::result::Result::Ok(())
        }
    } else {
        let proj = project_call_with(&c.result_type, Some(typed))?;
        quote! {
            (|v: RuntimeValue| -> ::std::result::Result<
                #ret_ty,
                ::moonproof::__codegen::runtime::runtime_ir::value::ValueProjectionError,
            > {
                ::std::result::Result::Ok(#proj)
            })(__raw)
            .map_err(|e| {
                ::moonproof::__codegen::dapp::SdkError::Chain(format!(
                    "decoding return value of `{}.{}`: {e}",
                    CONTRACT_NAME,
                    #circuit_id_lit,
                ))
            })
        }
    };

    let call_doc = format!(
        "Invoke the `{}` circuit (simulator or live network) and decode its typed result.",
        c.name
    );
    let prove_doc = format!(
        "Generate an unbalanced ZK-proven transaction for the `{}` circuit without \
         balancing fees or submitting.",
        c.name
    );

    Ok(quote! {
        #[doc = #call_doc]
        pub async fn #call_method(
            &self,
            #( #params, )*
        ) -> ::moonproof::__codegen::dapp::SdkResult<#ret_ty> {
            let __args = #args_expr;
            let __raw = self.handle.call(#circuit_id_lit, __args).await?;
            #decode_expr
        }

        #[doc = #prove_doc]
        pub async fn #prove_method(
            &self,
            #( #params, )*
        ) -> ::moonproof::__codegen::dapp::SdkResult<::moonproof::__codegen::dapp::ProvenTx> {
            let __args = #args_expr;
            self.handle.prove(#circuit_id_lit, __args).await
        }
    })
}

#[allow(dead_code)]
fn _field_is_historic_merkle(f: &LedgerField) -> bool {
    matches!(f.storage, Storage::HistoricMerkleTree { .. })
}
