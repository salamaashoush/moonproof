//! Midnight ledger secret/public-key wrappers — `ZswapSecretKeys`,
//! `DustSecretKey`, `DustPublicKey`, `DustParameters`.
//!
//! Mirrors `crates/sdk-ffi/src/wallet/midnight_keys.rs`. Storage-
//! bound types ride as tagged-serialize bytes via NAPI `Buffer`s.

use moonproof_ledger::base_crypto::time::Duration as RustDuration;
use moonproof_ledger::ledger::dust::{
    DustParameters as RustDustParameters, DustPublicKey as RustDustPublicKey,
    DustSecretKey as RustDustSecretKey,
};
use moonproof_ledger::serialize::{tagged_deserialize, tagged_serialize, Serializable, Tagged};
use moonproof_ledger::zswap::keys::{SecretKeys as RustZswapSecretKeys, Seed as RustZswapSeed};
use napi::bindgen_prelude::*;
use napi_derive::napi;

fn ser<T: Serializable + Tagged>(value: &T, context: &'static str) -> Result<Buffer> {
    let mut buf = Vec::with_capacity(256);
    tagged_serialize(value, &mut buf).map_err(|e| Error::from_reason(format!("{context}: {e}")))?;
    Ok(Buffer::from(buf))
}

fn de<T: moonproof_ledger::serialize::Deserializable + Tagged>(
    bytes: &[u8],
    context: &'static str,
) -> Result<T> {
    tagged_deserialize::<T>(&mut std::io::Cursor::new(bytes))
        .map_err(|e| Error::from_reason(format!("{context}: {e}")))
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
#[napi]
pub struct ZswapSecretKeys {
    pub(crate) inner: RustZswapSecretKeys,
}

#[napi]
impl ZswapSecretKeys {
    /// Derive both coin + encryption secret keys from a 32-byte seed.
    #[napi(factory)]
    pub fn from_seed(
        #[expect(
            clippy::needless_pass_by_value,
            reason = "napi passes exported arguments by value"
        )]
        seed: Buffer,
    ) -> Result<Self> {
        let arr = <[u8; 32]>::try_from(&seed[..]).map_err(|_| {
            Error::from_reason(format!("expected 32-byte seed, got {}", seed.len()))
        })?;
        Ok(Self {
            inner: RustZswapSecretKeys::from(RustZswapSeed::from(arr)),
        })
    }
}

// ============================================================================
// DustSecretKey
// ============================================================================

/// Dust wallet secret key. Derive from a 32-byte seed.
#[napi]
pub struct DustSecretKey {
    pub(crate) inner: RustDustSecretKey,
}

#[napi]
impl DustSecretKey {
    /// Derive a dust secret key from a 32-byte seed (mirrors
    /// `DustSecretKey::derive_secret_key`).
    #[napi(factory)]
    pub fn derive(
        #[expect(
            clippy::needless_pass_by_value,
            reason = "napi passes exported arguments by value"
        )]
        seed: Buffer,
    ) -> Result<Self> {
        let arr = <[u8; 32]>::try_from(&seed[..]).map_err(|_| {
            Error::from_reason(format!("expected 32-byte seed, got {}", seed.len()))
        })?;
        Ok(Self {
            inner: RustDustSecretKey::derive_secret_key(&arr),
        })
    }

    /// The corresponding dust public key.
    #[napi]
    pub fn public_key(&self) -> DustPublicKey {
        DustPublicKey {
            inner: RustDustPublicKey::from(self.inner.clone()),
        }
    }
}

// ============================================================================
// DustPublicKey
// ============================================================================

#[napi]
pub struct DustPublicKey {
    pub(crate) inner: RustDustPublicKey,
}

#[napi]
impl DustPublicKey {
    /// Decode from a tagged-serialized `DustPublicKey` byte stream.
    #[napi(factory)]
    pub fn from_bytes(
        #[expect(
            clippy::needless_pass_by_value,
            reason = "napi passes exported arguments by value"
        )]
        bytes: Buffer,
    ) -> Result<Self> {
        Ok(Self {
            inner: de::<RustDustPublicKey>(&bytes[..], "DustPublicKey.from_bytes")?,
        })
    }

    /// Encode to a tagged-serialized `DustPublicKey` byte stream.
    #[napi]
    pub fn bytes(&self) -> Result<Buffer> {
        ser(&self.inner, "DustPublicKey.bytes")
    }
}

// ============================================================================
// DustParameters
// ============================================================================

/// Per-network dust parameters used to construct a fresh
/// `DustState` before any chain events are applied. In production
/// these come from the indexer's `block(None).ledger_parameters`.
#[napi]
pub struct DustParameters {
    pub(crate) inner: RustDustParameters,
}

#[napi]
impl DustParameters {
    /// Build dust parameters from primitives matching the on-chain
    /// shape. `night_dust_ratio` is a decimal-string `u64` because
    /// NAPI-RS doesn't surface u64 natively across every host —
    /// JS consumers `BigInt(s)` it on the way out.
    #[napi(factory)]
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
            .map_err(|e| Error::from_reason(format!("DustParameters.night_dust_ratio: {e}")))?;
        Ok(Self {
            inner: RustDustParameters {
                night_dust_ratio: value,
                generation_decay_rate,
                dust_grace_period: RustDuration::from_secs(i128::from(dust_grace_period_seconds)),
            },
        })
    }

    /// Decode from tagged-serialized bytes.
    #[napi(factory)]
    pub fn from_bytes(
        #[expect(
            clippy::needless_pass_by_value,
            reason = "napi passes exported arguments by value"
        )]
        bytes: Buffer,
    ) -> Result<Self> {
        Ok(Self {
            inner: de::<RustDustParameters>(&bytes[..], "DustParameters.from_bytes")?,
        })
    }

    /// Encode to tagged-serialized bytes.
    #[napi]
    pub fn bytes(&self) -> Result<Buffer> {
        ser(&self.inner, "DustParameters.bytes")
    }

    #[napi(getter)]
    pub fn night_dust_ratio(&self) -> String {
        self.inner.night_dust_ratio.to_string()
    }

    #[napi(getter)]
    pub fn generation_decay_rate(&self) -> u32 {
        self.inner.generation_decay_rate
    }

    #[napi(getter)]
    pub fn dust_grace_period_seconds(&self) -> i64 {
        i64::try_from(self.inner.dust_grace_period.as_seconds()).unwrap_or(i64::MAX)
    }
}
