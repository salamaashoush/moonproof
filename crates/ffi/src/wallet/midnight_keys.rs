//! Opaque-bytes wrappers for midnight ledger secret/public-key types
//! used by the shielded + dust + facade FFI surface.
//!
//! Each type wraps the corresponding `midnight_*` Rust value and
//! exposes `from_bytes(Vec<u8>)` / `bytes() -> Vec<u8>` constructors
//! using `moonproof_ledger::serialize::tagged_serialize` /
//! `tagged_deserialize` — the same wire format the wallet's existing
//! sync layer uses for transactions and events. Hosts treat these
//! Objects as opaque handles; the bytes round-trip cleanly so they
//! can be persisted, transmitted, or stored in a keystore.
//!
//! Constructors that produce keys from a 32-byte seed are also
//! exposed where the underlying type supports them — `from_seed_bytes`
//! mirrors the wallet's own `Seed::from(...)` / `derive_secret_key`
//! patterns so callers can derive without a separate keystore round
//! trip.

use std::sync::Arc;

use moonproof_ledger::base_crypto::time::Duration;
use moonproof_ledger::ledger::dust::{
    DustParameters as RustDustParameters, DustPublicKey as RustDustPublicKey,
    DustSecretKey as RustDustSecretKey,
};
use moonproof_ledger::serialize::{tagged_deserialize, tagged_serialize};
use moonproof_ledger::zswap::keys::{SecretKeys as RustZswapSecretKeys, Seed as RustZswapSeed};

use crate::error::WalletError;

fn ser<T: moonproof_ledger::serialize::Serializable + moonproof_ledger::serialize::Tagged>(
    value: &T,
) -> Result<Vec<u8>, WalletError> {
    let mut buf = Vec::with_capacity(256);
    tagged_serialize(value, &mut buf).map_err(|e| WalletError::Serialization {
        details: format!("tagged_serialize: {e}"),
    })?;
    Ok(buf)
}

fn de<T: moonproof_ledger::serialize::Deserializable + moonproof_ledger::serialize::Tagged>(
    bytes: &[u8],
) -> Result<T, WalletError> {
    tagged_deserialize::<T>(&mut std::io::Cursor::new(bytes)).map_err(|e| {
        WalletError::Serialization {
            details: format!("tagged_deserialize: {e}"),
        }
    })
}

// =============================================================================
// ZswapSecretKeys — shielded wallet's coin + encryption secret keys.
// =============================================================================

/// Shielded (zswap) wallet secret keys: coin secret key + encryption
/// secret key.
///
/// Constructed from a 32-byte seed via [`Self::from_seed`]. Treat the
/// seed itself as the persistable secret — `moonproof_ledger::zswap::SecretKeys`
/// is a derived value the wallet recomputes on demand, so we keep the
/// FFI surface minimal and don't expose a `bytes()` round trip on the
/// derived keys themselves (the underlying type intentionally does not
/// implement `Serializable`).
#[derive(uniffi::Object)]
pub struct ZswapSecretKeys {
    pub(crate) inner: RustZswapSecretKeys,
}

#[uniffi::export]
impl ZswapSecretKeys {
    /// Derive both coin + encryption secret keys from a 32-byte seed.
    #[uniffi::constructor]
    pub fn from_seed(
        #[expect(
            clippy::needless_pass_by_value,
            reason = "UniFFI passes exported arguments by value"
        )]
        seed: Vec<u8>,
    ) -> Result<Arc<Self>, WalletError> {
        let arr = <[u8; 32]>::try_from(seed.as_slice()).map_err(|_| WalletError::InvalidSeed {
            details: format!("expected 32 bytes, got {}", seed.len()),
        })?;
        Ok(Arc::new(Self {
            inner: RustZswapSecretKeys::from(RustZswapSeed::from(arr)),
        }))
    }
}

// =============================================================================
// DustSecretKey + DustPublicKey + DustParameters.
// =============================================================================

/// Dust wallet secret key. Derive from a 32-byte seed via
/// [`Self::derive`] (mirrors `DustSecretKey::derive_secret_key`).
#[derive(uniffi::Object)]
pub struct DustSecretKey {
    pub(crate) inner: RustDustSecretKey,
}

