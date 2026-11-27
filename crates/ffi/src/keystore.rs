//! Opaque secret-handle types + the `SigningProvider` callback interface.
//!
//! Secrets cross the FFI boundary
//! the FFI boundary as opaque `Object` handles, never as records or raw
//! `bytes`. Hosts get a class with no field accessors; calling
//! `.expose()` materializes a host-language-native byte array for one
//! call's worth of work.
//!
//! `SigningProvider` is `Send + Sync` — load-bearing, not decorative.
//! `Send + Sync` is load-bearing — Schnorr nonce-reuse defense:
//! mandates it. The proc-macro generator refuses any callback interface
//! without it.

use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use moonproof_keystore::{format as ks_format, seed as ks_seed, Secret};
use moonproof_wallet::abstractions::NetworkId;

use crate::error::{KeystoreError, SigningError};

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
    /// Internal constructor — bypasses the `UniFFI` `Arc` wrapping for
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
/// `Send + Sync` is **load-bearing** for the Schnorr nonce-reuse
/// defense" — the proc-macro callback-interface codegen requires the
/// bound and there is no opt-out.
#[uniffi::export(with_foreign)]
pub trait SigningProvider: Send + Sync {
    /// Sign `payload` and return the signature. The payload is delivered
    /// as an opaque `SecretBytes` handle; hosts call `.expose()` to read
    /// the bytes for the duration of the signing call only.
    fn sign(&self, payload: Arc<SecretBytes>) -> Result<Vec<u8>, SigningError>;
}

/// Sign every payload in `payloads` using the host's signer, in order.
///
/// **Calls into the host signer are serialized.** The `Send +
/// Sync` is load-bearing — Schnorr nonce-reuse defense" specifies that
/// the binding stub serializes calls by default; we issue them one at a
/// time and `await` each before starting the next so even hosts whose
/// signing implementation is internally racy (e.g. a Schnorr signer with
/// a non-thread-safe nonce counter) cannot trip nonce reuse via this
/// surface.
///
/// The async marker lets hosts `await` the result without blocking
/// their event loop while the per-call work progresses. It does NOT
/// authorize parallelism in the host signer. Hosts that *do* want
/// parallel signing (because their key material is thread-safe and
/// their per-call work is expensive) opt in via
/// [`ParallelSigningProvider`] + [`sign_payloads_parallel`].
#[uniffi::export(async_runtime = "tokio")]
pub async fn sign_payloads(
    provider: std::sync::Arc<dyn SigningProvider>,
    payloads: Vec<Vec<u8>>,
) -> Result<Vec<Vec<u8>>, SigningError> {
    // UniFFI's callback-interface codegen materializes the trait as a
    // `Box<dyn Trait>`. We promote to `Arc` so each task can hold a
    // reference; `Arc::from(Box<T>)` is allocation-free for unsized T.
    let provider: Arc<dyn SigningProvider> = provider;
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

/// Opt-in parallel-signing trait. Hosts that implement this commit to
/// safely handling concurrent `sign` calls — their per-key nonce
/// counter / keystream / hardware token must be thread-safe.
///
/// **Why a separate trait, not a flag on `SigningProvider`?** The design
/// §"`Send + Sync` is load-bearing" is explicit: serial-by-default is
/// the safe baseline, and opting into parallelism must be a
/// trait-level affirmative act so a host can't accidentally upgrade
/// their existing serial implementation by changing one constructor
/// argument. The two traits are intentionally distinct types.
///
/// `Send + Sync` is mandated by `UniFFI`'s callback-interface codegen
/// and is doubly load-bearing here — without it, the parallel
/// dispatch in [`sign_payloads_parallel`] couldn't share the
/// `Arc<dyn ParallelSigningProvider>` across worker threads.
#[uniffi::export(with_foreign)]
pub trait ParallelSigningProvider: Send + Sync {
    /// Sign `payload`. Implementations MUST be safe to call
    /// concurrently from multiple threads.
    fn sign(&self, payload: Arc<SecretBytes>) -> Result<Vec<u8>, SigningError>;
}

/// Parallel variant of [`sign_payloads`]. Calls into the host
/// `ParallelSigningProvider` may run concurrently — hosts assert
/// thread-safety by implementing the parallel trait rather than the
/// serial one. Output order matches input order regardless of
/// completion order.
///
/// Use this only when:
/// 1. The host's signer is provably thread-safe (e.g. a hardware
///    token with internal serialization, or a deterministic
///    keyed hash like HMAC).
/// 2. Per-call work is expensive enough that parallelism is worth
///    the risk surface.
#[uniffi::export(async_runtime = "tokio")]
pub async fn sign_payloads_parallel(
    provider: std::sync::Arc<dyn ParallelSigningProvider>,
    payloads: Vec<Vec<u8>>,
) -> Result<Vec<Vec<u8>>, SigningError> {
    let provider: Arc<dyn ParallelSigningProvider> = provider;
    let mut handles = Vec::with_capacity(payloads.len());
    for payload in payloads {
        let provider = Arc::clone(&provider);
        let secret = SecretBytes::build(payload);
        handles.push(tokio::task::spawn_blocking(move || provider.sign(secret)));
    }
    let mut signatures = Vec::with_capacity(handles.len());
    for h in handles {
        let signature = h.await.map_err(|e| SigningError::Internal {
            details: format!("join error: {e}"),
        })??;
        signatures.push(signature);
    }
    Ok(signatures)
}

// =============================================================================
// Encrypted keystore CRUD + BIP39 mnemonic helpers (unified with Flutter & CLI)
// =============================================================================

/// Public metadata summary of an on-disk encrypted keystore. Never carries
/// secret key material.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct KeystoreSummary {
    pub name: String,
    pub created_at_iso: String,
    pub kind: String,
    pub network: Option<String>,
    pub night_address: Option<String>,
    pub shielded_address: Option<String>,
    pub dust_address: Option<String>,
    pub coin_pk_hex: Option<String>,
    pub enc_pk_hex: Option<String>,
    pub path: String,
}

