//! Bech32m-encoded address types — `MidnightBech32m`, the shielded
//! family (`ShieldedCoinPublicKey`, `ShieldedEncryptionPublicKey`,
//! `ShieldedEncryptionSecretKey`, `ShieldedAddress`),
//! `UnshieldedAddress`, `DustAddress`. All carry their raw bytes plus
//! `encode`/`decode`/`parse` against `MidnightBech32m`.

use std::sync::Arc;

use moonproof_wallet::address::{
    bls_scalar_modulus, DustAddress as RustDustAddress, MidnightBech32m as RustMidnightBech32m,
    ShieldedAddress as RustShieldedAddress, ShieldedCoinPublicKey as RustShieldedCoinPublicKey,
    ShieldedEncryptionPublicKey as RustShieldedEncryptionPublicKey,
    ShieldedEncryptionSecretKey as RustShieldedEncryptionSecretKey,
    UnshieldedAddress as RustUnshieldedAddress,
};
use moonproof_wallet::NetworkId as RustNetworkId;
use num_bigint::BigUint;
use num_traits::Num;

use crate::error::WalletError;
use crate::wallet::abstractions::NetworkId;

/// BLS12-381 scalar modulus as a decimal string. Used to bound
/// dust-address payloads.
#[uniffi::export]
#[must_use]
pub fn bls_scalar_modulus_decimal() -> String {
    bls_scalar_modulus().to_str_radix(10)
}

#[derive(uniffi::Object)]
pub struct MidnightBech32m {
    pub(crate) inner: RustMidnightBech32m,
}

#[uniffi::export]
impl MidnightBech32m {
    #[uniffi::constructor]
    pub fn new(
        type_tag: String,
        network: NetworkId,
        data: Vec<u8>,
    ) -> Result<Arc<Self>, WalletError> {
        let inner =
            RustMidnightBech32m::new(type_tag, network.into(), data).map_err(WalletError::from)?;
        Ok(Arc::new(Self { inner }))
    }

    /// Decode any Midnight-style Bech32m string. Use the getters to
    /// inspect the parsed `type_tag`, network, and payload bytes.
    #[uniffi::constructor]
    pub fn from_string(
        #[expect(
            clippy::needless_pass_by_value,
            reason = "UniFFI passes exported arguments by value"
        )]
        encoded: String,
    ) -> Result<Arc<Self>, WalletError> {
        let inner = RustMidnightBech32m::parse(&encoded).map_err(WalletError::from)?;
        Ok(Arc::new(Self { inner }))
    }

    pub fn encode(&self) -> Result<String, WalletError> {
        self.inner.to_string().map_err(WalletError::from)
    }

    pub fn type_tag(&self) -> String {
        self.inner.type_tag.clone()
    }

    pub fn network(&self) -> NetworkId {
        self.inner.network.clone().into()
    }

    pub fn data(&self) -> Vec<u8> {
        self.inner.data.clone()
    }
}

// ---------------------------------------------------------------------------
// ShieldedCoinPublicKey
// ---------------------------------------------------------------------------

#[derive(uniffi::Object)]
pub struct ShieldedCoinPublicKey {
    inner: RustShieldedCoinPublicKey,
}

#[uniffi::export]
impl ShieldedCoinPublicKey {
    #[uniffi::constructor]
    pub fn from_bytes(
        #[expect(
            clippy::needless_pass_by_value,
            reason = "UniFFI passes exported arguments by value"
        )]
        plaintext: Vec<u8>,
    ) -> Result<Arc<Self>, WalletError> {
        Ok(Arc::new(Self {
            inner: RustShieldedCoinPublicKey::from_bytes(&plaintext).map_err(WalletError::from)?,
        }))
    }

    #[uniffi::constructor]
    pub fn from_hex(
        #[expect(
            clippy::needless_pass_by_value,
            reason = "UniFFI passes exported arguments by value"
        )]
        hex_str: String,
    ) -> Result<Arc<Self>, WalletError> {
        Ok(Arc::new(Self {
            inner: RustShieldedCoinPublicKey::from_hex(&hex_str).map_err(WalletError::from)?,
        }))
    }

    #[uniffi::constructor]
    pub fn parse(
        #[expect(
            clippy::needless_pass_by_value,
            reason = "UniFFI passes exported arguments by value"
        )]
        encoded: String,
    ) -> Result<Arc<Self>, WalletError> {
        let bech = RustMidnightBech32m::parse(&encoded).map_err(WalletError::from)?;
        Ok(Arc::new(Self {
            inner: RustShieldedCoinPublicKey::decode(&bech).map_err(WalletError::from)?,
        }))
    }

    pub fn as_bytes(&self) -> Vec<u8> {
        self.inner.0.to_vec()
    }

    pub fn to_hex(&self) -> String {
        self.inner.to_hex()
    }

    pub fn encode(&self, network: NetworkId) -> Result<Arc<MidnightBech32m>, WalletError> {
        let bech = self
            .inner
            .encode(&RustNetworkId::from(network))
            .map_err(WalletError::from)?;
        Ok(Arc::new(MidnightBech32m { inner: bech }))
    }
}

