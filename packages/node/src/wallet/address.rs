//! Bech32m address family — `MidnightBech32m`, `ShieldedAddress`,
//! `ShieldedCoinPublicKey`, `ShieldedEncryptionPublicKey`,
//! `ShieldedEncryptionSecretKey`, `UnshieldedAddress`, `DustAddress`.
//!
//! Mirrors `moonproof_wallet::address` and
//! `crates/sdk-ffi/src/wallet/address.rs`.

use moonproof_macros::js_export;
use moonproof_wallet::address::{
    DustAddress as RustDustAddress, MidnightBech32m as RustMidnightBech32m,
    ShieldedAddress as RustShieldedAddress, ShieldedCoinPublicKey as RustShieldedCoinPublicKey,
    ShieldedEncryptionPublicKey as RustShieldedEncryptionPublicKey,
    ShieldedEncryptionSecretKey as RustShieldedEncryptionSecretKey,
    UnshieldedAddress as RustUnshieldedAddress,
};

use crate::js::{JsBytes, Result, err};
use crate::wallet::abstractions::NetworkId;

// ============================================================================
// MidnightBech32m — generic Bech32m envelope used by every variant.
// ============================================================================

/// Generic Bech32m envelope. Wraps the type tag, network, and payload
/// data; encodes to / decodes from the canonical Bech32m string form.
#[js_export]
pub struct MidnightBech32m {
    inner: RustMidnightBech32m,
}

#[js_export]
impl MidnightBech32m {
    /// Construct from raw `(type_tag, network, data)`.
    #[js_export(factory)]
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
        data: JsBytes,
    ) -> Result<Self> {
        let inner =
            RustMidnightBech32m::new(&type_tag, network.into(), data.to_vec()).map_err(err)?;
        Ok(Self { inner })
    }

    /// Parse from a Bech32m-encoded string.
    #[js_export(factory)]
    pub fn parse(
        #[expect(
            clippy::needless_pass_by_value,
            reason = "napi passes exported arguments by value"
        )]
        encoded: String,
    ) -> Result<Self> {
        let inner = RustMidnightBech32m::parse(&encoded).map_err(err)?;
        Ok(Self { inner })
    }

    /// Encode to the canonical Bech32m string form.
    #[js_export]
    pub fn encode(&self) -> Result<String> {
        self.inner.to_string().map_err(err)
    }

    #[js_export(getter)]
    pub fn type_tag(&self) -> String {
        self.inner.type_tag.clone()
    }

    #[js_export(getter)]
    pub fn network(&self) -> NetworkId {
        self.inner.network.clone().into()
    }

    #[js_export(getter)]
    pub fn data(&self) -> JsBytes {
        JsBytes::from(self.inner.data.clone())
    }
}

// ============================================================================
// ShieldedCoinPublicKey
// ============================================================================

#[js_export]
pub struct ShieldedCoinPublicKey {
    pub(crate) inner: RustShieldedCoinPublicKey,
}

#[js_export]
impl ShieldedCoinPublicKey {
    #[js_export(factory)]
    pub fn from_bytes(
        #[expect(
            clippy::needless_pass_by_value,
            reason = "napi passes exported arguments by value"
        )]
        bytes: JsBytes,
    ) -> Result<Self> {
        Ok(Self {
            inner: RustShieldedCoinPublicKey::from_bytes(&bytes[..]).map_err(err)?,
        })
    }

    #[js_export(factory)]
    pub fn from_hex(
        #[expect(
            clippy::needless_pass_by_value,
            reason = "napi passes exported arguments by value"
        )]
        s: String,
    ) -> Result<Self> {
        Ok(Self {
            inner: RustShieldedCoinPublicKey::from_hex(&s).map_err(err)?,
        })
    }

    /// Parse from a Bech32m `mn_shield-cpk_…` string.
    #[js_export(factory)]
    pub fn parse_bech32m(
        #[expect(
            clippy::needless_pass_by_value,
            reason = "napi passes exported arguments by value"
        )]
        encoded: String,
    ) -> Result<Self> {
        let bech = RustMidnightBech32m::parse(&encoded).map_err(err)?;
        Ok(Self {
            inner: RustShieldedCoinPublicKey::decode(&bech).map_err(err)?,
        })
    }

    #[js_export]
    pub fn bytes(&self) -> JsBytes {
        JsBytes::from(self.inner.0.to_vec())
    }

    #[js_export]
    pub fn to_hex(&self) -> String {
        self.inner.to_hex()
    }

    #[js_export]
    pub fn encode(&self, network: NetworkId) -> Result<String> {
        self.inner
            .encode(&network.into())
            .and_then(|b| b.to_string())
            .map_err(err)
    }
}

