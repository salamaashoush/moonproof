//! Unified `#[js_export]` proc-macro emitting both `#[napi]` (Node/Bun)
//! and `#[wasm_bindgen]` (browser) bindings from a single Rust definition.

use heck::{ToLowerCamelCase, ToUpperCamelCase};
use proc_macro2::{Span, TokenStream};
use quote::quote;
use syn::parse::{Parse, ParseStream};
use syn::punctuated::Punctuated;
use syn::{
    Attribute, Fields, FnArg, GenericArgument, ImplItem, ImplItemFn, Item, ItemEnum, ItemFn,
    ItemImpl, ItemStruct, LitStr, Pat, PathArguments, ReturnType, Signature, Token, Type,
};

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum ExportKind {
    #[default]
    Default,
    Object,
    Constructor,
    Factory,
    Getter,
}

#[derive(Default)]
struct ExportArgs {
    kind: ExportKind,
    js_name: Option<LitStr>,
    ts_return_type: Option<LitStr>,
    ts_args_type: Option<LitStr>,
}

impl Parse for ExportArgs {
    fn parse(input: ParseStream<'_>) -> syn::Result<Self> {
        let mut args = Self::default();
        if input.is_empty() {
            return Ok(args);
        }
        let items = Punctuated::<ExportArg, Token![,]>::parse_terminated(input)?;
        for item in items {
            match item {
                ExportArg::Flag(ident) => {
                    args.kind = match ident.to_string().as_str() {
                        "object" => ExportKind::Object,
                        "constructor" => ExportKind::Constructor,
                        "factory" => ExportKind::Factory,
                        "getter" => ExportKind::Getter,
                        other => {
                            return Err(syn::Error::new(
                                ident.span(),
                                format!(
                                    "unknown #[js_export] flag `{other}`; expected object, constructor, factory, or getter"
                                ),
                            ));
                        }
                    };
                }
                ExportArg::KeyValue(ident, val) => match ident.to_string().as_str() {
                    "js_name" => args.js_name = Some(val),
                    "ts_return_type" => args.ts_return_type = Some(val),
                    "ts_args_type" => args.ts_args_type = Some(val),
                    other => {
                        return Err(syn::Error::new(
                            ident.span(),
                            format!(
                                "unknown #[js_export] option `{other}`; expected js_name, ts_return_type, or ts_args_type"
                            ),
                        ));
                    }
                },
            }
        }
        Ok(args)
    }
}

enum ExportArg {
    Flag(syn::Ident),
    KeyValue(syn::Ident, LitStr),
}

impl Parse for ExportArg {
    fn parse(input: ParseStream<'_>) -> syn::Result<Self> {
        let ident: syn::Ident = input.parse()?;
        if input.peek(Token![=]) {
            let _eq: Token![=] = input.parse()?;
            let val: LitStr = input.parse()?;
            Ok(Self::KeyValue(ident, val))
        } else {
            Ok(Self::Flag(ident))
        }
    }
}

