//! User-facing surface: contract ZST, args struct, witnesses trait,
//! private-state alias, deployed handle, ledger reader, per-circuit
//! typed methods, and deploy/join free functions.

use proc_macro2::{Literal, TokenStream};
use quote::quote;

use moonproof_codegen_core::{BindingKind, RustBinding, TypedContractIR};
use moonproof_runtime_ir::ir::{CircuitBody, LedgerField, Storage, TypeDescriptor};

use crate::rust::error::{Result, RustEmitError};
use crate::rust::naming::{ident, param_ident, to_snake_case, ty_from_str};

/// Resolve `descriptor` through codegen-core's `Resolver` and return
/// the user-facing Rust type token stream — qualified with `types::`
/// for nominals (struct / enum), including nominals nested inside
/// `Vector<N, T>` or `Tuple<...>`, so callers from outside the `types`
/// submodule resolve them cleanly.
///
/// Uses `typed`'s descriptor table when available so disambiguated
/// canonical names (such as `Either_d10`) match the exact declaration
/// emitted into `pub mod types`.
pub(crate) fn render_rust_type_with(
    d: &TypeDescriptor,
    typed: Option<&TypedContractIR>,
) -> Result<TokenStream> {
    match d {
        TypeDescriptor::Vector { length, elt_type } => {
            let inner = render_rust_type_with(elt_type, typed)?;
            let n_lit = Literal::usize_unsuffixed(*length as usize);
            Ok(quote! { [#inner; #n_lit] })
        }
        TypeDescriptor::Tuple { types } => {
            if types.is_empty() {
                return Ok(quote! { () });
            }
            let parts: Vec<TokenStream> = types
                .iter()
                .map(|t| render_rust_type_with(t, typed))
                .collect::<Result<Vec<_>>>()?;
            if parts.len() == 1 {
                let only = &parts[0];
                Ok(quote! { (#only,) })
            } else {
                Ok(quote! { (#( #parts ),*) })
            }
        }
        TypeDescriptor::Cell { of } | TypeDescriptor::Alias { of, .. } => {
            render_rust_type_with(of, typed)
        }
        TypeDescriptor::Struct { .. } | TypeDescriptor::Enum { .. } => {
            if let Some(t) = typed {
                if let Some(canonical) = find_canonical_nominal(d, t) {
                    let parsed = ty_from_str(&format!("types::{canonical}"))?;
                    return Ok(quote! { #parsed });
                }
            }
            let table = types_table();
            let mut resolver = moonproof_codegen_core::Resolver::new(table);
            let binding = resolver.resolve("ledger", d).map_err(RustEmitError::Core)?;
            let rendered = qualify_binding(&binding);
            let parsed = ty_from_str(&rendered)?;
            Ok(quote! { #parsed })
        }
        _ => {
            let table = types_table();
            let mut resolver = moonproof_codegen_core::Resolver::new(table);
            let binding = resolver.resolve("ledger", d).map_err(RustEmitError::Core)?;
            let rendered = qualify_binding(&binding);
            let parsed = ty_from_str(&rendered)?;
            Ok(quote! { #parsed })
        }
    }
}

fn find_canonical_nominal(d: &TypeDescriptor, typed: &TypedContractIR) -> Option<String> {
    for (id, desc) in &typed.runtime_ir.descriptors {
        if desc == d {
            if let Some(binding) = typed.descriptor_bindings.get(id) {
                match &binding.kind {
                    BindingKind::Struct(decl) | BindingKind::Enum(decl) => {
                        return Some(decl.canonical_name.clone());
                    }
                    _ => {}
                }
            }
        }
    }
    None
}

fn types_table() -> &'static moonproof_codegen_core::TypesTable {
    static TABLE: std::sync::OnceLock<moonproof_codegen_core::TypesTable> =
        std::sync::OnceLock::new();
    TABLE.get_or_init(moonproof_codegen_core::TypesTable::load)
}

fn qualify_binding(b: &RustBinding) -> String {
    match &b.kind {
        BindingKind::Struct(decl) | BindingKind::Enum(decl) => {
            format!("types::{}", decl.canonical_name)
        }
        _ => b.rendered.clone(),
    }
}

/// Whether `d` requires a custom encoder/projector instead of plain
/// `RuntimeValue::from` / `TryFrom<RuntimeValue>`.
pub(crate) fn needs_custom_codec(d: &TypeDescriptor) -> bool {
    match d {
        TypeDescriptor::Vector { .. } | TypeDescriptor::Contract { .. } => true,
        TypeDescriptor::Tuple { types } => types.iter().any(needs_custom_codec),
        TypeDescriptor::Cell { of } | TypeDescriptor::Alias { of, .. } => needs_custom_codec(of),
        _ => false,
    }
}

/// Build a `RuntimeValue` expression from `expr` of descriptor type `d`.
pub(crate) fn encode_expr_with(d: &TypeDescriptor, expr: &TokenStream) -> Result<TokenStream> {
    match d {
        TypeDescriptor::Vector { elt_type, .. } => {
            let elem_var = quote! { __el };
            let inner_enc = encode_expr_with(elt_type, &elem_var)?;
            Ok(quote! { compact_rt::encode_array(#expr, |__el| #inner_enc) })
        }
        TypeDescriptor::Tuple { types } if needs_custom_codec(d) => {
            let mut elems = Vec::with_capacity(types.len());
            for (idx, elem_ty) in types.iter().enumerate() {
                let index = syn::Index::from(idx);
                let elem_expr = quote! { __tup.#index };
                elems.push(encode_expr_with(elem_ty, &elem_expr)?);
            }
            Ok(quote! {{
                let __tup = #expr;
                RuntimeValue::Array(::std::vec![ #( #elems ),* ])
            }})
        }
        TypeDescriptor::Cell { of } | TypeDescriptor::Alias { of, .. } => {
            encode_expr_with(of, expr)
        }
        TypeDescriptor::Contract { .. } => {
            Ok(quote! { compact_rt::encode_contract_address(#expr) })
        }
        _ => Ok(quote! { RuntimeValue::from(#expr) }),
    }
}

/// Project a `RuntimeValue` expression `val` into the Rust type for `d`.
/// Evaluates inside a function returning `Result<_, ValueProjectionError>`.
pub(crate) fn project_expr_with(
    d: &TypeDescriptor,
    val: &TokenStream,
    typed: Option<&TypedContractIR>,
) -> Result<TokenStream> {
    let rust_ty = render_rust_type_with(d, typed)?;
    match d {
        TypeDescriptor::Vector { length, elt_type } => {
            let inner_ty = render_rust_type_with(elt_type, typed)?;
            let n_lit = Literal::usize_unsuffixed(*length as usize);
            let elem_var = quote! { __el };
            let inner_proj = project_expr_with(elt_type, &elem_var, typed)?;
            Ok(quote! {
                compact_rt::decode_array::<#inner_ty, #n_lit, _>(#val, |__el| Ok(#inner_proj))?
            })
        }
        TypeDescriptor::Tuple { types } if needs_custom_codec(d) => {
            let arity = Literal::usize_unsuffixed(types.len());
            let mut elems = Vec::with_capacity(types.len());
            for elem_ty in types {
                let next_expr = quote! { __iter.next().expect("checked length") };
                elems.push(project_expr_with(elem_ty, &next_expr, typed)?);
            }
            let tuple_expr = if elems.len() == 1 {
                let only = &elems[0];
                quote! { (#only,) }
            } else {
                quote! { (#( #elems ),*) }
            };
            Ok(quote! {{
                let __items = compact_rt::decode_array::<RuntimeValue, #arity, _>(#val, Ok)?;
                let mut __iter = __items.into_iter();
                #tuple_expr
            }})
        }
        TypeDescriptor::Cell { of } | TypeDescriptor::Alias { of, .. } => {
            project_expr_with(of, val, typed)
        }
        TypeDescriptor::Contract { .. } => {
            Ok(quote! { compact_rt::decode_contract_address(#val)? })
        }
        _ => Ok(quote! { <#rust_ty as ::std::convert::TryFrom<RuntimeValue>>::try_from(#val)? }),
    }
}

/// Build a projector closure `|v| Ok(...)` for `d` (used by `ledger_read::*_with`
/// and `ContractHandle::call_typed_with`).
pub(crate) fn projector_closure_with(
    d: &TypeDescriptor,
    typed: Option<&TypedContractIR>,
) -> Result<TokenStream> {
    let v = quote! { v };
    let body = project_expr_with(d, &v, typed)?;
    Ok(quote! { |v| Ok(#body) })
}

// ---------------------------------------------------------------------------
// Args struct (constructor arguments)
// ---------------------------------------------------------------------------

pub fn emit_args_struct(typed: &TypedContractIR) -> Result<TokenStream> {
    let name = ident(&typed.args_struct_name());
    let ctor_args = &typed.runtime_ir.constructor.arguments;
    if ctor_args.is_empty() {
        return Ok(quote! {
            #[doc = "Constructor arguments — this contract takes none."]
            #[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
            pub struct #name;

            impl ::std::convert::From<#name> for RuntimeValue {
                fn from(_: #name) -> Self {
                    RuntimeValue::Null
                }
            }
        });
    }
    let mut fields = Vec::with_capacity(ctor_args.len());
    let mut encodes: Vec<TokenStream> = Vec::with_capacity(ctor_args.len());
    for a in ctor_args {
        let n = ident(&to_snake_case(&a.name));
        let t = render_rust_type_with(&a.arg_type, Some(typed))?;
        fields.push(quote! { pub #n: #t });
        let field_expr = quote! { src.#n };
        encodes.push(encode_expr_with(&a.arg_type, &field_expr)?);
    }
    let field_doc = format!(
        "Constructor arguments parsed from `[contracts.{}.constructor_args]` in moonproof.toml.",
        typed.contract_name
    );
    let from_body: TokenStream = if encodes.len() == 1 {
        let only = &encodes[0];
        quote! { #only }
    } else {
        quote! { RuntimeValue::Array(::std::vec![ #( #encodes ),* ]) }
    };
    Ok(quote! {
        #[doc = #field_doc]
        #[derive(Debug, Clone)]
        pub struct #name {
            #( #fields ),*
        }

        impl ::std::convert::From<#name> for RuntimeValue {
            fn from(src: #name) -> Self {
                #from_body
            }
        }
    })
}

// ---------------------------------------------------------------------------
// Witnesses trait + default / mock aliases
// ---------------------------------------------------------------------------

pub fn emit_witnesses_trait(typed: &TypedContractIR) -> TokenStream {
    let trait_name = ident(&typed.witnesses_trait_name());
    let trait_doc = format!(
        "Host-supplied witness callback marker for the `{}` contract.",
        typed.contract_name,
    );
    quote! {
        #[doc = #trait_doc]
        pub trait #trait_name: RuntimeWitnesses + 'static {}
        impl<T: RuntimeWitnesses + 'static> #trait_name for T {}
    }
}

/// Re-export [`moonproof_runtime::ScriptedWitnesses`] under the per-contract
/// `Mock<Name>Witnesses` name (both type and value namespaces).
pub fn emit_mock_witnesses(typed: &TypedContractIR) -> TokenStream {
    let mock_name = ident(&typed.mock_witnesses_struct_name());
    let doc = format!(
        "Scripted-witnesses test helper for the `{}` contract.",
        typed.contract_name,
    );
    quote! {
        #[doc = #doc]
        pub use ::moonproof::__codegen::runtime::ScriptedWitnesses as #mock_name;
    }
}

/// Re-export [`moonproof_runtime::NoWitnesses`] under the per-contract
/// `Default<Name>Witnesses` name (both type and value namespaces).
pub fn emit_default_witnesses(typed: &TypedContractIR) -> TokenStream {
    let default_name = ident(&typed.default_witnesses_struct_name());
    let doc = format!(
        "Witness-free default for the `{}` contract.",
        typed.contract_name,
    );
    quote! {
        #[doc = #doc]
        pub use ::moonproof::__codegen::runtime::NoWitnesses as #default_name;
    }
}

// ---------------------------------------------------------------------------
// Private state alias
// ---------------------------------------------------------------------------

pub fn emit_private_state_alias(typed: &TypedContractIR) -> TokenStream {
    let alias = ident(&typed.private_state_alias_name());
    if typed.runtime_ir.witnesses.is_empty() {
        let doc = format!(
            "Private-state type for the `{}` contract (unit — no witnesses).",
            typed.contract_name,
        );
        quote! {
            #[doc = #doc]
            pub type #alias = ();
        }
    } else {
        let doc = format!(
            "Private-state type for the `{}` contract.",
            typed.contract_name,
        );
        quote! {
            #[doc = #doc]
            pub type #alias = RuntimeValue;
        }
    }
}

// ---------------------------------------------------------------------------
// Contract<W> — pure-compute typed wrapper around IrExecutable<W>.
// ---------------------------------------------------------------------------

pub fn emit_contract_struct_and_methods(
    typed: &TypedContractIR,
    _runtime_ir_module_path: &str,
) -> Result<TokenStream> {
    let zst = ident(&typed.rust_struct_name());
    let trait_name = ident(&typed.witnesses_trait_name());

    let zst_doc = format!(
        "Typed off-chain front-end for the `{}` contract wrapping `IrExecutable<W>`.",
        typed.contract_name,
    );

    let circuit_methods = emit_circuit_methods(typed)?;

    let circuit_impl = if circuit_methods.is_empty() {
        TokenStream::new()
    } else {
        quote! {
            impl<W: #trait_name + Clone + 'static> #zst<W> {
                #circuit_methods
            }
        }
    };

    Ok(quote! {
        ::moonproof::__codegen::runtime::define_contract_wrapper! {
            #[doc = #zst_doc]
            pub struct #zst<W: #trait_name>,
            cbor = RUNTIME_IR_CBOR
        }

        #circuit_impl
    })
}

// ---------------------------------------------------------------------------
// Constants — provable circuits + manifest digests
// ---------------------------------------------------------------------------

pub fn emit_const_block(typed: &TypedContractIR) -> TokenStream {
    let circuits: Vec<TokenStream> = typed
        .runtime_ir
        .constructor
        .register_operations
        .iter()
        .map(|name| {
            let lit = Literal::string(name);
            quote! { #lit }
        })
        .collect();
    let zst_name_lit = Literal::string(&typed.contract_name);

    let mut digest_consts: Vec<TokenStream> = Vec::new();
    for (circuit, e) in &typed.manifest.verifier_keys {
        let const_name = ident(&format!(
            "VK_DIGEST_{}",
            to_snake_case(circuit).to_uppercase()
        ));
        let value = Literal::string(&e.sha256);
        let doc = format!("Manifest sha256 of the verifier key for circuit `{circuit}`.");
        digest_consts.push(quote! {
            #[doc = #doc]
            pub const #const_name: &str = #value;
        });
    }

    quote! {
        #[doc = "Provable circuit names (the `register-operations` list from runtime-ir.cbor)."]
        pub const PROVABLE_CIRCUITS: &[&str] = &[ #( #circuits ),* ];

        #[doc = "User-facing contract identifier (the `[contracts.<name>]` key)."]
        pub const CONTRACT_NAME: &str = #zst_name_lit;

        #( #digest_consts )*
    }
}

// ---------------------------------------------------------------------------
// Per-circuit dispatch — emitted as methods on `Contract<W>`.
// ---------------------------------------------------------------------------

pub(crate) fn encode_circuit_args(
    c: &CircuitBody,
    typed: &TypedContractIR,
) -> Result<(Vec<TokenStream>, TokenStream)> {
    let mut params: Vec<TokenStream> = Vec::with_capacity(c.arguments.len());
    let mut arg_encodes: Vec<TokenStream> = Vec::with_capacity(c.arguments.len());
    for arg in &c.arguments {
        let n = param_ident(&arg.name);
        let t = render_rust_type_with(&arg.arg_type, Some(typed))?;
        params.push(quote! { #n: #t });
        let n_expr = quote! { #n };
        arg_encodes.push(encode_expr_with(&arg.arg_type, &n_expr)?);
    }

    let args_expr: TokenStream = match c.arguments.len() {
        0 => quote! { RuntimeValue::Null },
        1 => {
            let only = &arg_encodes[0];
            quote! { #only }
        }
        _ => quote! { RuntimeValue::Array(::std::vec![ #( #arg_encodes ),* ]) },
    };
    Ok((params, args_expr))
}

fn emit_circuit_methods(typed: &TypedContractIR) -> Result<TokenStream> {
    let mut methods = Vec::new();
    for c in &typed.runtime_ir.circuits {
        if !c.exported || !c.proof {
            continue;
        }
        methods.push(emit_one_circuit_method(c, typed)?);
    }
    Ok(quote! { #( #methods )* })
}

fn emit_one_circuit_method(c: &CircuitBody, typed: &TypedContractIR) -> Result<TokenStream> {
    let method = ident(&to_snake_case(&c.name));
    let circuit_id_lit = Literal::string(&c.name);
    let (params, args_expr) = encode_circuit_args(c, typed)?;

    let doc = format!("Run the `{}` circuit off-chain.", c.name);

    Ok(quote! {
        #[doc = #doc]
        pub async fn #method(
            &self,
            ctx: CircuitCallContext,
            #( #params, )*
        ) -> ::std::result::Result<
            ::moonproof::__codegen::runtime::executable::ExecuteCircuitResult,
            ContractRuntimeError,
        > {
            self.executable()
                .execute_circuit(#circuit_id_lit, ctx, #args_expr)
                .await
        }
    })
}

/// Emit the sync ledger view: `<Name>Ledger<'a, W>` + `pub fn ledger(...)`.
pub fn emit_ledger_reader(typed: &TypedContractIR) -> Result<TokenStream> {
    let ledger_name = ident(&typed.ledger_struct_name());
    let trait_name = ident(&typed.witnesses_trait_name());

    let mut field_methods = Vec::new();
    for (idx, f) in typed.runtime_ir.ledger.iter().enumerate() {
        if !f.exported {
            continue;
        }
        field_methods.push(emit_one_ledger_field(idx, f, typed)?);
    }

    let doc = format!(
        "Typed read-only view over the `{}` contract's ledger fields.",
        typed.contract_name,
    );
    let fn_doc = format!(
        "Decode the on-chain `ContractState` of `{}` into a typed read-only view.",
        typed.contract_name,
    );

    Ok(quote! {
        #[doc = #doc]
        pub struct #ledger_name<'a, W: #trait_name> {
            state: &'a ContractState<InMemoryDB>,
            executable: ::std::sync::Arc<IrExecutable<W>>,
        }

        impl<'a, W: #trait_name> #ledger_name<'a, W> {
            #( #field_methods )*
        }

        #[doc = #fn_doc]
        pub fn ledger<'a, W: #trait_name>(
            state: &'a ContractState<InMemoryDB>,
            executable: ::std::sync::Arc<IrExecutable<W>>,
        ) -> #ledger_name<'a, W> {
            #ledger_name { state, executable }
        }
    })
}

fn emit_one_ledger_field(
    index: usize,
    f: &LedgerField,
    typed: &TypedContractIR,
) -> Result<TokenStream> {
    let name = ident(&to_snake_case(&f.name));
    let storage_kind = f.storage.kind();
    let idx_lit = Literal::usize_unsuffixed(index);
    let field_lit = Literal::string(&f.name);
    let doc = format!("Read the `{}` ledger field (`{}`).", f.name, storage_kind);

    match &f.storage {
        Storage::Counter => Ok(quote! {
            #[doc = #doc]
            pub fn #name(&self) -> ::std::result::Result<u64, ContractRuntimeError> {
                ledger_read::read_counter(self.state, #idx_lit, #field_lit)
            }
        }),
        Storage::Cell { of } => {
            let ty = render_rust_type_with(of, Some(typed))?;
            let call = if needs_custom_codec(of) {
                let proj = projector_closure_with(of, Some(typed))?;
                quote! { ledger_read::read_cell_with(self.state, &self.executable, #idx_lit, #field_lit, #proj) }
            } else {
                quote! { ledger_read::read_cell(self.state, &self.executable, #idx_lit, #field_lit) }
            };
            Ok(quote! {
                #[doc = #doc]
                pub fn #name(&self) -> ::std::result::Result<#ty, ContractRuntimeError> {
                    #call
                }
            })
        }
        Storage::Map { key, value } => {
            let key_ty = render_rust_type_with(key, Some(typed))?;
            let val_ty = render_rust_type_with(value, Some(typed))?;
            let call = if needs_custom_codec(key) || needs_custom_codec(value) {
                let kp = projector_closure_with(key, Some(typed))?;
                let vp = projector_closure_with(value, Some(typed))?;
                quote! { ledger_read::read_map_with(self.state, &self.executable, #idx_lit, #field_lit, #kp, #vp) }
            } else {
                quote! { ledger_read::read_map(self.state, &self.executable, #idx_lit, #field_lit) }
            };
            Ok(quote! {
                #[doc = #doc]
                pub fn #name(&self) -> ::std::result::Result<compact_rt::CompactMap<#key_ty, #val_ty>, ContractRuntimeError> {
                    #call
                }
            })
        }
        Storage::Set { of } => {
            let ty = render_rust_type_with(of, Some(typed))?;
            let call = if needs_custom_codec(of) {
                let proj = projector_closure_with(of, Some(typed))?;
                quote! { ledger_read::read_set_with(self.state, &self.executable, #idx_lit, #field_lit, #proj) }
            } else {
                quote! { ledger_read::read_set(self.state, &self.executable, #idx_lit, #field_lit) }
            };
            Ok(quote! {
                #[doc = #doc]
                pub fn #name(&self) -> ::std::result::Result<compact_rt::CompactSet<#ty>, ContractRuntimeError> {
                    #call
                }
            })
        }
        Storage::List { of } => {
            let ty = render_rust_type_with(of, Some(typed))?;
            let call = if needs_custom_codec(of) {
                let proj = projector_closure_with(of, Some(typed))?;
                quote! { ledger_read::read_list_with(self.state, &self.executable, #idx_lit, #field_lit, #proj) }
            } else {
                quote! { ledger_read::read_list(self.state, &self.executable, #idx_lit, #field_lit) }
            };
            Ok(quote! {
                #[doc = #doc]
                pub fn #name(&self) -> ::std::result::Result<compact_rt::CompactList<#ty>, ContractRuntimeError> {
                    #call
                }
            })
        }
        Storage::MerkleTree { .. } => Ok(quote! {
            #[doc = #doc]
            pub fn #name(&self) -> ::std::result::Result<ledger::MerkleTreeSnapshot, ContractRuntimeError> {
                ledger_read::read_merkle_tree(self.state, #idx_lit, #field_lit)
            }
        }),
        Storage::HistoricMerkleTree { .. } => Ok(quote! {
            #[doc = #doc]
            pub fn #name(&self) -> ::std::result::Result<ledger::HistoricMerkleTreeSnapshot, ContractRuntimeError> {
                ledger_read::read_historic_merkle_tree(self.state, #idx_lit, #field_lit)
            }
        }),
    }
}

// All type-name rendering goes through `render_rust_type_with` above.