// ============================================================================
// ShieldedEncryptionPublicKey
// ============================================================================

#[js_export]
pub struct ShieldedEncryptionPublicKey {
    pub(crate) inner: RustShieldedEncryptionPublicKey,
}

#[js_export]
impl ShieldedEncryptionPublicKey {
    #[js_export(factory)]
    pub fn from_bytes(
        #[expect(
            clippy::needless_pass_by_value,
            reason = "napi passes exported arguments by value"
        )]
        bytes: JsBytes,
    ) -> Result<Self> {
        Ok(Self {
            inner: RustShieldedEncryptionPublicKey::from_bytes(&bytes[..]).map_err(err)?,
        })
    }

    #[js_export(factory)]
    pub fn from_hex(
        #[expect(
            clippy::needless_pass_by_value,
            reason = "napi passes exported arguments by value"
        )]
        s: String,
    ) -> Result<Self> {
        Ok(Self {
            inner: RustShieldedEncryptionPublicKey::from_hex(&s).map_err(err)?,
        })
    }

    /// Parse from a Bech32m `mn_shield-epk_…` string.
    #[js_export(factory)]
    pub fn parse_bech32m(
        #[expect(
            clippy::needless_pass_by_value,
            reason = "napi passes exported arguments by value"
        )]
        encoded: String,
    ) -> Result<Self> {
        let bech = RustMidnightBech32m::parse(&encoded).map_err(err)?;
        Ok(Self {
            inner: RustShieldedEncryptionPublicKey::decode(&bech).map_err(err)?,
        })
    }

    #[js_export]
    pub fn bytes(&self) -> JsBytes {
        JsBytes::from(self.inner.0.to_vec())
    }

    #[js_export]
    pub fn to_hex(&self) -> String {
        self.inner.to_hex()
    }

    #[js_export]
    pub fn encode(&self, network: NetworkId) -> Result<String> {
        self.inner
            .encode(&network.into())
            .and_then(|b| b.to_string())
            .map_err(err)
    }
}

// ============================================================================
// ShieldedEncryptionSecretKey
// ============================================================================

#[js_export]
pub struct ShieldedEncryptionSecretKey {
    pub(crate) inner: RustShieldedEncryptionSecretKey,
}

#[js_export]
impl ShieldedEncryptionSecretKey {
    #[js_export(factory)]
    pub fn from_bytes(
        #[expect(
            clippy::needless_pass_by_value,
            reason = "napi passes exported arguments by value"
        )]
        bytes: JsBytes,
    ) -> Result<Self> {
        Ok(Self {
            inner: RustShieldedEncryptionSecretKey::from_bytes(&bytes[..]).map_err(err)?,
        })
    }

    /// Parse from a Bech32m `mn_shield-esk_…` string.
    #[js_export(factory)]
    pub fn parse_bech32m(
        #[expect(
            clippy::needless_pass_by_value,
            reason = "napi passes exported arguments by value"
        )]
        encoded: String,
    ) -> Result<Self> {
        Ok(Self {
            inner: RustShieldedEncryptionSecretKey::parse(&encoded).map_err(err)?,
        })
    }

    #[js_export]
    pub fn bytes(&self) -> JsBytes {
        JsBytes::from(self.inner.0.to_vec())
    }

    #[js_export]
    pub fn to_hex(&self) -> String {
        hex::encode(self.inner.0)
    }

    #[js_export]
    pub fn encode(&self, network: NetworkId) -> Result<String> {
        self.inner
            .encode(&network.into())
            .and_then(|b| b.to_string())
            .map_err(err)
    }
}

// ============================================================================
// ShieldedAddress
// ============================================================================

#[js_export]
pub struct ShieldedAddress {
    pub(crate) inner: RustShieldedAddress,
}

