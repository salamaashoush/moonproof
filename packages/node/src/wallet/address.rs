//! Bech32m address family — `MidnightBech32m`, `ShieldedAddress`,
//! `ShieldedCoinPublicKey`, `ShieldedEncryptionPublicKey`,
//! `ShieldedEncryptionSecretKey`, `UnshieldedAddress`, `DustAddress`.
//!
//! Mirrors `moonproof_wallet::address` and
//! `crates/sdk-ffi/src/wallet/address.rs`.

use moonproof_wallet::address::{
    DustAddress as RustDustAddress, MidnightBech32m as RustMidnightBech32m,
    ShieldedAddress as RustShieldedAddress, ShieldedCoinPublicKey as RustShieldedCoinPublicKey,
    ShieldedEncryptionPublicKey as RustShieldedEncryptionPublicKey,
    ShieldedEncryptionSecretKey as RustShieldedEncryptionSecretKey,
    UnshieldedAddress as RustUnshieldedAddress,
};
use napi::bindgen_prelude::*;
use napi_derive::napi;

use crate::wallet::abstractions::NetworkId;

// ============================================================================
// MidnightBech32m — generic Bech32m envelope used by every variant.
// ============================================================================

/// Generic Bech32m envelope. Wraps the type tag, network, and payload
/// data; encodes to / decodes from the canonical Bech32m string form.
#[napi]
pub struct MidnightBech32m {
    inner: RustMidnightBech32m,
}

#[napi]
impl MidnightBech32m {
    /// Construct from raw `(type_tag, network, data)`.
    #[napi(factory)]
    pub fn new(
        #[expect(
            clippy::needless_pass_by_value,
            reason = "napi passes exported arguments by value"
        )]
        type_tag: String,
        network: NetworkId,
        #[expect(
            clippy::needless_pass_by_value,
            reason = "napi passes exported arguments by value"
        )]
        data: Buffer,
    ) -> Result<Self> {
        let inner = RustMidnightBech32m::new(&type_tag, network.into(), data.to_vec())
            .map_err(|e| Error::from_reason(e.to_string()))?;
        Ok(Self { inner })
    }

    /// Parse from a Bech32m-encoded string.
    #[napi(factory)]
    pub fn parse(
        #[expect(
            clippy::needless_pass_by_value,
            reason = "napi passes exported arguments by value"
        )]
        encoded: String,
    ) -> Result<Self> {
        let inner =
            RustMidnightBech32m::parse(&encoded).map_err(|e| Error::from_reason(e.to_string()))?;
        Ok(Self { inner })
    }

    /// Encode to the canonical Bech32m string form.
    #[napi]
    pub fn encode(&self) -> Result<String> {
        self.inner
            .to_string()
            .map_err(|e| Error::from_reason(e.to_string()))
    }

    #[napi(getter)]
    pub fn type_tag(&self) -> String {
        self.inner.type_tag.clone()
    }

    #[napi(getter)]
    pub fn network(&self) -> NetworkId {
        self.inner.network.clone().into()
    }

    #[napi(getter)]
    pub fn data(&self) -> Buffer {
        Buffer::from(self.inner.data.clone())
    }
}

// ============================================================================
// ShieldedCoinPublicKey
// ============================================================================

#[napi]
pub struct ShieldedCoinPublicKey {
    pub(crate) inner: RustShieldedCoinPublicKey,
}

#[napi]
impl ShieldedCoinPublicKey {
    #[napi(factory)]
    pub fn from_bytes(
        #[expect(
            clippy::needless_pass_by_value,
            reason = "napi passes exported arguments by value"
        )]
        bytes: Buffer,
    ) -> Result<Self> {
        Ok(Self {
            inner: RustShieldedCoinPublicKey::from_bytes(&bytes[..])
                .map_err(|e| Error::from_reason(e.to_string()))?,
        })
    }

    #[napi(factory)]
    pub fn from_hex(
        #[expect(
            clippy::needless_pass_by_value,
            reason = "napi passes exported arguments by value"
        )]
        s: String,
    ) -> Result<Self> {
        Ok(Self {
            inner: RustShieldedCoinPublicKey::from_hex(&s)
                .map_err(|e| Error::from_reason(e.to_string()))?,
        })
    }

    /// Parse from a Bech32m `mn_shield-cpk_…` string.
    #[napi(factory)]
    pub fn parse_bech32m(
        #[expect(
            clippy::needless_pass_by_value,
            reason = "napi passes exported arguments by value"
        )]
        encoded: String,
    ) -> Result<Self> {
        let bech =
            RustMidnightBech32m::parse(&encoded).map_err(|e| Error::from_reason(e.to_string()))?;
        Ok(Self {
            inner: RustShieldedCoinPublicKey::decode(&bech)
                .map_err(|e| Error::from_reason(e.to_string()))?,
        })
    }

    #[napi]
    pub fn bytes(&self) -> Buffer {
        Buffer::from(self.inner.0.to_vec())
    }

    #[napi]
    pub fn to_hex(&self) -> String {
        self.inner.to_hex()
    }

    #[napi]
    pub fn encode(&self, network: NetworkId) -> Result<String> {
        self.inner
            .encode(&network.into())
            .and_then(|b| b.to_string())
            .map_err(|e| Error::from_reason(e.to_string()))
    }
}

