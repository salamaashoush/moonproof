//! Identifier helpers — snake-case + ident builders.

use heck::ToSnakeCase;
use proc_macro2::Ident;
use quote::format_ident;

use crate::rust::error::{Result, RustEmitError};

/// Convert a camelCase IR identifier (e.g. `incrementBy`,
/// `mintShieldedToken`) into the snake-cased form used for Rust
/// methods (e.g. `increment_by`, `mint_shielded_token`).
#[must_use]
pub fn to_snake_case(s: &str) -> String {
    s.to_snake_case()
}

/// Build a `proc_macro2::Ident` for the given identifier string.
/// Falls back to a raw-prefixed `r#name` for Rust keywords.
#[must_use]
pub fn ident(s: &str) -> Ident {
    if is_rust_keyword(s) {
        format_ident!("r#{}", s)
    } else {
        format_ident!("{}", s)
    }
}

/// Parse an arbitrary Rust expression-string into a `syn::Type`
/// (e.g. `[u8; 32]`, `Either`, `(bool, bool)`).
pub fn ty_from_str(s: &str) -> Result<syn::Type> {
    syn::parse_str::<syn::Type>(s).map_err(|source| RustEmitError::Syn {
        what: "type",
        value: s.to_owned(),
        source,
    })
}

fn is_rust_keyword(s: &str) -> bool {
    matches!(
        s,
        "as" | "break"
            | "const"
            | "continue"
            | "crate"
            | "else"
            | "enum"
            | "extern"
            | "false"
            | "fn"
            | "for"
            | "if"
            | "impl"
            | "in"
            | "let"
            | "loop"
            | "match"
            | "mod"
            | "move"
            | "mut"
            | "pub"
            | "ref"
            | "return"
            | "self"
            | "Self"
            | "static"
            | "struct"
            | "super"
            | "trait"
            | "true"
            | "type"
            | "unsafe"
            | "use"
            | "where"
            | "while"
            | "async"
            | "await"
            | "dyn"
            | "abstract"
            | "become"
            | "box"
            | "do"
            | "final"
            | "macro"
            | "override"
            | "priv"
            | "typeof"
            | "unsized"
            | "virtual"
            | "yield"
            | "try"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snake_case_handles_camel() {
        assert_eq!(to_snake_case("incrementBy"), "increment_by");
        assert_eq!(to_snake_case("mintShieldedToken"), "mint_shielded_token");
        assert_eq!(to_snake_case("Counter"), "counter");
    }

    #[test]
    fn ident_escapes_keywords() {
        assert_eq!(ident("type").to_string(), "r#type");
        assert_eq!(ident("Either").to_string(), "Either");
    }

    #[test]
    fn ty_from_str_parses_arrays() {
        let t = ty_from_str("[u8; 32]").unwrap();
        assert!(matches!(t, syn::Type::Array(_)));
    }
}