#[js_export]
impl ShieldedAddress {
    /// Construct from a coin/encryption public-key pair.
    #[js_export(factory)]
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
    #[js_export(factory)]
    pub fn parse(
        #[expect(
            clippy::needless_pass_by_value,
            reason = "napi passes exported arguments by value"
        )]
        encoded: String,
    ) -> Result<Self> {
        Ok(Self {
            inner: RustShieldedAddress::parse(&encoded).map_err(err)?,
        })
    }

    /// Encode to the canonical Bech32m string form.
    #[js_export]
    pub fn encode(&self, network: NetworkId) -> Result<String> {
        self.inner
            .encode(&network.into())
            .and_then(|b| b.to_string())
            .map_err(err)
    }

    /// Coin public key component.
    #[js_export]
    pub fn coin_public_key(&self) -> JsBytes {
        JsBytes::from(self.inner.coin_public_key.0.to_vec())
    }

    /// Encryption public key component.
    #[js_export]
    pub fn encryption_public_key(&self) -> JsBytes {
        JsBytes::from(self.inner.encryption_public_key.0.to_vec())
    }
}

// ============================================================================
// UnshieldedAddress
// ============================================================================

#[js_export]
pub struct UnshieldedAddress {
    pub(crate) inner: RustUnshieldedAddress,
}

#[js_export]
impl UnshieldedAddress {
    /// Construct from raw 32-byte owner-bytes payload.
    #[js_export(factory)]
    pub fn from_bytes(
        #[expect(
            clippy::needless_pass_by_value,
            reason = "napi passes exported arguments by value"
        )]
        bytes: JsBytes,
    ) -> Result<Self> {
        Ok(Self {
            inner: RustUnshieldedAddress::from_bytes(&bytes[..]).map_err(err)?,
        })
    }

    /// Construct from a hex-encoded payload.
    #[js_export(factory)]
    pub fn from_hex(
        #[expect(
            clippy::needless_pass_by_value,
            reason = "napi passes exported arguments by value"
        )]
        s: String,
    ) -> Result<Self> {
        Ok(Self {
            inner: RustUnshieldedAddress::from_hex(&s).map_err(err)?,
        })
    }

    /// Parse from a Bech32m `mn_addr_…` string.
    #[js_export(factory)]
    pub fn parse(
        #[expect(
            clippy::needless_pass_by_value,
            reason = "napi passes exported arguments by value"
        )]
        encoded: String,
    ) -> Result<Self> {
        Ok(Self {
            inner: RustUnshieldedAddress::parse(&encoded).map_err(err)?,
        })
    }

    /// Encode to the canonical Bech32m string form.
    #[js_export]
    pub fn encode(&self, network: NetworkId) -> Result<String> {
        self.inner
            .encode(&network.into())
            .and_then(|b| b.to_string())
            .map_err(err)
    }

    /// Raw 32-byte payload.
    #[js_export]
    pub fn bytes(&self) -> JsBytes {
        JsBytes::from(self.inner.0.to_vec())
    }

    /// Hex-encoded payload.
    #[js_export]
    pub fn to_hex(&self) -> String {
        self.inner.to_hex()
    }
}

// ============================================================================
// DustAddress
// ============================================================================

#[js_export]
pub struct DustAddress {
    pub(crate) inner: RustDustAddress,
}

#[js_export]
impl DustAddress {
    /// Construct from a SCALE-compact-encoded byte stream (the
    /// canonical on-wire form within the Bech32m data segment).
    #[js_export(factory)]
    pub fn from_serialized(
        #[expect(
            clippy::needless_pass_by_value,
            reason = "napi passes exported arguments by value"
        )]
        bytes: JsBytes,
    ) -> Result<Self> {
        Ok(Self {
            inner: RustDustAddress::deserialize(&bytes[..]).map_err(err)?,
        })
    }

    /// Parse from a Bech32m `mn_dust_…` string.
    #[js_export(factory)]
    pub fn parse(
        #[expect(
            clippy::needless_pass_by_value,
            reason = "napi passes exported arguments by value"
        )]
        encoded: String,
    ) -> Result<Self> {
        Ok(Self {
            inner: RustDustAddress::parse(&encoded).map_err(err)?,
        })
    }

    /// Encode to the canonical Bech32m string form.
    #[js_export]
    pub fn encode(&self, network: NetworkId) -> Result<String> {
        self.inner
            .encode(&network.into())
            .and_then(|b| b.to_string())
            .map_err(err)
    }

    /// SCALE-compact-encoded byte form.
    #[js_export]
    pub fn serialize(&self) -> JsBytes {
        JsBytes::from(self.inner.serialize())
    }

    /// Decimal-string representation of the underlying big-integer
    /// data field (BLS12-381 scalar).
    #[js_export]
    pub fn to_decimal(&self) -> String {
        self.inner.data.to_string()
    }
}