// ============================================================================
// ShieldedEncryptionPublicKey
// ============================================================================

#[napi]
pub struct ShieldedEncryptionPublicKey {
    pub(crate) inner: RustShieldedEncryptionPublicKey,
}

#[napi]
impl ShieldedEncryptionPublicKey {
    #[napi(factory)]
    pub fn from_bytes(
        #[expect(
            clippy::needless_pass_by_value,
            reason = "napi passes exported arguments by value"
        )]
        bytes: Buffer,
    ) -> Result<Self> {
        Ok(Self {
            inner: RustShieldedEncryptionPublicKey::from_bytes(&bytes[..])
                .map_err(|e| Error::from_reason(e.to_string()))?,
        })
    }

    #[napi(factory)]
    pub fn from_hex(
        #[expect(
            clippy::needless_pass_by_value,
            reason = "napi passes exported arguments by value"
        )]
        s: String,
    ) -> Result<Self> {
        Ok(Self {
            inner: RustShieldedEncryptionPublicKey::from_hex(&s)
                .map_err(|e| Error::from_reason(e.to_string()))?,
        })
    }

    /// Parse from a Bech32m `mn_shield-epk_…` string.
    #[napi(factory)]
    pub fn parse_bech32m(
        #[expect(
            clippy::needless_pass_by_value,
            reason = "napi passes exported arguments by value"
        )]
        encoded: String,
    ) -> Result<Self> {
        let bech =
            RustMidnightBech32m::parse(&encoded).map_err(|e| Error::from_reason(e.to_string()))?;
        Ok(Self {
            inner: RustShieldedEncryptionPublicKey::decode(&bech)
                .map_err(|e| Error::from_reason(e.to_string()))?,
        })
    }

    #[napi]
    pub fn bytes(&self) -> Buffer {
        Buffer::from(self.inner.0.to_vec())
    }

    #[napi]
    pub fn to_hex(&self) -> String {
        self.inner.to_hex()
    }

    #[napi]
    pub fn encode(&self, network: NetworkId) -> Result<String> {
        self.inner
            .encode(&network.into())
            .and_then(|b| b.to_string())
            .map_err(|e| Error::from_reason(e.to_string()))
    }
}

// ============================================================================
// ShieldedEncryptionSecretKey
// ============================================================================

#[napi]
pub struct ShieldedEncryptionSecretKey {
    pub(crate) inner: RustShieldedEncryptionSecretKey,
}

#[napi]
impl ShieldedEncryptionSecretKey {
    #[napi(factory)]
    pub fn from_bytes(
        #[expect(
            clippy::needless_pass_by_value,
            reason = "napi passes exported arguments by value"
        )]
        bytes: Buffer,
    ) -> Result<Self> {
        Ok(Self {
            inner: RustShieldedEncryptionSecretKey::from_bytes(&bytes[..])
                .map_err(|e| Error::from_reason(e.to_string()))?,
        })
    }

    /// Parse from a Bech32m `mn_shield-esk_…` string.
    #[napi(factory)]
    pub fn parse_bech32m(
        #[expect(
            clippy::needless_pass_by_value,
            reason = "napi passes exported arguments by value"
        )]
        encoded: String,
    ) -> Result<Self> {
        Ok(Self {
            inner: RustShieldedEncryptionSecretKey::parse(&encoded)
                .map_err(|e| Error::from_reason(e.to_string()))?,
        })
    }

    #[napi]
    pub fn bytes(&self) -> Buffer {
        Buffer::from(self.inner.0.to_vec())
    }

    #[napi]
    pub fn to_hex(&self) -> String {
        hex::encode(self.inner.0)
    }

    #[napi]
    pub fn encode(&self, network: NetworkId) -> Result<String> {
        self.inner
            .encode(&network.into())
            .and_then(|b| b.to_string())
            .map_err(|e| Error::from_reason(e.to_string()))
    }
}

// ============================================================================
// ShieldedAddress
// ============================================================================

#[napi]
pub struct ShieldedAddress {
    pub(crate) inner: RustShieldedAddress,
}

#[napi]
impl ShieldedAddress {
    /// Construct from a coin/encryption public-key pair.
    #[napi(factory)]
    pub fn from_keys(
        coin_public_key: &ShieldedCoinPublicKey,
        encryption_public_key: &ShieldedEncryptionPublicKey,
    ) -> Self {
        Self {
            inner: RustShieldedAddress::new(
                coin_public_key.inner.clone(),
                encryption_public_key.inner.clone(),
            ),
        }
    }