// ---------------------------------------------------------------------------
// ShieldedEncryptionPublicKey
// ---------------------------------------------------------------------------

#[derive(uniffi::Object)]
pub struct ShieldedEncryptionPublicKey {
    inner: RustShieldedEncryptionPublicKey,
}

#[uniffi::export]
impl ShieldedEncryptionPublicKey {
    #[uniffi::constructor]
    pub fn from_bytes(
        #[expect(
            clippy::needless_pass_by_value,
            reason = "UniFFI passes exported arguments by value"
        )]
        plaintext: Vec<u8>,
    ) -> Result<Arc<Self>, WalletError> {
        Ok(Arc::new(Self {
            inner: RustShieldedEncryptionPublicKey::from_bytes(&plaintext)
                .map_err(WalletError::from)?,
        }))
    }

    #[uniffi::constructor]
    pub fn from_hex(
        #[expect(
            clippy::needless_pass_by_value,
            reason = "UniFFI passes exported arguments by value"
        )]
        hex_str: String,
    ) -> Result<Arc<Self>, WalletError> {
        Ok(Arc::new(Self {
            inner: RustShieldedEncryptionPublicKey::from_hex(&hex_str)
                .map_err(WalletError::from)?,
        }))
    }

    pub fn as_bytes(&self) -> Vec<u8> {
        self.inner.0.to_vec()
    }

    pub fn to_hex(&self) -> String {
        self.inner.to_hex()
    }

    pub fn encode(&self, network: NetworkId) -> Result<Arc<MidnightBech32m>, WalletError> {
        let bech = self
            .inner
            .encode(&RustNetworkId::from(network))
            .map_err(WalletError::from)?;
        Ok(Arc::new(MidnightBech32m { inner: bech }))
    }
}

// ---------------------------------------------------------------------------
// ShieldedEncryptionSecretKey — opaque, zeroizes on drop.
// ---------------------------------------------------------------------------

#[derive(uniffi::Object)]
pub struct ShieldedEncryptionSecretKey {
    inner: RustShieldedEncryptionSecretKey,
}

#[uniffi::export]
impl ShieldedEncryptionSecretKey {
    #[uniffi::constructor]
    pub fn from_bytes(
        #[expect(
            clippy::needless_pass_by_value,
            reason = "UniFFI passes exported arguments by value"
        )]
        plaintext: Vec<u8>,
    ) -> Result<Arc<Self>, WalletError> {
        Ok(Arc::new(Self {
            inner: RustShieldedEncryptionSecretKey::from_bytes(&plaintext)
                .map_err(WalletError::from)?,
        }))
    }

    #[uniffi::constructor]
    pub fn parse(
        #[expect(
            clippy::needless_pass_by_value,
            reason = "UniFFI passes exported arguments by value"
        )]
        encoded: String,
    ) -> Result<Arc<Self>, WalletError> {
        Ok(Arc::new(Self {
            inner: RustShieldedEncryptionSecretKey::parse(&encoded).map_err(WalletError::from)?,
        }))
    }

    pub fn encode(&self, network: NetworkId) -> Result<Arc<MidnightBech32m>, WalletError> {
        let bech = self
            .inner
            .encode(&RustNetworkId::from(network))
            .map_err(WalletError::from)?;
        Ok(Arc::new(MidnightBech32m { inner: bech }))
    }
}

// ---------------------------------------------------------------------------
// ShieldedAddress
// ---------------------------------------------------------------------------

#[derive(uniffi::Object)]
pub struct ShieldedAddress {
    inner: RustShieldedAddress,
}

impl ShieldedAddress {
    /// Sibling-module helper: lift a Rust [`RustShieldedAddress`] into
    /// the FFI Object form. Used by [`crate::wallet::shielded`] when
    /// it returns the wallet's own address derived from a
    /// [`crate::wallet::shielded::ShieldedState`].
    pub(crate) fn from_rust(inner: RustShieldedAddress) -> Self {
        Self { inner }
    }

    /// Sibling-module helper: clone the inner Rust address. Cheap —
    /// the wrapped type is `Copy`/`Clone`.
    #[allow(clippy::wrong_self_convention)] // FFI converter named by convention
    pub(crate) fn into_rust(&self) -> RustShieldedAddress {
        self.inner.clone()
    }
}

