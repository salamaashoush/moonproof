//! Procedural macros for `moonproof-test`.
//!
//! `#[moonproof_test::test]` (re-exported by `moonproof-test` as
//! `#[moonproof::test]`) turns
//!
//! ```ignore
//! #[moonproof_test::test]
//! async fn increment_advances_round(mut ctx: TestContext) {
//!     /* body */
//! }
//! ```
//!
//! into a `#[tokio::test]` that acquires the right backend for the
//! requested layer:
//!
//! ```ignore
//! #[::tokio::test]
//! #[ignore = "sandbox tests require docker; run with --ignored"]
//! async fn increment_advances_round() {
//!     let mut ctx: ::moonproof_test::TestContext =
//!         ::moonproof_test::TestContext::for_layer(::moonproof_test::Layer::Sandbox)
//!             .await
//!             .expect("acquire test context");
//!     /* original body */
//! }
//! ```
//!
//! Attribute args:
//! - `layer = "sandbox"` — default. Full proving + docker harness.
//! - `ignore = false` — opt out of the auto-`#[ignore]`. Useful for
//!   CI that always runs the sandbox suite.

use proc_macro::TokenStream;
use proc_macro2::{Span, TokenStream as TokenStream2};
use quote::quote;
use syn::parse::{Parse, ParseStream};
use syn::{
    parse_macro_input, FnArg, ItemFn, Lit, LitBool, LitStr, Pat, PatType, Token,
};

#[proc_macro_attribute]
pub fn test(attr: TokenStream, item: TokenStream) -> TokenStream {
    let args = parse_macro_input!(attr as TestArgs);
    let item = parse_macro_input!(item as ItemFn);
    expand(&args, &item)
        .unwrap_or_else(|e| e.to_compile_error())
        .into()
}

fn expand(args: &TestArgs, item: &ItemFn) -> syn::Result<TokenStream2> {
    if item.sig.asyncness.is_none() {
        return Err(syn::Error::new_spanned(
            item.sig.fn_token,
            "#[moonproof_test::test] requires an `async fn`",
        ));
    }

    let inputs = &item.sig.inputs;
    if inputs.len() != 1 {
        return Err(syn::Error::new_spanned(
            inputs,
            "#[moonproof_test::test] expects exactly one parameter of type \
             `moonproof_test::TestContext`",
        ));
    }
    let ctx_pat = match inputs.first().unwrap() {
        FnArg::Typed(PatType { pat, .. }) => (**pat).clone(),
        FnArg::Receiver(r) => {
            return Err(syn::Error::new_spanned(
                r,
                "#[moonproof_test::test] does not accept `self` parameters",
            ));
        }
    };
    // Wildcard pattern `_` would shadow the binding; default to a
    // named binding the user can still reach as `ctx`.
    let ctx_pat = if matches!(&ctx_pat, Pat::Wild(_)) {
        syn::parse_quote! { mut ctx }
    } else {
        ctx_pat
    };

    let layer_expr = match args.layer {
        Layer::Simulator => quote! { ::moonproof_test::Layer::Simulator },
        Layer::Sandbox => quote! { ::moonproof_test::Layer::Sandbox },
    };
    let ignore_attr = if args.ignore_explicit {
        if args.ignore {
            quote! { #[ignore] }
        } else {
            quote! {}
        }
    } else {
        // Default: ignore sandbox tests (docker-dependent), run
        // simulator tests by default.
        match args.layer {
            Layer::Simulator => quote! {},
            Layer::Sandbox => {
                let msg = "moonproof_test sandbox tests require docker; run with `cargo test -- --ignored`";
                quote! { #[ignore = #msg] }
            }
        }
    };

    let attrs = &item.attrs;
    let vis = &item.vis;
    let sig = &item.sig;
    let block = &item.block;
    let fn_name = &sig.ident;

    // New signature drops the parameter; ctx is bound inside the
    // body via TestContext::for_layer.
    let mut new_sig = sig.clone();
    new_sig.inputs = syn::punctuated::Punctuated::new();

    Ok(quote! {
        #[::tokio::test]
        #ignore_attr
        #(#attrs)*
        #vis #new_sig {
            let #ctx_pat: ::moonproof_test::TestContext =
                ::moonproof_test::TestContext::for_layer(#layer_expr)
                    .await
                    .unwrap_or_else(|e| panic!(
                        "acquire moonproof_test context for `{}`: {e:#}",
                        stringify!(#fn_name)
                    ));
            #block
        }
    })
}

#[derive(Default)]
struct TestArgs {
    layer: Layer,
    /// Explicit `ignore = ...` from the attribute; when unset, the
    /// default depends on the layer (sandbox → ignored, simulator →
    /// run).
    ignore_explicit: bool,
    ignore: bool,
}

#[derive(Default, Clone, Copy)]
enum Layer {
    #[default]
    Simulator,
    Sandbox,
}

impl Parse for TestArgs {
    fn parse(input: ParseStream) -> syn::Result<Self> {
        let mut args = TestArgs::default();
        if input.is_empty() {
            return Ok(args);
        }
        let pairs =
            syn::punctuated::Punctuated::<MetaPair, Token![,]>::parse_terminated(input)?;
        for pair in pairs {
            match pair.key.to_string().as_str() {
                "layer" => {
                    let s = pair.expect_string()?;
                    args.layer = match s.value().as_str() {
                        "simulator" => Layer::Simulator,
                        "sandbox" => Layer::Sandbox,
                        other => {
                            return Err(syn::Error::new(
                                s.span(),
                                format!(
                                    "unknown layer `{other}`; supported: \"simulator\", \"sandbox\""
                                ),
                            ));
                        }
                    };
                }
                "ignore" => {
                    let b = pair.expect_bool()?;
                    args.ignore = b.value;
                    args.ignore_explicit = true;
                }
                other => {
                    return Err(syn::Error::new(
                        pair.key.span(),
                        format!("unknown attribute `{other}`; expected `layer` or `ignore`"),
                    ));
                }
            }
        }
        Ok(args)
    }
}

struct MetaPair {
    key: syn::Ident,
    value: Lit,
}

impl Parse for MetaPair {
    fn parse(input: ParseStream) -> syn::Result<Self> {
        let key: syn::Ident = input.parse()?;
        let _eq: Token![=] = input.parse()?;
        let value: Lit = input.parse()?;
        Ok(Self { key, value })
    }
}

impl MetaPair {
    fn expect_string(&self) -> syn::Result<LitStr> {
        match &self.value {
            Lit::Str(s) => Ok(s.clone()),
            other => Err(syn::Error::new(
                lit_span(other),
                "expected a string literal",
            )),
        }
    }

    fn expect_bool(&self) -> syn::Result<LitBool> {
        match &self.value {
            Lit::Bool(b) => Ok(b.clone()),
            other => Err(syn::Error::new(
                lit_span(other),
                "expected a boolean literal",
            )),
        }
    }
}

fn lit_span(l: &Lit) -> Span {
    match l {
        Lit::Str(s) => s.span(),
        Lit::ByteStr(s) => s.span(),
        Lit::CStr(s) => s.span(),
        Lit::Byte(s) => s.span(),
        Lit::Char(s) => s.span(),
        Lit::Int(s) => s.span(),
        Lit::Float(s) => s.span(),
        Lit::Bool(s) => s.span(),
        Lit::Verbatim(s) => s.span(),
        _ => Span::call_site(),
    }
}