    /// Parse from a Bech32m `mn_shield-addr_…` string.
    #[napi(factory)]
    pub fn parse(
        #[expect(
            clippy::needless_pass_by_value,
            reason = "napi passes exported arguments by value"
        )]
        encoded: String,
    ) -> Result<Self> {
        Ok(Self {
            inner: RustShieldedAddress::parse(&encoded)
                .map_err(|e| Error::from_reason(e.to_string()))?,
        })
    }

    /// Encode to the canonical Bech32m string form.
    #[napi]
    pub fn encode(&self, network: NetworkId) -> Result<String> {
        self.inner
            .encode(&network.into())
            .and_then(|b| b.to_string())
            .map_err(|e| Error::from_reason(e.to_string()))
    }

    /// Coin public key component.
    #[napi]
    pub fn coin_public_key(&self) -> Buffer {
        Buffer::from(self.inner.coin_public_key.0.to_vec())
    }

    /// Encryption public key component.
    #[napi]
    pub fn encryption_public_key(&self) -> Buffer {
        Buffer::from(self.inner.encryption_public_key.0.to_vec())
    }
}

// ============================================================================
// UnshieldedAddress
// ============================================================================

#[napi]
pub struct UnshieldedAddress {
    pub(crate) inner: RustUnshieldedAddress,
}

#[napi]
impl UnshieldedAddress {
    /// Construct from raw 32-byte owner-bytes payload.
    #[napi(factory)]
    pub fn from_bytes(
        #[expect(
            clippy::needless_pass_by_value,
            reason = "napi passes exported arguments by value"
        )]
        bytes: Buffer,
    ) -> Result<Self> {
        Ok(Self {
            inner: RustUnshieldedAddress::from_bytes(&bytes[..])
                .map_err(|e| Error::from_reason(e.to_string()))?,
        })
    }

    /// Construct from a hex-encoded payload.
    #[napi(factory)]
    pub fn from_hex(
        #[expect(
            clippy::needless_pass_by_value,
            reason = "napi passes exported arguments by value"
        )]
        s: String,
    ) -> Result<Self> {
        Ok(Self {
            inner: RustUnshieldedAddress::from_hex(&s)
                .map_err(|e| Error::from_reason(e.to_string()))?,
        })
    }

    /// Parse from a Bech32m `mn_addr_…` string.
    #[napi(factory)]
    pub fn parse(
        #[expect(
            clippy::needless_pass_by_value,
            reason = "napi passes exported arguments by value"
        )]
        encoded: String,
    ) -> Result<Self> {
        Ok(Self {
            inner: RustUnshieldedAddress::parse(&encoded)
                .map_err(|e| Error::from_reason(e.to_string()))?,
        })
    }

    /// Encode to the canonical Bech32m string form.
    #[napi]
    pub fn encode(&self, network: NetworkId) -> Result<String> {
        self.inner
            .encode(&network.into())
            .and_then(|b| b.to_string())
            .map_err(|e| Error::from_reason(e.to_string()))
    }

    /// Raw 32-byte payload.
    #[napi]
    pub fn bytes(&self) -> Buffer {
        Buffer::from(self.inner.0.to_vec())
    }

    /// Hex-encoded payload.
    #[napi]
    pub fn to_hex(&self) -> String {
        self.inner.to_hex()
    }
}

// ============================================================================
// DustAddress
// ============================================================================

#[napi]
pub struct DustAddress {
    pub(crate) inner: RustDustAddress,
}

#[napi]
impl DustAddress {
    /// Construct from a SCALE-compact-encoded byte stream (the
    /// canonical on-wire form within the Bech32m data segment).
    #[napi(factory)]
    pub fn from_serialized(
        #[expect(
            clippy::needless_pass_by_value,
            reason = "napi passes exported arguments by value"
        )]
        bytes: Buffer,
    ) -> Result<Self> {
        Ok(Self {
            inner: RustDustAddress::deserialize(&bytes[..])
                .map_err(|e| Error::from_reason(e.to_string()))?,
        })
    }

    /// Parse from a Bech32m `mn_dust_…` string.
    #[napi(factory)]
    pub fn parse(
        #[expect(
            clippy::needless_pass_by_value,
            reason = "napi passes exported arguments by value"
        )]
        encoded: String,
    ) -> Result<Self> {
        Ok(Self {
            inner: RustDustAddress::parse(&encoded)
                .map_err(|e| Error::from_reason(e.to_string()))?,
        })
    }

    /// Encode to the canonical Bech32m string form.
    #[napi]
    pub fn encode(&self, network: NetworkId) -> Result<String> {
        self.inner
            .encode(&network.into())
            .and_then(|b| b.to_string())
            .map_err(|e| Error::from_reason(e.to_string()))
    }

    /// SCALE-compact-encoded byte form.
    #[napi]
    pub fn serialize(&self) -> Buffer {
        Buffer::from(self.inner.serialize())
    }

    /// Decimal-string representation of the underlying big-integer
    /// data field (BLS12-381 scalar).
    #[napi]
    pub fn to_decimal(&self) -> String {
        self.inner.data.to_string()
    }
}
