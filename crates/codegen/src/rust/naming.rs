//! Identifier helpers — snake/pascal-case + panic-free ident builders.

use moonproof_codegen_core::{is_ascii_ident, to_pascal, to_snake};
use proc_macro2::Ident;
use quote::format_ident;

use crate::rust::error::{Result, RustEmitError};

/// Convert an IR identifier (camelCase, kebab-case, or punctuated) into the
/// `snake_case` form used for Rust methods and fields.
#[must_use]
pub fn to_snake_case(s: &str) -> String {
    to_snake(s)
}

/// Build a `proc_macro2::Ident` for the given identifier string without ever
/// panicking on kebab-case, punctuation, leading digits, or keywords.
/// Uses `r#name` for raw-capable Rust keywords and `name_` for keywords that
/// Rust forbids as raw identifiers (`self`, `Self`, `super`, `crate`).
#[must_use]
pub fn ident(s: &str) -> Ident {
    let stripped = s.strip_prefix("r#").unwrap_or(s);
    let clean = if is_ascii_ident(stripped) {
        stripped.to_owned()
    } else {
        to_snake(stripped)
    };
    if is_non_raw_rust_keyword(&clean) {
        format_ident!("{}_", clean)
    } else if is_rust_keyword(&clean) {
        format_ident!("r#{}", clean)
    } else {
        format_ident!("{}", clean)
    }
}

/// Build a Rust type identifier (struct / enum), preserving already-valid
/// canonical identifiers (such as `Either_d9`) and converting kebab-case /
/// punctuated names (`note-record`) to `PascalCase`.
#[must_use]
pub fn type_ident(s: &str) -> Ident {
    let stripped = s.strip_prefix("r#").unwrap_or(s);
    if is_ascii_ident(stripped) {
        ident(stripped)
    } else {
        ident(&to_pascal(stripped))
    }
}

/// Build a Rust struct field identifier (`snake_case` + keyword escaping).
#[must_use]
pub fn field_ident(s: &str) -> Ident {
    let stripped = s.strip_prefix("r#").unwrap_or(s);
    ident(&to_snake(stripped))
}

/// Build a Rust circuit parameter identifier (`snake_case` + keyword escaping
/// + avoiding collision with the fixed `ctx: CircuitCallContext` parameter).
#[must_use]
pub fn param_ident(s: &str) -> Ident {
    let stripped = s.strip_prefix("r#").unwrap_or(s);
    let base = to_snake(stripped);
    if base == "ctx" {
        format_ident!("ctx_")
    } else {
        ident(&base)
    }
}

/// Build a Rust enum variant identifier (`PascalCase` + keyword escaping).
#[must_use]
pub fn variant_ident(s: &str) -> Ident {
    let stripped = s.strip_prefix("r#").unwrap_or(s);
    ident(&to_pascal(stripped))
}

/// String form of a Rust member/field identifier for collision validation.
pub(crate) fn rust_member(s: &str) -> String {
    let base = to_snake(s);
    if base == "_" {
        return base;
    }
    ident(&base).to_string()
}

/// String form of a Rust nominal type / contract identifier for collision validation.
pub(crate) fn rust_type(s: &str) -> String {
    let base = if is_ascii_ident(s) {
        s.to_owned()
    } else {
        to_pascal(s)
    };
    if base == "_" {
        return base;
    }
    moonproof_codegen_core::safe_ident(&base)
}

/// String form of a Rust circuit parameter identifier for collision validation.
pub(crate) fn rust_param(s: &str) -> String {
    let base = to_snake(s);
    if base == "_" {
        return base;
    }
    if base == "ctx" {
        return "ctx_".to_owned();
    }
    ident(&base).to_string()
}

/// String form of a Rust enum variant identifier for collision validation.
pub(crate) fn rust_variant(s: &str) -> String {
    let base = to_pascal(s);
    if base == "_" {
        return base;
    }
    ident(&base).to_string()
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

fn is_non_raw_rust_keyword(s: &str) -> bool {
    matches!(s, "self" | "Self" | "super" | "crate")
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
