//! Attribute macros shared by moonproof's libraries.

mod js_export;

use proc_macro::TokenStream;
use quote::quote;

/// Export a struct, enum, function, or impl block to both Node/Bun
/// (`backend-napi`, via `#[napi]`) and browsers (`backend-wasm`, via
/// `#[wasm_bindgen]`) from one Rust definition.
#[proc_macro_attribute]
pub fn js_export(attr: TokenStream, item: TokenStream) -> TokenStream {
    js_export::expand(attr.into(), item.into())
        .unwrap_or_else(|e| e.to_compile_error())
        .into()
}

/// `async_trait`, with `Send` futures on a host and unbound ones in a
/// browser: futures that touch JavaScript (fetch, WebSocket, timers)
/// cannot leave the thread that made them, so `wasm32` takes
/// `async_trait(?Send)`.
///
/// Expands to both forms behind `cfg_attr`; the item must have
/// `async-trait` in scope as a dependency.
#[proc_macro_attribute]
pub fn async_trait(args: TokenStream, item: TokenStream) -> TokenStream {
    let args = proc_macro2::TokenStream::from(args);
    let item = proc_macro2::TokenStream::from(item);
    let host = if args.is_empty() {
        quote!(::async_trait::async_trait)
    } else {
        quote!(::async_trait::async_trait(#args))
    };
    quote! {
        #[cfg_attr(not(target_arch = "wasm32"), #host)]
        #[cfg_attr(target_arch = "wasm32", ::async_trait::async_trait(?Send))]
        #item
    }
    .into()
}