#[uniffi::export]
impl DustSecretKey {
    /// Derive a dust secret key from a 32-byte seed.
    #[uniffi::constructor]
    pub fn derive(
        #[expect(
            clippy::needless_pass_by_value,
            reason = "UniFFI passes exported arguments by value"
        )]
        seed: Vec<u8>,
    ) -> Result<Arc<Self>, WalletError> {
        let arr = <[u8; 32]>::try_from(seed.as_slice()).map_err(|_| WalletError::InvalidSeed {
            details: format!("expected 32 bytes, got {}", seed.len()),
        })?;
        Ok(Arc::new(Self {
            inner: RustDustSecretKey::derive_secret_key(&arr),
        }))
    }

    /// The corresponding dust public key.
    pub fn public_key(&self) -> Arc<DustPublicKey> {
        Arc::new(DustPublicKey {
            inner: RustDustPublicKey::from(self.inner.clone()),
        })
    }
}

#[derive(uniffi::Object)]
pub struct DustPublicKey {
    pub(crate) inner: RustDustPublicKey,
}

#[uniffi::export]
impl DustPublicKey {
    #[uniffi::constructor]
    pub fn from_bytes(
        #[expect(
            clippy::needless_pass_by_value,
            reason = "UniFFI passes exported arguments by value"
        )]
        bytes: Vec<u8>,
    ) -> Result<Arc<Self>, WalletError> {
        Ok(Arc::new(Self {
            inner: de::<RustDustPublicKey>(&bytes)?,
        }))
    }

    pub fn bytes(&self) -> Result<Vec<u8>, WalletError> {
        ser(&self.inner)
    }
}

/// Per-network dust parameters used to construct a fresh
/// [`crate::wallet::dust::DustState`] before any chain events are
/// applied. In practice these come from the indexer's `block(None)
/// .ledger_parameters` (see
/// [`crate::wallet::facade::fetch_chain_parameters_via_indexer`]); the
/// exposed constructor lets hosts build them from primitives for
/// tests / mocks.
#[derive(uniffi::Object)]
pub struct DustParameters {
    pub(crate) inner: RustDustParameters,
}

#[uniffi::export]
impl DustParameters {
    /// Build dust parameters from primitives matching the on-chain
    /// shape. `night_dust_ratio` is `u64`, `generation_decay_rate` is
    /// `u32`, `dust_grace_period_seconds` is the grace window in
    /// whole seconds.
    #[uniffi::constructor]
    pub fn new(
        night_dust_ratio: u64,
        generation_decay_rate: u32,
        dust_grace_period_seconds: i64,
    ) -> Arc<Self> {
        Arc::new(Self {
            inner: RustDustParameters {
                night_dust_ratio,
                generation_decay_rate,
                dust_grace_period: Duration::from_secs(i128::from(dust_grace_period_seconds)),
            },
        })
    }

    #[uniffi::constructor]
    pub fn from_bytes(
        #[expect(
            clippy::needless_pass_by_value,
            reason = "UniFFI passes exported arguments by value"
        )]
        bytes: Vec<u8>,
    ) -> Result<Arc<Self>, WalletError> {
        Ok(Arc::new(Self {
            inner: de::<RustDustParameters>(&bytes)?,
        }))
    }

    pub fn bytes(&self) -> Result<Vec<u8>, WalletError> {
        ser(&self.inner)
    }

    pub fn night_dust_ratio(&self) -> u64 {
        self.inner.night_dust_ratio
    }

    pub fn generation_decay_rate(&self) -> u32 {
        self.inner.generation_decay_rate
    }

    pub fn dust_grace_period_seconds(&self) -> i64 {
        // `Duration::as_seconds` returns i128; the grace period
        // realistically fits in i64 (max ~292 billion years), but
        // saturating to i64::MAX defensively avoids panic on
        // pathological values.
        i64::try_from(self.inner.dust_grace_period.as_seconds()).unwrap_or(i64::MAX)
    }
}