impl ExportArgs {
    fn to_napi_attr(&self) -> TokenStream {
        let mut parts: Vec<TokenStream> = Vec::new();
        match self.kind {
            ExportKind::Default => {}
            ExportKind::Object => parts.push(quote!(object)),
            ExportKind::Constructor => parts.push(quote!(constructor)),
            ExportKind::Factory => parts.push(quote!(factory)),
            ExportKind::Getter => parts.push(quote!(getter)),
        }
        if let Some(ref name) = self.js_name {
            parts.push(quote!(js_name = #name));
        }
        if let Some(ref ts_ret) = self.ts_return_type {
            parts.push(quote!(ts_return_type = #ts_ret));
        }
        if let Some(ref ts_args) = self.ts_args_type {
            parts.push(quote!(ts_args_type = #ts_args));
        }
        if parts.is_empty() {
            quote!(#[::napi_derive::napi])
        } else {
            quote!(#[::napi_derive::napi(#(#parts),*)])
        }
    }
}

pub fn expand(attr: TokenStream, item: TokenStream) -> syn::Result<TokenStream> {
    let args: ExportArgs = syn::parse2(attr)?;
    let parsed: Item = syn::parse2(item)?;
    match parsed {
        Item::Struct(s) => expand_struct(&args, s),
        Item::Enum(e) => expand_enum(&args, &e),
        Item::Fn(f) => Ok(expand_fn(&args, &f)),
        Item::Impl(imp) => expand_impl(&args, imp),
        other => Err(syn::Error::new_spanned(
            other,
            "#[js_export] supports struct, enum, fn, and impl items",
        )),
    }
}

fn take_js_export_attr(attrs: &mut Vec<Attribute>) -> syn::Result<Option<ExportArgs>> {
    let mut found = None;
    let mut kept = Vec::with_capacity(attrs.len());
    for attr in attrs.drain(..) {
        if attr.path().is_ident("js_export") {
            let parsed = match &attr.meta {
                syn::Meta::Path(_) => ExportArgs::default(),
                syn::Meta::List(list) => syn::parse2::<ExportArgs>(list.tokens.clone())?,
                syn::Meta::NameValue(_) => {
                    return Err(syn::Error::new_spanned(
                        attr,
                        "expected #[js_export] or #[js_export(...)]",
                    ));
                }
            };
            found = Some(parsed);
        } else {
            kept.push(attr);
        }
    }
    *attrs = kept;
    Ok(found)
}

fn is_option_type(ty: &Type) -> bool {
    if let Type::Path(tp) = ty {
        if let Some(seg) = tp.path.segments.last() {
            return seg.ident == "Option";
        }
    }
    false
}

fn is_result_type(ret: &ReturnType) -> bool {
    let ReturnType::Type(_, ty) = ret else {
        return false;
    };
    if let Type::Path(tp) = ty.as_ref() {
        if let Some(seg) = tp.path.segments.last() {
            return seg.ident == "Result" || seg.ident == "JsResult";
        }
    }
    false
}

fn is_ref_type(ty: &Type) -> bool {
    matches!(ty, Type::Reference(_))
}

fn strip_expect_attrs(attrs: &[Attribute]) -> Vec<Attribute> {
    attrs
        .iter()
        .filter(|a| !a.path().is_ident("expect"))
        .cloned()
        .collect()
}

/// Rewrite shared boundary aliases (`JsResult`, `JsBytes`, `JsEither`) to
/// the canonical napi-rs type names so `#[napi]` inspects their syntactic
/// forms identically for constructors, factories, and `.d.ts` generation.
fn rewrite_napi_type(ty: &mut Type) {
    match ty {
        Type::Path(tp) => {
            if let Some(last) = tp.path.segments.last_mut() {
                if let PathArguments::AngleBracketed(ref mut args) = last.arguments {
                    for arg in &mut args.args {
                        if let GenericArgument::Type(inner) = arg {
                            rewrite_napi_type(inner);
                        }
                    }
                }
                let args = last.arguments.clone();
                match last.ident.to_string().as_str() {
                    "JsBytes" => {
                        *tp = syn::parse_quote!(::napi::bindgen_prelude::Buffer);
                    }
                    "JsEither" => {
                        *tp = syn::parse_quote!(::napi::bindgen_prelude::Either #args);
                    }
                    _ => {}
                }
            }
        }
        Type::Reference(tr) => rewrite_napi_type(&mut tr.elem),
        _ => {}
    }
}

fn rewrite_napi_sig(sig: &mut Signature) {
    for input in &mut sig.inputs {
        if let FnArg::Typed(pat_ty) = input {
            rewrite_napi_type(&mut pat_ty.ty);
        }
    }
    if let ReturnType::Type(_, ref mut ty) = sig.output {
        rewrite_napi_type(ty);
    }
}

fn expand_struct(args: &ExportArgs, item: ItemStruct) -> syn::Result<TokenStream> {
    if args.kind == ExportKind::Object {
        expand_object_struct(args, item)
    } else {
        Ok(expand_class_struct(args, &item))
    }
}

fn expand_object_struct(args: &ExportArgs, item: ItemStruct) -> syn::Result<TokenStream> {
    let ident = item.ident.clone();

    // NAPI copy: translate field #[js_export(js_name = "...")] -> #[napi(js_name = "...")]
    // and normalize shared type aliases so napi-derive generates exact `.d.ts` shapes.
    let mut napi_item = item.clone();
    if let Fields::Named(ref mut fields) = napi_item.fields {
        for field in &mut fields.named {
            rewrite_napi_type(&mut field.ty);
            if let Some(fargs) = take_js_export_attr(&mut field.attrs)? {
                if let Some(ref name) = fargs.js_name {
                    field
                        .attrs
                        .push(syn::parse_quote!(#[napi(js_name = #name)]));
                }
            }
        }
    }
    let napi_attr = args.to_napi_attr();

    // WASM copy: plain serde camelCase struct + FromJs / ToJs impls.
    let mut wasm_item = item;
    if let Fields::Named(ref mut fields) = wasm_item.fields {
        for field in &mut fields.named {
            if let Some(fargs) = take_js_export_attr(&mut field.attrs)? {
                if let Some(ref name) = fargs.js_name {
                    field
                        .attrs
                        .push(syn::parse_quote!(#[serde(rename = #name)]));
                }
            }
            if is_option_type(&field.ty) {
                field.attrs.push(syn::parse_quote!(#[serde(default)]));
            }
        }
    }

    Ok(quote! {
        #[cfg(feature = "backend-napi")]
        #napi_attr
        #napi_item

        #[cfg(all(feature = "backend-wasm", not(feature = "backend-napi")))]
        #[derive(::serde::Serialize, ::serde::Deserialize)]
        #[serde(rename_all = "camelCase")]
        #wasm_item

        #[cfg(all(feature = "backend-wasm", not(feature = "backend-napi")))]
        impl crate::js::FromJs for #ident {
            fn from_js(value: ::wasm_bindgen::JsValue) -> ::core::result::Result<Self, ::wasm_bindgen::JsValue> {
                crate::js::from_js_serde(value)
            }
        }

        #[cfg(all(feature = "backend-wasm", not(feature = "backend-napi")))]
        impl crate::js::ToJs for #ident {
            fn to_js(self) -> ::core::result::Result<::wasm_bindgen::JsValue, ::wasm_bindgen::JsValue> {
                crate::js::to_js_serde(&self)
            }
        }
    })
}

fn expand_class_struct(args: &ExportArgs, item: &ItemStruct) -> TokenStream {
    let ident = &item.ident;
    let napi_attr = args.to_napi_attr();
    let wasm_js_name = args
        .js_name
        .as_ref()
        .map_or_else(|| ident.to_string().to_upper_camel_case(), LitStr::value);
    let wasm_js_name_lit = LitStr::new(&wasm_js_name, ident.span());

    quote! {
        #[cfg(feature = "backend-napi")]
        #napi_attr
        #item

        #[cfg(all(feature = "backend-wasm", not(feature = "backend-napi")))]
        #[::wasm_bindgen::prelude::wasm_bindgen(js_name = #wasm_js_name_lit)]
        #item

        #[cfg(all(feature = "backend-wasm", not(feature = "backend-napi")))]
        impl crate::js::ToJs for #ident {
            fn to_js(self) -> ::core::result::Result<::wasm_bindgen::JsValue, ::wasm_bindgen::JsValue> {
                Ok(self.into())
            }
        }
    }
}

fn expand_enum(args: &ExportArgs, item: &ItemEnum) -> syn::Result<TokenStream> {
    let ident = &item.ident;
    let napi_attr = args.to_napi_attr();
    let wasm_js_name = args
        .js_name
        .as_ref()
        .map_or_else(|| ident.to_string().to_upper_camel_case(), LitStr::value);
    let wasm_js_name_lit = LitStr::new(&wasm_js_name, ident.span());

    let mut from_u32_arms = Vec::with_capacity(item.variants.len());
    let mut to_u32_arms = Vec::with_capacity(item.variants.len());
    for (idx, variant) in item.variants.iter().enumerate() {
        let v_ident = &variant.ident;
        let disc = u32::try_from(idx).map_err(|_| {
            syn::Error::new_spanned(variant, "too many enum variants for u32 discriminant")
        })?;
        from_u32_arms.push(quote!(#disc => Ok(Self::#v_ident)));
        to_u32_arms.push(quote!(Self::#v_ident => #disc));
    }
    let enum_name_str = ident.to_string();
    let mod_ident = syn::Ident::new(
        &format!("__js_export_enum_{}", ident.to_string().to_lowercase()),
        ident.span(),
    );

    Ok(quote! {
        #[cfg(feature = "backend-napi")]
        #napi_attr
        #item

        #[cfg(all(feature = "backend-wasm", not(feature = "backend-napi")))]
        #[allow(clippy::float_cmp)]
        mod #mod_ident {
            use super::*;
            #[::wasm_bindgen::prelude::wasm_bindgen(js_name = #wasm_js_name_lit)]
            #item
        }

        #[cfg(all(feature = "backend-wasm", not(feature = "backend-napi")))]
        pub use #mod_ident::#ident;

        #[cfg(all(feature = "backend-wasm", not(feature = "backend-napi")))]
        impl #ident {
            fn __from_js_discriminant(n: u32) -> ::core::result::Result<Self, String> {
                match n {
                    #(#from_u32_arms,)*
                    other => Err(format!("invalid {} variant: {other}", #enum_name_str)),
                }
            }

            fn __to_js_discriminant(self) -> u32 {
                match self {
                    #(#to_u32_arms,)*
                }
            }
        }

        #[cfg(all(feature = "backend-wasm", not(feature = "backend-napi")))]
        impl crate::js::FromJs for #ident {
            fn from_js(value: ::wasm_bindgen::JsValue) -> ::core::result::Result<Self, ::wasm_bindgen::JsValue> {
                let n = <u32 as crate::js::FromJs>::from_js(value)?;
                Self::__from_js_discriminant(n).map_err(crate::js::err)
            }
        }

        #[cfg(all(feature = "backend-wasm", not(feature = "backend-napi")))]
        impl crate::js::ToJs for #ident {
            fn to_js(self) -> ::core::result::Result<::wasm_bindgen::JsValue, ::wasm_bindgen::JsValue> {
                Ok(::wasm_bindgen::JsValue::from_f64(f64::from(self.__to_js_discriminant())))
            }
        }

        #[cfg(all(feature = "backend-wasm", not(feature = "backend-napi")))]
        impl ::serde::Serialize for #ident {
            fn serialize<S: ::serde::Serializer>(&self, serializer: S) -> ::core::result::Result<S::Ok, S::Error> {
                serializer.serialize_u32((*self).__to_js_discriminant())
            }
        }

        #[cfg(all(feature = "backend-wasm", not(feature = "backend-napi")))]
        impl<'de> ::serde::Deserialize<'de> for #ident {
            fn deserialize<D: ::serde::Deserializer<'de>>(deserializer: D) -> ::core::result::Result<Self, D::Error> {
                let n = <u32 as ::serde::Deserialize>::deserialize(deserializer)?;
                Self::__from_js_discriminant(n).map_err(::serde::de::Error::custom)
            }
        }
    })
}

fn expand_fn(args: &ExportArgs, item: &ItemFn) -> TokenStream {
    let napi_attr = args.to_napi_attr();
    let mut napi_item = item.clone();
    rewrite_napi_sig(&mut napi_item.sig);
    let wasm_fn = build_wasm_fn(args, &item.attrs, &item.vis, &item.sig, &item.block);
    quote! {
        #[cfg(feature = "backend-napi")]
        #napi_attr
        #napi_item

        #[cfg(all(feature = "backend-wasm", not(feature = "backend-napi")))]
        #wasm_fn
    }
}

fn expand_impl(args: &ExportArgs, item: ItemImpl) -> syn::Result<TokenStream> {
    let self_ty_name = impl_type_ident(&item.self_ty)?.clone();
    let wasm_js_class = args.js_name.as_ref().map_or_else(
        || self_ty_name.to_string().to_upper_camel_case(),
        LitStr::value,
    );
    let wasm_js_class_lit = LitStr::new(&wasm_js_class, self_ty_name.span());

    // NAPI impl: translate every inner #[js_export(...)] to #[napi(...)]
    let mut napi_impl = item.clone();
    for impl_item in &mut napi_impl.items {
        if let ImplItem::Fn(method) = impl_item {
            if let Some(margs) = take_js_export_attr(&mut method.attrs)? {
                rewrite_napi_sig(&mut method.sig);
                let napi_m_attr = margs.to_napi_attr();
                method.attrs.insert(0, syn::parse_quote!(#napi_m_attr));
            }
        }
    }
    let napi_attr = args.to_napi_attr();

    // WASM impl: transform every inner #[js_export(...)] method
    let attrs = &item.attrs;
    let self_ty = &item.self_ty;
    let mut wasm_methods = Vec::with_capacity(item.items.len());
    for impl_item in item.items {
        match impl_item {
            ImplItem::Fn(mut method) => {
                if let Some(margs) = take_js_export_attr(&mut method.attrs)? {
                    wasm_methods.push(build_wasm_method(&margs, &method));
                } else {
                    wasm_methods.push(quote!(#method));
                }
            }
            other => wasm_methods.push(quote!(#other)),
        }
    }

    Ok(quote! {
        #[cfg(feature = "backend-napi")]
        #napi_attr
        #napi_impl

        #[cfg(all(feature = "backend-wasm", not(feature = "backend-napi")))]
        #(#attrs)*
        #[::wasm_bindgen::prelude::wasm_bindgen(js_class = #wasm_js_class_lit)]
        impl #self_ty {
            #(#wasm_methods)*
        }
    })
}

fn impl_type_ident(ty: &Type) -> syn::Result<&syn::Ident> {
    if let Type::Path(tp) = ty {
        if let Some(seg) = tp.path.segments.last() {
            return Ok(&seg.ident);
        }
    }
    Err(syn::Error::new_spanned(
        ty,
        "#[js_export] impl requires a named struct type",
    ))
}

fn build_wasm_fn(
    args: &ExportArgs,
    attrs: &[Attribute],
    vis: &syn::Visibility,
    sig: &Signature,
    block: &syn::Block,
) -> TokenStream {
    let fn_ident = &sig.ident;
    let js_name = args
        .js_name
        .as_ref()
        .map_or_else(|| fn_ident.to_string().to_lower_camel_case(), LitStr::value);
    let js_name_lit = LitStr::new(&js_name, fn_ident.span());

    let wb_attr = quote!(#[::wasm_bindgen::prelude::wasm_bindgen(js_name = #js_name_lit)]);
    build_wasm_callable(args, &wb_attr, attrs, vis, sig, block)
}

fn build_wasm_method(args: &ExportArgs, method: &ImplItemFn) -> TokenStream {
    let fn_ident = &method.sig.ident;
    let js_name = args
        .js_name
        .as_ref()
        .map_or_else(|| fn_ident.to_string().to_lower_camel_case(), LitStr::value);
    let js_name_lit = LitStr::new(&js_name, fn_ident.span());

    let wb_attr = match args.kind {
        ExportKind::Constructor => quote!(#[::wasm_bindgen::prelude::wasm_bindgen(constructor)]),
        ExportKind::Getter => {
            quote!(#[::wasm_bindgen::prelude::wasm_bindgen(getter, js_name = #js_name_lit)])
        }
        _ => quote!(#[::wasm_bindgen::prelude::wasm_bindgen(js_name = #js_name_lit)]),
    };

    build_wasm_callable(
        args,
        &wb_attr,
        &method.attrs,
        &method.vis,
        &method.sig,
        &method.block,
    )
}

fn build_wasm_callable(
    args: &ExportArgs,
    wb_attr: &TokenStream,
    attrs: &[Attribute],
    vis: &syn::Visibility,
    sig: &Signature,
    block: &syn::Block,
) -> TokenStream {
    let clean_attrs = strip_expect_attrs(attrs);
    let asyncness = &sig.asyncness;
    let fn_ident = &sig.ident;

    let mut wasm_params: Vec<TokenStream> = Vec::new();
    let mut conversions: Vec<TokenStream> = Vec::new();

    for input in &sig.inputs {
        match input {
            FnArg::Receiver(r) => {
                wasm_params.push(quote!(#r));
            }
            FnArg::Typed(pat_ty) => {
                let pat = &pat_ty.pat;
                let ty = &pat_ty.ty;
                if is_ref_type(ty) {
                    wasm_params.push(quote!(#pat: #ty));
                } else {
                    let arg_ident = match pat.as_ref() {
                        Pat::Ident(pi) => pi.ident.clone(),
                        _ => syn::Ident::new("__arg", Span::call_site()),
                    };
                    wasm_params.push(quote!(#arg_ident: ::wasm_bindgen::JsValue));
                    conversions.push(quote! {
                        let #pat: #ty = <#ty as crate::js::FromJs>::from_js(#arg_ident)?;
                    });
                }
            }
        }
    }

    let returns_result = is_result_type(&sig.output);
    let inner_ret_ty: TokenStream = match &sig.output {
        ReturnType::Default => quote!(()),
        ReturnType::Type(_, ty) => quote!(#ty),
    };

    let call_body = if asyncness.is_some() {
        quote! {
            let __res: #inner_ret_ty = (async || -> #inner_ret_ty #block)().await;
        }
    } else {
        quote! {
            let __res: #inner_ret_ty = (|| -> #inner_ret_ty #block)();
        }
    };

    let (wasm_ret_ty, ret_expr) = if args.kind == ExportKind::Constructor {
        let expr = if returns_result {
            quote!(__res)
        } else {
            quote!(Ok(__res))
        };
        (
            quote!(::core::result::Result<Self, ::wasm_bindgen::JsValue>),
            expr,
        )
    } else {
        let expr = if returns_result {
            quote!(crate::js::ToJs::to_js(__res?))
        } else {
            quote!(crate::js::ToJs::to_js(__res))
        };
        (
            quote!(::core::result::Result<::wasm_bindgen::JsValue, ::wasm_bindgen::JsValue>),
            expr,
        )
    };

    quote! {
        #(#clean_attrs)*
        #[allow(
            clippy::needless_pass_by_value,
            clippy::redundant_closure_call,
            clippy::unused_async,
            clippy::missing_const_for_fn,
            clippy::unnecessary_wraps,
            clippy::future_not_send,
        )]
        #wb_attr
        #vis #asyncness fn #fn_ident(#(#wasm_params),*) -> #wasm_ret_ty {
            #(#conversions)*
            #call_body
            #ret_expr
        }
    }
}