/// Generate a fresh BIP39 mnemonic phrase (`words`: 12, 15, 18, 21, or 24).
#[uniffi::export]
pub fn generate_mnemonic(words: u8) -> Result<String, KeystoreError> {
    let mut rng = rand::rngs::OsRng;
    let (phrase, _seed) =
        ks_seed::generate(&mut rng, usize::from(words)).map_err(|e| {
            KeystoreError::InvalidMnemonic {
                details: e.to_string(),
            }
        })?;
    Ok(phrase)
}

/// Validate a BIP39 mnemonic phrase against the English wordlist + checksum.
#[uniffi::export]
pub fn validate_mnemonic(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    phrase: String,
) -> bool {
    ks_seed::seed_from_mnemonic(&phrase).is_ok()
}

/// Platform default directory for keystores (`<config_dir>/moonproof/keystores`).
#[uniffi::export]
pub fn default_keystore_dir() -> Option<String> {
    dirs::config_dir().map(|d| d.join("moonproof").join("keystores").display().to_string())
}

fn resolve_keystore_dir(dir: Option<String>) -> Result<PathBuf, KeystoreError> {
    if let Some(d) = dir.filter(|s| !s.is_empty()) {
        return Ok(PathBuf::from(d));
    }
    dirs::config_dir()
        .map(|d| d.join("moonproof").join("keystores"))
        .ok_or_else(|| KeystoreError::Io {
            details: "could not resolve default keystore directory".to_owned(),
        })
}