#[uniffi::export]
impl ShieldedAddress {
    #[uniffi::constructor]
    pub fn new(
        #[expect(
            clippy::needless_pass_by_value,
            reason = "UniFFI passes exported arguments by value"
        )]
        coin_public_key: Arc<ShieldedCoinPublicKey>,
        #[expect(
            clippy::needless_pass_by_value,
            reason = "UniFFI passes exported arguments by value"
        )]
        encryption_public_key: Arc<ShieldedEncryptionPublicKey>,
    ) -> Arc<Self> {
        Arc::new(Self {
            inner: RustShieldedAddress::new(
                coin_public_key.inner.clone(),
                encryption_public_key.inner.clone(),
            ),
        })
    }

    #[uniffi::constructor]
    pub fn parse(
        #[expect(
            clippy::needless_pass_by_value,
            reason = "UniFFI passes exported arguments by value"
        )]
        encoded: String,
    ) -> Result<Arc<Self>, WalletError> {
        Ok(Arc::new(Self {
            inner: RustShieldedAddress::parse(&encoded).map_err(WalletError::from)?,
        }))
    }

    pub fn coin_public_key(&self) -> Arc<ShieldedCoinPublicKey> {
        Arc::new(ShieldedCoinPublicKey {
            inner: self.inner.coin_public_key.clone(),
        })
    }

    pub fn encryption_public_key(&self) -> Arc<ShieldedEncryptionPublicKey> {
        Arc::new(ShieldedEncryptionPublicKey {
            inner: self.inner.encryption_public_key.clone(),
        })
    }

    pub fn encode(&self, network: NetworkId) -> Result<Arc<MidnightBech32m>, WalletError> {
        let bech = self
            .inner
            .encode(&RustNetworkId::from(network))
            .map_err(WalletError::from)?;
        Ok(Arc::new(MidnightBech32m { inner: bech }))
    }
}

// ---------------------------------------------------------------------------
// UnshieldedAddress
// ---------------------------------------------------------------------------

#[derive(uniffi::Object)]
pub struct UnshieldedAddress {
    inner: RustUnshieldedAddress,
}

#[uniffi::export]
impl UnshieldedAddress {
    #[uniffi::constructor]
    pub fn from_bytes(
        #[expect(
            clippy::needless_pass_by_value,
            reason = "UniFFI passes exported arguments by value"
        )]
        plaintext: Vec<u8>,
    ) -> Result<Arc<Self>, WalletError> {
        Ok(Arc::new(Self {
            inner: RustUnshieldedAddress::from_bytes(&plaintext).map_err(WalletError::from)?,
        }))
    }

    #[uniffi::constructor]
    pub fn from_hex(
        #[expect(
            clippy::needless_pass_by_value,
            reason = "UniFFI passes exported arguments by value"
        )]
        hex_str: String,
    ) -> Result<Arc<Self>, WalletError> {
        Ok(Arc::new(Self {
            inner: RustUnshieldedAddress::from_hex(&hex_str).map_err(WalletError::from)?,
        }))
    }

    #[uniffi::constructor]
    pub fn parse(
        #[expect(
            clippy::needless_pass_by_value,
            reason = "UniFFI passes exported arguments by value"
        )]
        encoded: String,
    ) -> Result<Arc<Self>, WalletError> {
        Ok(Arc::new(Self {
            inner: RustUnshieldedAddress::parse(&encoded).map_err(WalletError::from)?,
        }))
    }

    pub fn as_bytes(&self) -> Vec<u8> {
        self.inner.0.to_vec()
    }

    pub fn to_hex(&self) -> String {
        self.inner.to_hex()
    }

    pub fn encode(&self, network: NetworkId) -> Result<Arc<MidnightBech32m>, WalletError> {
        let bech = self
            .inner
            .encode(&RustNetworkId::from(network))
            .map_err(WalletError::from)?;
        Ok(Arc::new(MidnightBech32m { inner: bech }))
    }
}

// ---------------------------------------------------------------------------
// DustAddress
// ---------------------------------------------------------------------------

#[derive(uniffi::Object)]
pub struct DustAddress {
    inner: RustDustAddress,
}

#[uniffi::export]
impl DustAddress {
    /// Construct from a decimal-string representation of a big integer
    /// less than the BLS12-381 scalar modulus.
    #[uniffi::constructor]
    pub fn from_decimal(
        #[expect(
            clippy::needless_pass_by_value,
            reason = "UniFFI passes exported arguments by value"
        )]
        decimal: String,
    ) -> Result<Arc<Self>, WalletError> {
        let data = BigUint::from_str_radix(&decimal, 10).map_err(|e| WalletError::Bech32 {
            details: format!("invalid decimal: {e}"),
        })?;
        Ok(Arc::new(Self {
            inner: RustDustAddress::new(data).map_err(WalletError::from)?,
        }))
    }

    #[uniffi::constructor]
    pub fn parse(
        #[expect(
            clippy::needless_pass_by_value,
            reason = "UniFFI passes exported arguments by value"
        )]
        encoded: String,
    ) -> Result<Arc<Self>, WalletError> {
        Ok(Arc::new(Self {
            inner: RustDustAddress::parse(&encoded).map_err(WalletError::from)?,
        }))
    }

    pub fn as_decimal(&self) -> String {
        self.inner.data.to_str_radix(10)
    }

    pub fn encode(&self, network: NetworkId) -> Result<Arc<MidnightBech32m>, WalletError> {
        let bech = self
            .inner
            .encode(&RustNetworkId::from(network))
            .map_err(WalletError::from)?;
        Ok(Arc::new(MidnightBech32m { inner: bech }))
    }
}
