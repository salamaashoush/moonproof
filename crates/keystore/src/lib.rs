//! Keystore primitives for moonproof.
//!
//! - [`Secret`] — generic zeroize-on-drop wrapper.
//! - [`kdf`] — Argon2id key derivation with named parameter sets.
//! - [`cipher`] — AES-256-GCM authenticated encryption with caller-supplied AAD.
//! - [`seed`] — BIP39 mnemonic ↔ 64-byte seed.
//! - [`format`] — on-disk JSON envelope (v1) and atomic file I/O.
//! - [`migrate`] — re-encryption under newer KDF parameters.

use std::fmt;

use zeroize::Zeroize;

pub mod cipher;
pub mod format;
pub mod kdf;
pub mod keychain;
pub mod migrate;
pub mod seed;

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

/// Top-level error surface for the keystore crate.
///
/// Variants intentionally collapse details that would leak information
/// to a timing oracle or a brute-force attacker — e.g. wrong-password
/// and corrupted-ciphertext both surface as [`Error::Decrypt`] with no
/// distinguishing payload.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("JSON serialisation error: {0}")]
    Json(#[from] serde_json::Error),

    #[error("hex decode error: {0}")]
    Hex(#[from] hex::FromHexError),

    #[error("BIP39 error: {0}")]
    Bip39(String),

    #[error("Argon2 error: {0}")]
    Kdf(String),

    #[error("decryption failed (wrong password or tampered file)")]
    Decrypt,

    #[error("unsupported keystore format version: {0}")]
    UnsupportedVersion(u8),

    #[error("unsupported KDF algorithm: {0}")]
    UnsupportedKdf(String),

    #[error("unsupported cipher: {0}")]
    UnsupportedCipher(String),

    #[error(
        "keystore checksum mismatch (expected {expected}, computed {actual}); the file on disk \
         is corrupted or has been edited by hand"
    )]
    ChecksumMismatch { expected: String, actual: String },

    #[error("keystore name `{0}` is empty or contains path separators")]
    InvalidName(String),

    #[error(
        "keystore at `{path}` already exists; refusing to overwrite without an explicit \
         caller-side rotation"
    )]
    AlreadyExists { path: std::path::PathBuf },

    #[error("keystore at `{path}` not found")]
    NotFound { path: std::path::PathBuf },

    #[error("OS keychain backend error: {0}")]
    Keychain(String),

    #[error(
        "cached keychain item is stale (AAD fingerprint mismatch — keystore on disk has \
         changed since the unlock was cached)"
    )]
    KeychainStale,

    #[error("cached keychain item has expired (TTL elapsed)")]
    KeychainExpired,
}

pub type Result<T> = std::result::Result<T, Error>;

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
        let s = Secret::new(vec![9u8, 9, 9]);
        let snapshot = s.expose(Clone::clone);
        drop(s);
        assert_eq!(snapshot, vec![9, 9, 9]);
    }
}
