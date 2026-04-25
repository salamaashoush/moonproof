//! Opaque secret-handle types + the `SigningProvider` callback interface.
//!
//! Per RFC 0001 §"Secret types across the FFI boundary", secrets cross
//! the FFI boundary as opaque `Object` handles, never as records or raw
//! `bytes`. Hosts get a class with no field accessors; calling
//! `.expose()` materializes a host-language-native byte array for one
//! call's worth of work.
//!
//! `SigningProvider` is `Send + Sync` — load-bearing, not decorative.
//! RFC 0001 §"`Send + Sync` is load-bearing — Schnorr nonce-reuse defense"
//! mandates it. The proc-macro generator refuses any callback interface
//! without it.

use std::fmt;
use std::sync::Arc;

use moonproof_keystore::Secret;

use crate::error::SigningError;

/// A secret byte buffer that crosses FFI as an opaque handle.
///
/// Hosts receive an `Arc<SecretBytes>` (typed as the corresponding
/// host-language opaque class). The `expose()` method materializes a
/// host-language byte array; the original buffer zeroizes when the last
/// `Arc` drops.
#[derive(uniffi::Object)]
pub struct SecretBytes {
    inner: Secret<Vec<u8>>,
}

#[uniffi::export]
impl SecretBytes {
    /// Build a handle from already-host-visible plaintext bytes. Test
    /// harnesses and demos use this; production hosts typically only
    /// receive `SecretBytes` as a callback argument from Rust and never
    /// construct one directly.
    #[uniffi::constructor]
    pub fn from_plaintext(plaintext: Vec<u8>) -> Arc<Self> {
        Arc::new(Self {
            inner: Secret::new(plaintext),
        })
    }

    /// Read the wrapped bytes. Hosts MUST NOT retain the returned slice
    /// past the immediate call — the Rust-side buffer zeroizes when the
    /// last `Arc<Self>` drops.
    pub fn expose(&self) -> Vec<u8> {
        self.inner.expose(Clone::clone)
    }

    /// Length of the wrapped buffer.
    pub fn len(&self) -> u32 {
        self.inner
            .expose(|v| u32::try_from(v.len()).unwrap_or(u32::MAX))
    }

    /// `true` if the wrapped buffer is empty.
    pub fn is_empty(&self) -> bool {
        self.inner.expose(Vec::is_empty)
    }
}

impl SecretBytes {
    /// Internal constructor — bypasses the UniFFI `Arc` wrapping for
    /// the host-side `from_plaintext` constructor. Used by
    /// `sign_payloads` to wrap each input payload before handing it to
    /// the host signer.
    pub(crate) fn build(bytes: Vec<u8>) -> Arc<Self> {
        Arc::new(Self {
            inner: Secret::new(bytes),
        })
    }
}

impl fmt::Debug for SecretBytes {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SecretBytes")
            .field("len", &self.len())
            .field("contents", &"<redacted>")
            .finish()
    }
}

/// Host-implemented signing trait.
///
/// `Send + Sync` is **load-bearing** per RFC 0001 §"Schnorr nonce-reuse
/// defense" — the proc-macro callback-interface codegen requires the
/// bound and there is no opt-out.
#[uniffi::export(callback_interface)]
pub trait SigningProvider: Send + Sync {
    /// Sign `payload` and return the signature. The payload is delivered
    /// as an opaque `SecretBytes` handle; hosts call `.expose()` to read
    /// the bytes for the duration of the signing call only.
    fn sign(&self, payload: Arc<SecretBytes>) -> Result<Vec<u8>, SigningError>;
}

/// Sign every payload in `payloads` using the host's signer, in order.
///
/// **Calls into the host signer are serialized.** RFC 0001 §"`Send +
/// Sync` is load-bearing — Schnorr nonce-reuse defense" specifies that
/// the binding stub serializes calls by default; we issue them one at a
/// time and `await` each before starting the next so even hosts whose
/// signing implementation is internally racy (e.g. a Schnorr signer with
/// a non-thread-safe nonce counter) cannot trip nonce reuse via this
/// surface.
///
/// The async marker lets hosts `await` the result without blocking
/// their event loop while the per-call work progresses. It does NOT
/// authorize parallelism in the host signer.
#[uniffi::export(async_runtime = "tokio")]
pub async fn sign_payloads(
    provider: Box<dyn SigningProvider>,
    payloads: Vec<Vec<u8>>,
) -> Result<Vec<Vec<u8>>, SigningError> {
    // UniFFI's callback-interface codegen materializes the trait as a
    // `Box<dyn Trait>`. We promote to `Arc` so each task can hold a
    // reference; `Arc::from(Box<T>)` is allocation-free for unsized T.
    let provider: Arc<dyn SigningProvider> = Arc::from(provider);
    let mut signatures = Vec::with_capacity(payloads.len());
    for payload in payloads {
        let provider = Arc::clone(&provider);
        let secret = SecretBytes::build(payload);
        // `spawn_blocking` so the (sync, host-defined) signer call
        // doesn't block a Tokio worker thread; we still `.await` each
        // before starting the next, preserving serialization.
        let signature = tokio::task::spawn_blocking(move || provider.sign(secret))
            .await
            .map_err(|e| SigningError::Internal {
                details: format!("join error: {e}"),
            })??;
        signatures.push(signature);
    }
    Ok(signatures)
}