fn summary_from_file(file: &ks_format::KeystoreFile, path: &Path) -> KeystoreSummary {
    let (kind, addresses, network) = match &file.body {
        ks_format::KeystoreBody::EncryptedSeed(b) => (
            "encrypted_seed",
            b.addresses.as_ref(),
            b.addresses.as_ref().map(|a| a.network.clone()),
        ),
        ks_format::KeystoreBody::HardwareRef(_) => ("hardware_ref", None, None),
    };
    KeystoreSummary {
        name: file.name.clone(),
        created_at_iso: file.created_at.to_rfc3339(),
        kind: kind.to_owned(),
        network,
        night_address: addresses.and_then(|a| a.night_bech32.clone()),
        shielded_address: addresses.and_then(|a| a.shielded_bech32.clone()),
        dust_address: addresses.and_then(|a| a.dust_bech32.clone()),
        coin_pk_hex: addresses.map(|a| a.coin_pk_hex.clone()),
        enc_pk_hex: addresses.map(|a| a.enc_pk_hex.clone()),
        path: path.display().to_string(),
    }
}

/// Create and persist a new encrypted keystore sealed under `password`.
#[uniffi::export]
pub fn keystore_create(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    name: String,
    password: String,
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    mnemonic: String,
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    network: String,
    data_dir: Option<String>,
) -> Result<KeystoreSummary, KeystoreError> {
    let password = zeroize::Zeroizing::new(password);
    let dir = resolve_keystore_dir(data_dir)?;
    std::fs::create_dir_all(&dir).map_err(|e| KeystoreError::Io {
        details: format!("creating {}: {e}", dir.display()),
    })?;
    let path = ks_format::keystore_path(&dir, &name).map_err(|e| KeystoreError::Other {
        details: e.to_string(),
    })?;
    if path.exists() {
        return Err(KeystoreError::AlreadyExists {
            details: format!("keystore `{name}` already exists at {}", path.display()),
        });
    }
    let net = NetworkId::from_label(&network);
    let seed_secret =
        ks_seed::seed_from_mnemonic(&mnemonic).map_err(|e| KeystoreError::InvalidMnemonic {
            details: e.to_string(),
        })?;
    let addresses = seed_secret
        .expose(|b| moonproof_wallet::derive_addresses(&b.0, &net))
        .map_err(|e| KeystoreError::Other {
            details: e.to_string(),
        })?;
    let mut rng = rand::rngs::OsRng;
    let file = ks_format::build_encrypted_seed(
        &mut rng,
        password.as_bytes(),
        &name,
        chrono::Utc::now(),
        &seed_secret,
        Some(addresses),
    )
    .map_err(|e| KeystoreError::Other {
        details: format!("sealing keystore: {e}"),
    })?;
    ks_format::write_atomic(&path, &file).map_err(|e| KeystoreError::Io {
        details: format!("writing {}: {e}", path.display()),
    })?;
    Ok(summary_from_file(&file, &path))
}

/// List every valid keystore in `data_dir` (or the platform default dir).
#[uniffi::export]
pub fn keystore_list(data_dir: Option<String>) -> Result<Vec<KeystoreSummary>, KeystoreError> {
    let dir = resolve_keystore_dir(data_dir)?;
    if !dir.exists() {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    let entries = std::fs::read_dir(&dir).map_err(|e| KeystoreError::Io {
        details: format!("reading {}: {e}", dir.display()),
    })?;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|s| s.to_str()) != Some("json") {
            continue;
        }
        if let Ok(file) = ks_format::read(&path) {
            out.push(summary_from_file(&file, &path));
        }
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(out)
}

/// Read public metadata for a single keystore by `name`.
#[uniffi::export]
pub fn keystore_read(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    name: String,
    data_dir: Option<String>,
) -> Result<KeystoreSummary, KeystoreError> {
    let dir = resolve_keystore_dir(data_dir)?;
    let path = ks_format::keystore_path(&dir, &name).map_err(|e| KeystoreError::Other {
        details: e.to_string(),
    })?;
    if !path.is_file() {
        return Err(KeystoreError::NotFound {
            details: format!("keystore `{name}` not found at {}", path.display()),
        });
    }
    let file = ks_format::read(&path).map_err(|e| KeystoreError::Io {
        details: format!("reading {}: {e}", path.display()),
    })?;
    Ok(summary_from_file(&file, &path))
}

