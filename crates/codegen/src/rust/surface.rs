//! User-facing surface: contract ZST, args struct, witnesses trait,
//! private-state alias, deployed handle, ledger reader, per-circuit
//! typed methods, and deploy/join free functions.

use proc_macro2::{Ident, Literal, TokenStream};
use quote::quote;

use moonproof_codegen_core::{BindingKind, RustBinding, TypedContractIR};
use moonproof_runtime_ir::ir::{CircuitBody, LedgerField, Storage, TypeDescriptor};

use crate::rust::error::{Result, RustEmitError};
use crate::rust::naming::{ident, to_snake_case, ty_from_str};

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

/// Build a `RuntimeValue` from an in-scope binding `x: rust_type`.
/// Pure trait call for primitives / `[u8; N]` / nominals; explicit
/// inline construction for the composite shapes (`Vector<N, T>`,
/// `Tuple<...>`) that have no blanket `From<[T; N]>` impl in stable
/// Rust.
pub(crate) fn encode_call_with(
    d: &TypeDescriptor,
    typed: Option<&TypedContractIR>,
) -> Result<TokenStream> {
    match d {
        TypeDescriptor::Vector { length, elt_type } => {
            let inner_ty = render_rust_type_with(elt_type, typed)?;
            let inner_enc = encode_call_with(elt_type, typed)?;
            let n_lit = Literal::usize_unsuffixed(*length as usize);
            Ok(quote! {{
                let mut __out: ::std::vec::Vec<::moonproof::__codegen::runtime::runtime_ir::RuntimeValue> =
                    ::std::vec::Vec::with_capacity(#n_lit);
                for x in <[#inner_ty; #n_lit] as ::std::iter::IntoIterator>::into_iter(x) {
                    __out.push(#inner_enc);
                }
                ::moonproof::__codegen::runtime::runtime_ir::RuntimeValue::Array(__out)
            }})
        }
        TypeDescriptor::Tuple { types } if contains_vector(d) => {
            let mut elems = Vec::with_capacity(types.len());
            for (idx, elem_ty) in types.iter().enumerate() {
                let index = syn::Index::from(idx);
                let inner_ty = render_rust_type_with(elem_ty, typed)?;
                let inner_enc = encode_call_with(elem_ty, typed)?;
                elems.push(quote! {{
                    let x: #inner_ty = x.#index;
                    #inner_enc
                }});
            }
            Ok(quote! {
                ::moonproof::__codegen::runtime::runtime_ir::RuntimeValue::Array(::std::vec![ #( #elems ),* ])
            })
        }
        TypeDescriptor::Cell { of } | TypeDescriptor::Alias { of, .. } => {
            encode_call_with(of, typed)
        }
        TypeDescriptor::Contract { .. } => Ok(quote! {{
            let mut __obj: ::std::collections::BTreeMap<
                ::std::string::String,
                ::moonproof::__codegen::runtime::runtime_ir::RuntimeValue,
            > = ::std::collections::BTreeMap::new();
            __obj.insert(
                "bytes".to_owned(),
                ::moonproof::__codegen::runtime::runtime_ir::RuntimeValue::Bytes(x.to_vec()),
            );
            ::moonproof::__codegen::runtime::runtime_ir::RuntimeValue::Object(__obj)
        }}),
        // Boolean / Counter / Uint / Bytes / Field / Opaque / Tuple /
        // Struct / Enum all hit a `From<T> for RuntimeValue` impl
        // (primitive From in `runtime-ir`, tuple From up to arity 12,
        // nominal From emitted by `decls.rs`).
        _ => Ok(quote! {
            <::moonproof::__codegen::runtime::runtime_ir::RuntimeValue as ::std::convert::From<_>>::from(x)
        }),
    }
}

/// Project a `RuntimeValue` (in scope as `v`) into `rust_type`.
pub(crate) fn project_call_with(
    d: &TypeDescriptor,
    typed: Option<&TypedContractIR>,
) -> Result<TokenStream> {
    let rust_ty = render_rust_type_with(d, typed)?;
    match d {
        TypeDescriptor::Vector { length, elt_type } => {
            let inner_ty = render_rust_type_with(elt_type, typed)?;
            let inner_proj = project_call_with(elt_type, typed)?;
            let n_lit = Literal::usize_unsuffixed(*length as usize);
            Ok(quote! {{
                let mut __arr_v = match v {
                    ::moonproof::__codegen::runtime::runtime_ir::RuntimeValue::Array(a) => a,
                    other => return ::std::result::Result::Err(
                        ::moonproof::__codegen::runtime::runtime_ir::value::ValueProjectionError::new(
                            format!("expected Vector array, got {}", other.type_label())
                        )
                    ),
                };
                if __arr_v.len() != #n_lit {
                    return ::std::result::Result::Err(
                        ::moonproof::__codegen::runtime::runtime_ir::value::ValueProjectionError::new(
                            format!("Vector expected {} elements, got {}", #n_lit, __arr_v.len())
                        )
                    );
                }
                let mut __vec: ::std::vec::Vec<#inner_ty> = ::std::vec::Vec::with_capacity(#n_lit);
                for __child in __arr_v.drain(..) {
                    let v: ::moonproof::__codegen::runtime::runtime_ir::RuntimeValue = __child;
                    __vec.push(#inner_proj);
                }
                let __arr: [#inner_ty; #n_lit] = __vec.try_into().map_err(|_| {
                    ::moonproof::__codegen::runtime::runtime_ir::value::ValueProjectionError::new(
                        "Vector length mismatch after projection".to_owned()
                    )
                })?;
                __arr
            }})
        }
        TypeDescriptor::Tuple { types } if contains_vector(d) => {
            let arity = Literal::usize_unsuffixed(types.len());
            let mut elems = Vec::with_capacity(types.len());
            for elem_ty in types {
                let inner_proj = project_call_with(elem_ty, typed)?;
                elems.push(quote! {{
                    let v: ::moonproof::__codegen::runtime::runtime_ir::RuntimeValue = __iter.next().expect("checked length");
                    #inner_proj
                }});
            }
            let tuple_expr = if elems.len() == 1 {
                let only = &elems[0];
                quote! { (#only,) }
            } else {
                quote! { (#( #elems ),*) }
            };
            Ok(quote! {{
                let mut __arr_v = match v {
                    ::moonproof::__codegen::runtime::runtime_ir::RuntimeValue::Array(a) => a,
                    other => return ::std::result::Result::Err(
                        ::moonproof::__codegen::runtime::runtime_ir::value::ValueProjectionError::new(
                            format!("expected Tuple array, got {}", other.type_label())
                        )
                    ),
                };
                if __arr_v.len() != #arity {
                    return ::std::result::Result::Err(
                        ::moonproof::__codegen::runtime::runtime_ir::value::ValueProjectionError::new(
                            format!("Tuple expected {} elements, got {}", #arity, __arr_v.len())
                        )
                    );
                }
                let mut __iter = __arr_v.drain(..);
                #tuple_expr
            }})
        }
        TypeDescriptor::Cell { of } | TypeDescriptor::Alias { of, .. } => {
            project_call_with(of, typed)
        }
        TypeDescriptor::Contract { .. } => Ok(quote! {{
            let __bytes_v = match v {
                ::moonproof::__codegen::runtime::runtime_ir::RuntimeValue::Object(mut __o) => {
                    __o.remove("bytes").ok_or_else(|| {
                        ::moonproof::__codegen::runtime::runtime_ir::value::ValueProjectionError::new(
                            "expected `bytes` field in ContractAddress object".to_owned(),
                        )
                    })?
                }
                other @ ::moonproof::__codegen::runtime::runtime_ir::RuntimeValue::Bytes(_) => other,
                other => {
                    return ::std::result::Result::Err(
                        ::moonproof::__codegen::runtime::runtime_ir::value::ValueProjectionError::new(
                            format!("expected ContractAddress Object or Bytes, got {}", other.type_label()),
                        ),
                    );
                }
            };
            <[u8; 32] as ::std::convert::TryFrom<::moonproof::__codegen::runtime::runtime_ir::RuntimeValue>>::try_from(__bytes_v)?
        }}),
        _ => Ok(quote! {
            <#rust_ty as ::std::convert::TryFrom<::moonproof::__codegen::runtime::runtime_ir::RuntimeValue>>::try_from(v)?
        }),
    }
}

pub(crate) fn contains_vector(d: &TypeDescriptor) -> bool {
    match d {
        TypeDescriptor::Vector { .. } => true,
        TypeDescriptor::Tuple { types } => types.iter().any(contains_vector),
        TypeDescriptor::Cell { of } | TypeDescriptor::Alias { of, .. } => contains_vector(of),
        _ => false,
    }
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

            #[doc = "Encodes the (empty) constructor args as the runtime-IR payload `IrExecutable::initialize` consumes. Always `RuntimeValue::Null` for unit args."]
            impl ::std::convert::From<#name> for ::moonproof::__codegen::runtime::runtime_ir::RuntimeValue {
                fn from(_: #name) -> Self {
                    ::moonproof::__codegen::runtime::runtime_ir::RuntimeValue::Null
                }
            }
        });
    }
    let mut fields = Vec::with_capacity(ctor_args.len());
    let mut field_idents: Vec<proc_macro2::Ident> = Vec::with_capacity(ctor_args.len());
    let mut encodes: Vec<TokenStream> = Vec::with_capacity(ctor_args.len());
    for a in ctor_args {
        let n = ident(&to_snake_case(&a.name));
        let t = render_rust_type_with(&a.arg_type, Some(typed))?;
        fields.push(quote! { pub #n: #t });
        let enc = encode_call_with(&a.arg_type, Some(typed))?;
        encodes.push(quote! {{
            let x: #t = src.#n;
            #enc
        }});
        field_idents.push(n);
    }
    let _ = field_idents;
    let field_doc = format!(
        "Constructor arguments parsed from `[contracts.{}.constructor_args]` in moonproof.toml.",
        typed.contract_name
    );
    let from_body: TokenStream = if encodes.len() == 1 {
        let only = &encodes[0];
        quote! { #only }
    } else {
        quote! {
            ::moonproof::__codegen::runtime::runtime_ir::RuntimeValue::Array(::std::vec![
                #( #encodes ),*
            ])
        }
    };
    Ok(quote! {
        #[doc = #field_doc]
        #[derive(Debug, Clone)]
        pub struct #name {
            #( #fields ),*
        }

        impl ::std::convert::From<#name> for ::moonproof::__codegen::runtime::runtime_ir::RuntimeValue {
            fn from(src: #name) -> Self {
                #from_body
            }
        }
    })
}

// ---------------------------------------------------------------------------
// Witnesses trait + default ZST
// ---------------------------------------------------------------------------

pub fn emit_witnesses_trait(typed: &TypedContractIR) -> TokenStream {
    let trait_name = ident(&typed.witnesses_trait_name());
    let trait_doc = format!(
        "Host-supplied witness callback for the `{}` contract.  \
         Implementors implement [`moonproof_runtime::witnesses::Witnesses`]; \
         this trait is a thin marker that scopes the implementation to one \
         contract.  Witness-having contracts must supply a real impl; \
         witness-free contracts can use [`{}`].",
        typed.contract_name,
        typed.default_witnesses_struct_name(),
    );
    quote! {
        #[doc = #trait_doc]
        pub trait #trait_name: RuntimeWitnesses + 'static {}
        impl<T: RuntimeWitnesses + 'static> #trait_name for T {}
    }
}

/// Emit a `Mock<Name>Witnesses` test helper. The struct stores per-witness
/// scripted callbacks; missing entries fall through to a `fallback` (or
/// error if none registered). Tests use this to drive contract-call paths
/// without authoring a full `Witnesses` impl.
pub fn emit_mock_witnesses(typed: &TypedContractIR) -> TokenStream {
    let mock_name = ident(&typed.mock_witnesses_struct_name());
    let contract = &typed.contract_name;
    let doc = format!(
        "Scripted-witnesses test helper for the `{contract}` contract. \
         Register per-witness callbacks with [`{mock}::with`] / \
         [`{mock}::with_const`]; unscripted witnesses fall through to the \
         registered fallback (or error). For tests only — production code \
         should implement [`{trait_name}`] directly.",
        mock = typed.mock_witnesses_struct_name(),
        trait_name = typed.witnesses_trait_name(),
    );
    let builder = mock_witnesses_builder(&mock_name);
    let dispatch = mock_witnesses_dispatch(&mock_name);
    quote! {
        #[doc = #doc]
        pub struct #mock_name {
            scripts: ::std::collections::HashMap<
                ::std::string::String,
                ::std::sync::Arc<
                    dyn ::std::ops::Fn(
                            &::moonproof::__codegen::runtime::runtime_ir::RuntimeValue,
                            &::moonproof::__codegen::runtime::runtime_ir::RuntimeValue,
                        )
                            -> ::moonproof::__codegen::runtime::IrResult<
                                ::moonproof::__codegen::runtime::witnesses::WitnessResult,
                            >
                        + ::std::marker::Send
                        + ::std::marker::Sync,
                >,
            >,
            fallback: ::std::option::Option<
                ::std::sync::Arc<
                    dyn ::std::ops::Fn(
                            &str,
                            &::moonproof::__codegen::runtime::runtime_ir::RuntimeValue,
                            &::moonproof::__codegen::runtime::runtime_ir::RuntimeValue,
                        )
                            -> ::moonproof::__codegen::runtime::IrResult<
                                ::moonproof::__codegen::runtime::witnesses::WitnessResult,
                            >
                        + ::std::marker::Send
                        + ::std::marker::Sync,
                >,
            >,
        }

        impl ::std::fmt::Debug for #mock_name {
            fn fmt(&self, f: &mut ::std::fmt::Formatter<'_>) -> ::std::fmt::Result {
                f.debug_struct(stringify!(#mock_name))
                    .field("scripts", &self.scripts.keys().collect::<::std::vec::Vec<_>>())
                    .field("has_fallback", &self.fallback.is_some())
                    .finish()
            }
        }

        impl ::std::default::Default for #mock_name {
            fn default() -> Self {
                Self {
                    scripts: ::std::collections::HashMap::new(),
                    fallback: ::std::option::Option::None,
                }
            }
        }

        #builder
        #dispatch
    }
}

fn mock_witnesses_builder(mock_name: &Ident) -> TokenStream {
    quote! {
        impl #mock_name {
            #[doc = "Construct an empty mock — every witness invocation errors until scripted."]
            #[must_use]
            pub fn new() -> Self {
                ::std::default::Default::default()
            }

            #[doc = "Register a callback for `witness_name`. The callback receives the \
                     JSON-shaped circuit args + current private state and returns a \
                     `WitnessResult`."]
            #[must_use]
            pub fn with<F>(mut self, witness_name: impl Into<::std::string::String>, f: F) -> Self
            where
                F: ::std::ops::Fn(
                        &::moonproof::__codegen::runtime::runtime_ir::RuntimeValue,
                        &::moonproof::__codegen::runtime::runtime_ir::RuntimeValue,
                    )
                        -> ::moonproof::__codegen::runtime::IrResult<
                            ::moonproof::__codegen::runtime::witnesses::WitnessResult,
                        >
                    + ::std::marker::Send
                    + ::std::marker::Sync
                    + 'static,
            {
                self.scripts.insert(witness_name.into(), ::std::sync::Arc::new(f));
                self
            }

            #[doc = "Register a constant-value callback for `witness_name` — returns \
                     `observed` to the circuit and threads `next_private_state` forward."]
            #[must_use]
            pub fn with_const(
                self,
                witness_name: impl Into<::std::string::String>,
                observed: ::moonproof::__codegen::runtime::runtime_ir::RuntimeValue,
                next_private_state: ::moonproof::__codegen::runtime::runtime_ir::RuntimeValue,
            ) -> Self {
                self.with(witness_name, move |_args, _ps| {
                    ::std::result::Result::Ok(::moonproof::__codegen::runtime::witnesses::WitnessResult {
                        observed: observed.clone(),
                        next_private_state: next_private_state.clone(),
                    })
                })
            }

            #[doc = "Register a fallback for any unscripted witness invocation."]
            #[must_use]
            pub fn with_fallback<F>(mut self, f: F) -> Self
            where
                F: ::std::ops::Fn(
                        &str,
                        &::moonproof::__codegen::runtime::runtime_ir::RuntimeValue,
                        &::moonproof::__codegen::runtime::runtime_ir::RuntimeValue,
                    )
                        -> ::moonproof::__codegen::runtime::IrResult<
                            ::moonproof::__codegen::runtime::witnesses::WitnessResult,
                        >
                    + ::std::marker::Send
                    + ::std::marker::Sync
                    + 'static,
            {
                self.fallback = ::std::option::Option::Some(::std::sync::Arc::new(f));
                self
            }
        }
    }
}

fn mock_witnesses_dispatch(mock_name: &Ident) -> TokenStream {
    quote! {
        impl RuntimeWitnesses for #mock_name {
            fn invoke(
                &self,
                witness_name: &str,
                args: &::moonproof::__codegen::runtime::runtime_ir::RuntimeValue,
                private_state: &::moonproof::__codegen::runtime::runtime_ir::RuntimeValue,
            ) -> ::moonproof::__codegen::runtime::IrResult<::moonproof::__codegen::runtime::witnesses::WitnessResult> {
                if let ::std::option::Option::Some(f) = self.scripts.get(witness_name) {
                    return f(args, private_state);
                }
                if let ::std::option::Option::Some(f) = self.fallback.as_ref() {
                    return f(witness_name, args, private_state);
                }
                ::std::result::Result::Err(::moonproof::__codegen::runtime::IrDriverError::Witness(format!(
                    "mock witnesses received invocation for '{witness_name}' but no script \
                     or fallback was registered; call `.with(\"{witness_name}\", ...)` \
                     before deploy"
                )))
            }
        }
    }
}

pub fn emit_default_witnesses(typed: &TypedContractIR) -> TokenStream {
    let default_name = ident(&typed.default_witnesses_struct_name());
    let has_witnesses = !typed.runtime_ir.witnesses.is_empty();
    let doc = if has_witnesses {
        format!(
            "No-op witnesses ZST.  This contract declares witnesses; \
             calling [`{}::deploy`] / [`{}::join`] with this default \
             returns a clear error at the first witness invocation.  \
             Pass a real implementation to [`{}::deploy_with_witnesses`].",
            typed.rust_struct_name(),
            typed.rust_struct_name(),
            typed.rust_struct_name(),
        )
    } else {
        format!(
            "Witness-free default for the `{}` contract.  Returns an \
             error if any witness is invoked — but the contract \
             declares none, so the default is always safe.",
            typed.contract_name,
        )
    };
    quote! {
        #[doc = #doc]
        #[derive(Debug, Clone, Copy, Default)]
        pub struct #default_name;

        impl RuntimeWitnesses for #default_name {
            fn invoke(
                &self,
                witness_name: &str,
                _args: &::moonproof::__codegen::runtime::runtime_ir::RuntimeValue,
                _private_state: &::moonproof::__codegen::runtime::runtime_ir::RuntimeValue,
            ) -> ::moonproof::__codegen::runtime::IrResult<::moonproof::__codegen::runtime::witnesses::WitnessResult> {
                Err(::moonproof::__codegen::runtime::IrDriverError::Witness(format!(
                    "default witnesses provider received invocation for '{witness_name}'; \
                     supply a real Witnesses impl via deploy_with_witnesses / join_with_witnesses",
                )))
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Private state alias
// ---------------------------------------------------------------------------

pub fn emit_private_state_alias(typed: &TypedContractIR) -> TokenStream {
    let alias = ident(&typed.private_state_alias_name());
    if typed.runtime_ir.witnesses.is_empty() {
        let doc = format!(
            "Private-state type for the `{}` contract.  This contract \
             declares no witnesses, so the private state is unit.",
            typed.contract_name,
        );
        quote! {
            #[doc = #doc]
            pub type #alias = ();
        }
    } else {
        let doc = format!(
            "Private-state type for the `{}` contract.  Opaque \
             JSON-shaped — host code re-aliases this to its own \
             typed structure when convenient.",
            typed.contract_name,
        );
        quote! {
            #[doc = #doc]
            pub type #alias = ::moonproof::__codegen::runtime::runtime_ir::RuntimeValue;
        }
    }
}

// ---------------------------------------------------------------------------
// Contract<W> — pure-compute typed wrapper around IrExecutable<W>.
// Mirrors the upstream `compactc` TS `class Contract<PS, W>`: holds
// witnesses + the IR-driven executor, exposes per-circuit dispatch
// (off-chain) and constructor execution. Lifecycle (deploy / join /
// submit / find / call-tx) is NOT emitted here — users invoke
// `moonproof_contracts::deploy_contract(contract.executable(), ...)` etc.
// directly. Keeps generated code wasm-friendly with zero host imports.
// ---------------------------------------------------------------------------

pub fn emit_contract_struct_and_methods(
    typed: &TypedContractIR,
    _runtime_ir_module_path: &str,
) -> Result<TokenStream> {
    let zst = ident(&typed.rust_struct_name());
    let trait_name = ident(&typed.witnesses_trait_name());

    let zst_doc = format!(
        "Typed front-end for the `{}` contract — wraps an `IrExecutable<W>` \
         that runs circuits off-chain. Lifecycle (deploy / call / submit) \
         lives in `moonproof_contracts`; pass `contract.executable()` into \
         those host fns when you need to push state on-chain.",
        typed.contract_name,
    );

    let circuit_methods = emit_circuit_methods(typed)?;

    Ok(quote! {
        #[doc = #zst_doc]
        pub struct #zst<W: #trait_name> {
            witnesses: ::std::sync::Arc<W>,
            executable: ::std::sync::Arc<IrExecutable<W>>,
        }

        impl<W: #trait_name + Clone + 'static> #zst<W> {
            #[doc = "Construct from caller-supplied witnesses. The IR CBOR is bundled at codegen time."]
            pub fn new(witnesses: W) -> IrResult<Self> {
                let witnesses = ::std::sync::Arc::new(witnesses);
                let exec = IrExecutable::from_cbor_slice(RUNTIME_IR_CBOR, witnesses.clone())?;
                Ok(Self {
                    witnesses,
                    executable: ::std::sync::Arc::new(exec),
                })
            }

            #[doc = "Attach verifier keys to the underlying executable."]
            #[must_use]
            pub fn with_verifier_keys(
                mut self,
                keys: ::std::collections::HashMap<CircuitId, VerifierKey>,
            ) -> Self {
                let exec = ::std::sync::Arc::make_mut(&mut self.executable);
                exec.set_verifier_keys(
                    keys.into_iter()
                        .map(|(id, vk)| (id.as_str().to_owned(), vk))
                        .collect(),
                );
                self
            }

            #[doc = "Witnesses bundle bound to this contract instance."]
            #[must_use]
            pub fn witnesses(&self) -> &::std::sync::Arc<W> {
                &self.witnesses
            }

            #[doc = "Underlying IR executable. Pass into `moonproof_contracts::deploy_contract` / `find_deployed_contract` to drive on-chain lifecycle."]
            #[must_use]
            pub fn executable(&self) -> &::std::sync::Arc<IrExecutable<W>> {
                &self.executable
            }

            #[doc = "Run the contract constructor off-chain. Returns the initial state + private state + zswap local state."]
            pub async fn initial_state(
                &self,
                ctx: ConstructorContext,
            ) -> ::std::result::Result<
                ::moonproof::__codegen::runtime::executable::InitializeResult,
                ContractRuntimeError,
            > {
                self.executable.initialize(ctx, RuntimeValue::Null).await
            }

            #circuit_methods
        }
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
// Per-circuit dispatch — emitted as methods on `Contract<W>`. Each one
// runs the named circuit OFF-CHAIN via `IrExecutable::execute_circuit`
// and returns the runtime's `ExecuteCircuitResult` (transcripts +
// next state). Lifecycle wrappers (deploy / call-tx / submit) live in
// `moonproof_contracts` — users call those directly with
// `contract.executable()` when they want on-chain effects.
// ---------------------------------------------------------------------------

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

    let mut params: Vec<TokenStream> = Vec::new();
    let mut arg_encodes: Vec<TokenStream> = Vec::new();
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
    let _ = typed;

    let args_expr: TokenStream = match c.arguments.len() {
        0 => quote! { ::moonproof::__codegen::runtime::runtime_ir::RuntimeValue::Null },
        1 => {
            let only = &arg_encodes[0];
            quote! { #only }
        }
        _ => quote! {
            ::moonproof::__codegen::runtime::runtime_ir::RuntimeValue::Array(::std::vec![ #( #arg_encodes ),* ])
        },
    };

    let doc = format!(
        "Run the `{}` circuit off-chain. Returns the transcripts + \
         next-state bundle the host's call-tx pipeline will consume \
         when it builds an UnprovenCallTx. Pure compute — no providers, \
         no network.",
        c.name,
    );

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
            let args_value = #args_expr;
            self.executable
                .execute_circuit(#circuit_id_lit, ctx, args_value)
                .await
        }
    })
}

/// Emit the upstream-shape sync ledger view: a `Ledger<'a>` struct
/// holding `(state, executable_for_schema)` + per-field sync getters,
/// and a `pub fn ledger(state, executable) -> Ledger` free function.
///
/// Mirrors compactc TS's `function ledger(state)` exactly — the
/// caller has already fetched the `ContractState` (via the indexer
/// or a local deploy), this just decodes typed views off it.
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
        "Typed read-only view over the `{}` contract's ledger fields. \
         Constructed via [`ledger`] from a `ContractState` already \
         fetched by the caller.",
        typed.contract_name,
    );
    let fn_doc = format!(
        "Decode the on-chain `ContractState` of the `{}` contract into a \
         typed read-only view. Pure compute — no providers, no network.",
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

struct LedgerFieldTokens {
    name: Ident,
    idx_lit: Literal,
    field_lit: Literal,
    doc: String,
    wrap_decode_err: TokenStream,
    wrap_proj_err: TokenStream,
    wrap_field_err: TokenStream,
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
    let storage_lit = Literal::string(storage_kind);
    let doc = format!(
        "Read the `{}` ledger field. Storage shape: `{}`.",
        f.name, storage_kind,
    );

    let wrap_decode_err = quote! {
        |e| ContractRuntimeError::Provider {
            provider: "codegen-rust",
            message: format!("decoding ledger field `{}`: {e}", #field_lit),
        }
    };
    let wrap_proj_err = quote! {
        |e: ::moonproof::__codegen::runtime::runtime_ir::value::ValueProjectionError| ContractRuntimeError::Provider {
            provider: "codegen-rust",
            message: format!("projecting ledger field `{}`: {e}", #field_lit),
        }
    };
    let wrap_field_err = quote! {
        |e| ContractRuntimeError::Provider {
            provider: "codegen-rust",
            message: format!("fetching ledger field `{}` (storage `{}`): {e}", #field_lit, #storage_lit),
        }
    };
    let t = LedgerFieldTokens {
        name,
        idx_lit,
        field_lit,
        doc,
        wrap_decode_err,
        wrap_proj_err,
        wrap_field_err,
    };

    let LedgerFieldTokens {
        name,
        idx_lit,
        doc,
        wrap_decode_err,
        wrap_proj_err,
        wrap_field_err,
        ..
    } = &t;
    match &f.storage {
        Storage::Counter => Ok(quote! {
            #[doc = #doc]
            pub fn #name(&self) -> ::std::result::Result<u64, ContractRuntimeError> {
                let cell = ledger::field_at(self.state, #idx_lit).map_err(#wrap_field_err)?;
                let buf = ledger::counter_atoms(&cell).map_err(#wrap_field_err)?;
                let v = walker::walk_counter(&buf).map_err(#wrap_decode_err)?;
                <u64 as ::std::convert::TryFrom<RuntimeValue>>::try_from(v).map_err(#wrap_proj_err)
            }
        }),
        Storage::Cell { of: descriptor } => emit_cell_ledger_field(&t, descriptor, typed),
        Storage::Map {
            key: key_desc,
            value: val_desc,
        } => emit_map_ledger_field(&t, key_desc, val_desc, typed),
        Storage::Set { of: descriptor } => emit_set_ledger_field(&t, descriptor, typed),
        Storage::List { of: descriptor } => emit_list_ledger_field(&t, descriptor, typed),
        Storage::MerkleTree { .. } => Ok(quote! {
            #[doc = #doc]
            pub fn #name(
                &self,
            ) -> ::std::result::Result<
                ledger::MerkleTreeSnapshot,
                ContractRuntimeError,
            > {
                let cell = ledger::field_at(self.state, #idx_lit).map_err(#wrap_field_err)?;
                ledger::merkle_tree_snapshot(&cell).map_err(#wrap_field_err)
            }
        }),
        Storage::HistoricMerkleTree { .. } => Ok(quote! {
            #[doc = #doc]
            pub fn #name(
                &self,
            ) -> ::std::result::Result<
                ledger::HistoricMerkleTreeSnapshot,
                ContractRuntimeError,
            > {
                let cell = ledger::field_at(self.state, #idx_lit).map_err(#wrap_field_err)?;
                ledger::historic_merkle_tree_snapshot(&cell).map_err(#wrap_field_err)
            }
        }),
    }
}

fn emit_cell_ledger_field(
    t: &LedgerFieldTokens,
    descriptor: &TypeDescriptor,
    typed: &TypedContractIR,
) -> Result<TokenStream> {
    let LedgerFieldTokens {
        name,
        idx_lit,
        field_lit,
        doc,
        wrap_decode_err,
        wrap_proj_err,
        wrap_field_err,
    } = t;
    let ty = render_rust_type_with(descriptor, Some(typed))?;
    let proj = project_call_with(descriptor, Some(typed))?;
    Ok(quote! {
        #[doc = #doc]
        pub fn #name(&self) -> ::std::result::Result<#ty, ContractRuntimeError> {
            let cell = ledger::field_at(self.state, #idx_lit).map_err(#wrap_field_err)?;
            let buf = ledger::cell_atoms(&cell).map_err(#wrap_field_err)?;
            let __desc: &::moonproof::__codegen::runtime::runtime_ir::ir::TypeDescriptor =
                match self.executable.ledger_schema(#idx_lit) {
                    Some(::moonproof::__codegen::runtime::ir_executable::LedgerFieldSchema::Cell { of }) => of,
                    other => return Err(ContractRuntimeError::Provider {
                        provider: "codegen-rust",
                        message: format!("ledger field `{}` schema mismatch (expected Cell, got {other:?})", #field_lit),
                    }),
                };
            let v: RuntimeValue = walker::walk_cell(__desc, &buf).map_err(#wrap_decode_err)?;
            let __out: #ty = (|v: RuntimeValue| -> ::std::result::Result<#ty, ::moonproof::__codegen::runtime::runtime_ir::value::ValueProjectionError> {
                ::std::result::Result::Ok(#proj)
            })(v).map_err(#wrap_proj_err)?;
            Ok(__out)
        }
    })
}

fn emit_map_ledger_field(
    t: &LedgerFieldTokens,
    key_desc: &TypeDescriptor,
    val_desc: &TypeDescriptor,
    typed: &TypedContractIR,
) -> Result<TokenStream> {
    let LedgerFieldTokens {
        name,
        idx_lit,
        field_lit,
        doc,
        wrap_decode_err,
        wrap_proj_err,
        wrap_field_err,
    } = t;
    let key_ty = render_rust_type_with(key_desc, Some(typed))?;
    let key_proj = project_call_with(key_desc, Some(typed))?;
    let val_ty = render_rust_type_with(val_desc, Some(typed))?;
    let val_proj = project_call_with(val_desc, Some(typed))?;
    Ok(quote! {
        #[doc = #doc]
        pub fn #name(
            &self,
        ) -> ::std::result::Result<
            compact_rt::CompactMap<#key_ty, #val_ty>,
            ContractRuntimeError,
        > {
            let cell = ledger::field_at(self.state, #idx_lit).map_err(#wrap_field_err)?;
            let entries = ledger::map_entries(&cell).map_err(#wrap_field_err)?;
            let (__key_desc, __val_desc): (&::moonproof::__codegen::runtime::runtime_ir::ir::TypeDescriptor, &::moonproof::__codegen::runtime::runtime_ir::ir::TypeDescriptor) =
                match self.executable.ledger_schema(#idx_lit) {
                    Some(::moonproof::__codegen::runtime::ir_executable::LedgerFieldSchema::Map { key, value }) => (key, value),
                    other => return Err(ContractRuntimeError::Provider {
                        provider: "codegen-rust",
                        message: format!("ledger field `{}` schema mismatch (expected Map, got {other:?})", #field_lit),
                    }),
                };
            let mut __map = ::std::collections::BTreeMap::new();
            for (k_buf, v_buf) in &entries {
                let v: RuntimeValue = walker::walk_cell(__key_desc, k_buf).map_err(#wrap_decode_err)?;
                let __key: #key_ty = (|v: RuntimeValue| -> ::std::result::Result<#key_ty, ::moonproof::__codegen::runtime::runtime_ir::value::ValueProjectionError> {
                    ::std::result::Result::Ok(#key_proj)
                })(v).map_err(#wrap_proj_err)?;
                let v: RuntimeValue = if v_buf.atoms.is_empty() {
                    RuntimeValue::Null
                } else {
                    walker::walk_cell(__val_desc, v_buf).map_err(#wrap_decode_err)?
                };
                let __value: #val_ty = (|v: RuntimeValue| -> ::std::result::Result<#val_ty, ::moonproof::__codegen::runtime::runtime_ir::value::ValueProjectionError> {
                    ::std::result::Result::Ok(#val_proj)
                })(v).map_err(#wrap_proj_err)?;
                __map.insert(__key, __value);
            }
            Ok(compact_rt::CompactMap::new(__map))
        }
    })
}

fn emit_set_ledger_field(
    t: &LedgerFieldTokens,
    descriptor: &TypeDescriptor,
    typed: &TypedContractIR,
) -> Result<TokenStream> {
    let LedgerFieldTokens {
        name,
        idx_lit,
        field_lit,
        doc,
        wrap_decode_err,
        wrap_proj_err,
        wrap_field_err,
    } = t;
    let ty = render_rust_type_with(descriptor, Some(typed))?;
    let proj = project_call_with(descriptor, Some(typed))?;
    Ok(quote! {
        #[doc = #doc]
        pub fn #name(
            &self,
        ) -> ::std::result::Result<
            compact_rt::CompactSet<#ty>,
            ContractRuntimeError,
        > {
            let cell = ledger::field_at(self.state, #idx_lit).map_err(#wrap_field_err)?;
            let entries = ledger::set_entries(&cell).map_err(#wrap_field_err)?;
            let __desc: &::moonproof::__codegen::runtime::runtime_ir::ir::TypeDescriptor =
                match self.executable.ledger_schema(#idx_lit) {
                    Some(::moonproof::__codegen::runtime::ir_executable::LedgerFieldSchema::Set { of }) => of,
                    other => return Err(ContractRuntimeError::Provider {
                        provider: "codegen-rust",
                        message: format!("ledger field `{}` schema mismatch (expected Set, got {other:?})", #field_lit),
                    }),
                };
            let mut __vec: ::std::vec::Vec<#ty> = ::std::vec::Vec::with_capacity(entries.len());
            for buf in &entries {
                let v: RuntimeValue = walker::walk_cell(__desc, buf).map_err(#wrap_decode_err)?;
                let __item: #ty = (|v: RuntimeValue| -> ::std::result::Result<#ty, ::moonproof::__codegen::runtime::runtime_ir::value::ValueProjectionError> {
                    ::std::result::Result::Ok(#proj)
                })(v).map_err(#wrap_proj_err)?;
                __vec.push(__item);
            }
            Ok(compact_rt::CompactSet::new(__vec))
        }
    })
}

fn emit_list_ledger_field(
    t: &LedgerFieldTokens,
    descriptor: &TypeDescriptor,
    typed: &TypedContractIR,
) -> Result<TokenStream> {
    let LedgerFieldTokens {
        name,
        idx_lit,
        field_lit,
        doc,
        wrap_decode_err,
        wrap_proj_err,
        wrap_field_err,
    } = t;
    let ty = render_rust_type_with(descriptor, Some(typed))?;
    let proj = project_call_with(descriptor, Some(typed))?;
    Ok(quote! {
        #[doc = #doc]
        pub fn #name(
            &self,
        ) -> ::std::result::Result<
            compact_rt::CompactList<#ty>,
            ContractRuntimeError,
        > {
            let cell = ledger::field_at(self.state, #idx_lit).map_err(#wrap_field_err)?;
            let entries = ledger::list_entries(&cell).map_err(#wrap_field_err)?;
            let __desc: &::moonproof::__codegen::runtime::runtime_ir::ir::TypeDescriptor =
                match self.executable.ledger_schema(#idx_lit) {
                    Some(::moonproof::__codegen::runtime::ir_executable::LedgerFieldSchema::List { of }) => of,
                    other => return Err(ContractRuntimeError::Provider {
                        provider: "codegen-rust",
                        message: format!("ledger field `{}` schema mismatch (expected List, got {other:?})", #field_lit),
                    }),
                };
            let mut __vec: ::std::vec::Vec<#ty> = ::std::vec::Vec::with_capacity(entries.len());
            for buf in &entries {
                let v: RuntimeValue = walker::walk_cell(__desc, buf).map_err(#wrap_decode_err)?;
                let __item: #ty = (|v: RuntimeValue| -> ::std::result::Result<#ty, ::moonproof::__codegen::runtime::runtime_ir::value::ValueProjectionError> {
                    ::std::result::Result::Ok(#proj)
                })(v).map_err(#wrap_proj_err)?;
                __vec.push(__item);
            }
            Ok(compact_rt::CompactList::new(__vec))
        }
    })
}

// All type-name rendering goes through `render_rust_type_with` above.
