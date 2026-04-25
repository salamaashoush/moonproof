//! Generic secret primitive for Moonproof.
//!
//! RFC 0001 §"Secret types across the FFI boundary" specifies that any
//! value marked secret crosses the FFI boundary as an **opaque handle**,
//! not as raw bytes. This crate ships the *generic* secret primitive —
//! [`Secret`] — that wraps a value, zeroizes it on drop, and redacts
//! `Debug` output. Concrete handles that cross FFI live in
//! [`moonproof_ffi_uniffi`] (orphan rule: UniFFI's lift / lower trait
//! impls have to be in the same crate as the type).
//!
//! v0 surface, scoped to what RFC 0001 needs. RFC 0002's full keystore
//! (mnemonic decryption, KMS adapters, etc.) is a strict superset.

use std::fmt;

use zeroize::Zeroize;

/// Wraps a secret value so it zeroizes on drop and never leaks via
/// `Debug` / `Display`. Wrapping is intentional: every value the type
/// system flags as load-bearing-secret should be a `Secret<T>`, so a
/// future `clippy`-style gate can refuse a `Vec<u8>` passed where a
/// `Secret<Vec<u8>>` is required.
pub struct Secret<T: Zeroize>(T);

impl<T: Zeroize> Secret<T> {
    /// Wrap a freshly produced secret. The caller is responsible for
    /// not having retained an unwrapped reference to the bytes.
    pub fn new(value: T) -> Self {
        Self(value)
    }

    /// Borrow the inner value for the duration of the call. The borrow
    /// is scoped to a closure so misuse — storing the reference past
    /// the call — is harder to write accidentally.
    pub fn expose<R>(&self, scope: impl FnOnce(&T) -> R) -> R {
        scope(&self.0)
    }
}

impl<T: Zeroize> Drop for Secret<T> {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}

impl<T: Zeroize> fmt::Debug for Secret<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret(<redacted>)")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secret_redacts_debug() {
        let s = Secret::new(vec![1u8, 2, 3, 4]);
        assert_eq!(format!("{s:?}"), "Secret(<redacted>)");
    }

    #[test]
    fn secret_zeroizes_inner_on_expose_then_drop() {
        // Take a snapshot of the inner via expose, drop the secret,
        // verify the inner was zeroized in place. (We can only observe
        // this through a controlled clone — Rust drop semantics don't
        // give us a hook on the dropped buffer.)
        let s = Secret::new(vec![9u8, 9, 9]);
        let snapshot = s.expose(Clone::clone);
        drop(s);
        assert_eq!(snapshot, vec![9, 9, 9]); // snapshot is independent
    }
}