/// Verify whether `password` decrypts keystore `name`.
#[uniffi::export]
pub fn keystore_verify_password(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    name: String,
    password: String,
    data_dir: Option<String>,
) -> Result<bool, KeystoreError> {
    let password = zeroize::Zeroizing::new(password);
    let dir = resolve_keystore_dir(data_dir)?;
    let path = ks_format::keystore_path(&dir, &name).map_err(|e| KeystoreError::Other {
        details: e.to_string(),
    })?;
    if !path.is_file() {
        return Err(KeystoreError::NotFound {
            details: format!("keystore `{name}` not found at {}", path.display()),
        });
    }
    let file = ks_format::read(&path).map_err(|e| KeystoreError::Io {
        details: format!("reading {}: {e}", path.display()),
    })?;
    match ks_format::unlock_encrypted_seed(&file, password.as_bytes()) {
        Ok(_) => Ok(true),
        Err(moonproof_keystore::Error::Decrypt) => Ok(false),
        Err(e) => Err(KeystoreError::Other {
            details: e.to_string(),
        }),
    }
}

/// Re-encrypt keystore `name` under `new_password`.
#[uniffi::export]
pub fn keystore_change_password(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    name: String,
    old_password: String,
    new_password: String,
    data_dir: Option<String>,
) -> Result<KeystoreSummary, KeystoreError> {
    let old_password = zeroize::Zeroizing::new(old_password);
    let new_password = zeroize::Zeroizing::new(new_password);
    let dir = resolve_keystore_dir(data_dir)?;
    let path = ks_format::keystore_path(&dir, &name).map_err(|e| KeystoreError::Other {
        details: e.to_string(),
    })?;
    if !path.is_file() {
        return Err(KeystoreError::NotFound {
            details: format!("keystore `{name}` not found at {}", path.display()),
        });
    }
    let file = ks_format::read(&path).map_err(|e| KeystoreError::Io {
        details: format!("reading {}: {e}", path.display()),
    })?;
    let seed =
        ks_format::unlock_encrypted_seed(&file, old_password.as_bytes()).map_err(|e| match e {
            moonproof_keystore::Error::Decrypt => KeystoreError::Decrypt {
                details: "wrong password".to_owned(),
            },
            other => KeystoreError::Other {
                details: other.to_string(),
            },
        })?;
    let addresses = match &file.body {
        ks_format::KeystoreBody::EncryptedSeed(b) => b.addresses.clone(),
        ks_format::KeystoreBody::HardwareRef(_) => {
            return Err(KeystoreError::Other {
                details: "change_password is not applicable to hardware-ref keystores".to_owned(),
            });
        }
    };
    let mut rng = rand::rngs::OsRng;
    let updated = ks_format::build_encrypted_seed(
        &mut rng,
        new_password.as_bytes(),
        &file.name,
        file.created_at,
        &seed,
        addresses,
    )
    .map_err(|e| KeystoreError::Other {
        details: format!("re-sealing keystore: {e}"),
    })?;
    ks_format::write_atomic(&path, &updated).map_err(|e| KeystoreError::Io {
        details: format!("writing {}: {e}", path.display()),
    })?;
    Ok(summary_from_file(&updated, &path))
}

/// Delete keystore `name` from disk.
#[uniffi::export]
pub fn keystore_delete(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    name: String,
    data_dir: Option<String>,
) -> Result<(), KeystoreError> {
    let dir = resolve_keystore_dir(data_dir)?;
    let path = ks_format::keystore_path(&dir, &name).map_err(|e| KeystoreError::Other {
        details: e.to_string(),
    })?;
    if !path.is_file() {
        return Err(KeystoreError::NotFound {
            details: format!("keystore `{name}` not found at {}", path.display()),
        });
    }
    std::fs::remove_file(&path).map_err(|e| KeystoreError::Io {
        details: format!("removing {}: {e}", path.display()),
    })
}
