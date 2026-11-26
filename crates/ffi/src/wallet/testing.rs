//! Test-only wallet derivation — `Wallet` +
//! `GENESIS_MINT_WALLET_SEED_HEX`.
//!
//! Mirrors `moonproof_wallet::testing`. Hosts use this to derive a
//! deterministic wallet for integration tests; the genesis seed
//! constant matches the protocol-level value `midnight-node` mints
//! NIGHT to at genesis on the `undeployed` harness.
//!
//! The wallet's signing key, verifying key, and unshielded address
//! are exposed as primitive byte / hex shapes; the dust + zswap
//! key bundles round-trip through the existing FFI Objects
//! (`DustSecretKey` / `ZswapSecretKeys`) so hosts can thread them
//! directly into the wallet pipeline.

use std::sync::Arc;

use moonproof_ledger::serialize::{tagged_serialize, Serializable, Tagged};
use moonproof_wallet::testing::{
    Wallet as RustWallet, GENESIS_MINT_WALLET_SEED_HEX as RUST_GENESIS_HEX,
};

use crate::error::WalletError;
use crate::wallet::abstractions::NetworkId;
use crate::wallet::midnight_keys::{DustSecretKey, ZswapSecretKeys};

fn ser<T: Serializable + Tagged>(value: &T, context: &'static str) -> Result<Vec<u8>, WalletError> {
    let mut buf = Vec::with_capacity(64);
    tagged_serialize(value, &mut buf).map_err(|e| WalletError::Serialization {
        details: format!("{context}: {e}"),
    })?;
    Ok(buf)
}

/// 32-byte hex seed (no `0x` prefix) of the protocol-level genesis
/// mint wallet. **Tests + local-dev funding only — never use for a
/// real wallet.**
#[uniffi::export]
#[must_use]
pub fn genesis_mint_wallet_seed_hex() -> String {
    RUST_GENESIS_HEX.to_owned()
}

/// Deterministic wallet derived from a 32-byte seed. Construct via
/// [`Self::genesis`] or [`Self::from_hex_seed`]; the inner
/// [`SecretKey`] / [`SigningKey`] zeroize on drop with the underlying
/// keystore handles.
#[derive(uniffi::Object)]
pub struct Wallet {
    inner: RustWallet,
}

#[uniffi::export]
impl Wallet {
    /// Derive the genesis wallet for the given network.
    #[uniffi::constructor]
    pub fn genesis(network: NetworkId) -> Result<Arc<Self>, WalletError> {
        let inner = RustWallet::genesis(network.into()).map_err(WalletError::from)?;
        Ok(Arc::new(Self { inner }))
    }

    /// Derive a wallet from a hex-encoded 32-byte seed. Accepts an
    /// optional `0x` prefix.
    #[uniffi::constructor]
    pub fn from_hex_seed(
        #[expect(
            clippy::needless_pass_by_value,
            reason = "UniFFI passes exported arguments by value"
        )]
        hex_seed: String,
        network: NetworkId,
    ) -> Result<Arc<Self>, WalletError> {
        let inner = RustWallet::from_hex_seed(&hex_seed, network.into())
            .map_err(WalletError::from)?;
        Ok(Arc::new(Self { inner }))
    }

    /// Raw 32-byte owner bytes — what
    /// `UnshieldedOutputSpec::owner` expects on a transfer to this
    /// wallet.
    pub fn owner_bytes(&self) -> Vec<u8> {
        self.inner.owner_bytes().to_vec()
    }

    /// Tagged-serialized `SigningKey`. Hosts that need the raw bytes
    /// thread these through [`crate::runtime_providers::SigningKeyBytes`].
    pub fn signing_key_bytes(&self) -> Result<Vec<u8>, WalletError> {
        ser(&self.inner.signing_key, "Wallet.signing_key")
    }

    /// Tagged-serialized `VerifyingKey`.
    pub fn verifying_key_bytes(&self) -> Result<Vec<u8>, WalletError> {
        ser(&self.inner.verifying_key, "Wallet.verifying_key")
    }

    /// Bech32m-encoded unshielded address (`mn_shield-addr_<network>…`)
    /// — the form indexer GraphQL queries and the TS SDK accept.
    pub fn bech32_address(&self) -> String {
        self.inner.bech32_address.clone()
    }

    /// Network this wallet was built for.
    pub fn network(&self) -> NetworkId {
        self.inner.network.clone().into()
    }

    /// Materialize the dust secret key. Each call returns a fresh
    /// handle; the underlying bytes zeroize on drop.
    pub fn dust_secret_key(&self) -> Arc<DustSecretKey> {
        Arc::new(DustSecretKey {
            inner: self.inner.dust_secret_key(),
        })
    }

    /// Materialize the zswap secret-key bundle (coin secret +
    /// encryption secret). Each call returns a fresh handle.
    pub fn zswap_secret_keys(&self) -> Arc<ZswapSecretKeys> {
        Arc::new(ZswapSecretKeys {
            inner: self.inner.zswap_secret_keys(),
        })
    }

    /// Encode the shielded encryption secret key as a bech32m
    /// `mn_shield-esk_<network>…` string — the payload the indexer's
    /// `connect(viewingKey)` mutation accepts.
    pub fn viewing_key_bech32m(&self) -> Result<String, WalletError> {
        self.inner.viewing_key_bech32m().map_err(WalletError::from)
    }
}
