//! Midnight ledger secret/public-key wrappers — `ZswapSecretKeys`,
//! `DustSecretKey`, `DustPublicKey`, `DustParameters`.
//!
//! Mirrors `crates/sdk-ffi/src/wallet/midnight_keys.rs`. Storage-
//! bound types ride as tagged-serialize bytes (`Buffer` / `Uint8Array`).

use moonproof_ledger::base_crypto::time::Duration as RustDuration;
use moonproof_ledger::ledger::dust::{
    DustParameters as RustDustParameters, DustPublicKey as RustDustPublicKey,
    DustSecretKey as RustDustSecretKey,
};
use moonproof_ledger::serialize::{Serializable, Tagged, tagged_deserialize, tagged_serialize};
use moonproof_ledger::zswap::keys::{SecretKeys as RustZswapSecretKeys, Seed as RustZswapSeed};
use moonproof_macros::js_export;

use crate::js::{JsBytes, Result, err};

fn ser<T: Serializable + Tagged>(value: &T, context: &'static str) -> Result<JsBytes> {
    let mut buf = Vec::with_capacity(256);
    tagged_serialize(value, &mut buf).map_err(|e| err(format!("{context}: {e}")))?;
    Ok(JsBytes::from(buf))
}

fn de<T: moonproof_ledger::serialize::Deserializable + Tagged>(
    bytes: &[u8],
    context: &'static str,
) -> Result<T> {
    tagged_deserialize::<T>(&mut std::io::Cursor::new(bytes))
        .map_err(|e| err(format!("{context}: {e}")))
}

// ============================================================================
// ZswapSecretKeys — shielded wallet's coin + encryption secret keys.
// ============================================================================

/// Shielded (zswap) wallet secret keys: coin secret key + encryption
/// secret key. Constructed from a 32-byte seed.
///
/// `moonproof_ledger::zswap::SecretKeys` doesn't expose a tagged-serialize
/// round trip — we keep the FFI surface minimal and only support
/// seed-based derivation. Treat the seed itself as the persistable
/// secret.
#[js_export]
pub struct ZswapSecretKeys {
    pub(crate) inner: RustZswapSecretKeys,
}

#[js_export]
impl ZswapSecretKeys {
    /// Derive both coin + encryption secret keys from a 32-byte seed.
    #[js_export(factory)]
    pub fn from_seed(
        #[expect(
            clippy::needless_pass_by_value,
            reason = "napi passes exported arguments by value"
        )]
        seed: JsBytes,
    ) -> Result<Self> {
        let arr = <[u8; 32]>::try_from(&seed[..])
            .map_err(|_| err(format!("expected 32-byte seed, got {}", seed.len())))?;
        Ok(Self {
            inner: RustZswapSecretKeys::from(RustZswapSeed::from(arr)),
        })
    }
}

// ============================================================================
// DustSecretKey
// ============================================================================

/// Dust wallet secret key. Derive from a 32-byte seed.
#[js_export]
pub struct DustSecretKey {
    pub(crate) inner: RustDustSecretKey,
}

#[js_export]
impl DustSecretKey {
    /// Derive a dust secret key from a 32-byte seed (mirrors
    /// `DustSecretKey::derive_secret_key`).
    #[js_export(factory)]
    pub fn derive(
        #[expect(
            clippy::needless_pass_by_value,
            reason = "napi passes exported arguments by value"
        )]
        seed: JsBytes,
    ) -> Result<Self> {
        let arr = <[u8; 32]>::try_from(&seed[..])
            .map_err(|_| err(format!("expected 32-byte seed, got {}", seed.len())))?;
        Ok(Self {
            inner: RustDustSecretKey::derive_secret_key(&arr),
        })
    }

    /// The corresponding dust public key.
    #[js_export]
    pub fn public_key(&self) -> DustPublicKey {
        DustPublicKey {
            inner: RustDustPublicKey::from(self.inner.clone()),
        }
    }
}

// ============================================================================
// DustPublicKey
// ============================================================================

#[js_export]
pub struct DustPublicKey {
    pub(crate) inner: RustDustPublicKey,
}

#[js_export]
impl DustPublicKey {
    /// Decode from a tagged-serialized `DustPublicKey` byte stream.
    #[js_export(factory)]
    pub fn from_bytes(
        #[expect(
            clippy::needless_pass_by_value,
            reason = "napi passes exported arguments by value"
        )]
        bytes: JsBytes,
    ) -> Result<Self> {
        Ok(Self {
            inner: de::<RustDustPublicKey>(&bytes[..], "DustPublicKey.from_bytes")?,
        })
    }

    /// Encode to a tagged-serialized `DustPublicKey` byte stream.
    #[js_export]
    pub fn bytes(&self) -> Result<JsBytes> {
        ser(&self.inner, "DustPublicKey.bytes")
    }
}

// ============================================================================
// DustParameters
// ============================================================================

/// Per-network dust parameters used to construct a fresh
/// `DustState` before any chain events are applied. In production
/// these come from the indexer's `block(None).ledger_parameters`.
#[js_export]
pub struct DustParameters {
    pub(crate) inner: RustDustParameters,
}

#[js_export]
impl DustParameters {
    /// Build dust parameters from primitives matching the on-chain
    /// shape. `night_dust_ratio` is a decimal-string `u64` — JS
    /// consumers `BigInt(s)` it on the way out.
    #[js_export(factory)]
    pub fn new(
        #[expect(
            clippy::needless_pass_by_value,
            reason = "napi passes exported arguments by value"
        )]
        night_dust_ratio: String,
        generation_decay_rate: u32,
        dust_grace_period_seconds: i64,
    ) -> Result<Self> {
        let value: u64 = night_dust_ratio
            .parse()
            .map_err(|e| err(format!("DustParameters.night_dust_ratio: {e}")))?;
        Ok(Self {
            inner: RustDustParameters {
                night_dust_ratio: value,
                generation_decay_rate,
                dust_grace_period: RustDuration::from_secs(i128::from(dust_grace_period_seconds)),
            },
        })
    }

    /// Decode from tagged-serialized bytes.
    #[js_export(factory)]
    pub fn from_bytes(
        #[expect(
            clippy::needless_pass_by_value,
            reason = "napi passes exported arguments by value"
        )]
        bytes: JsBytes,
    ) -> Result<Self> {
        Ok(Self {
            inner: de::<RustDustParameters>(&bytes[..], "DustParameters.from_bytes")?,
        })
    }

    /// Encode to tagged-serialized bytes.
    #[js_export]
    pub fn bytes(&self) -> Result<JsBytes> {
        ser(&self.inner, "DustParameters.bytes")
    }

    #[js_export(getter)]
    pub fn night_dust_ratio(&self) -> String {
        self.inner.night_dust_ratio.to_string()
    }

    #[js_export(getter)]
    pub fn generation_decay_rate(&self) -> u32 {
        self.inner.generation_decay_rate
    }

    #[js_export(getter)]
    pub fn dust_grace_period_seconds(&self) -> i64 {
        i64::try_from(self.inner.dust_grace_period.as_seconds()).unwrap_or(i64::MAX)
    }
}
