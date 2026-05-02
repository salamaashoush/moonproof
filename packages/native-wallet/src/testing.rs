//! Test-only wallet derivation — `FundedTestWallet` +
//! `GENESIS_MINT_WALLET_SEED_HEX`.
//!
//! Mirrors `crates/ffi-uniffi/src/wallet/testing.rs`. The genesis
//! seed constant matches the protocol-level value `midnight-node`
//! mints NIGHT to at genesis on the `undeployed` harness.

use midnight_serialize::{tagged_serialize, Serializable, Tagged};
use moonproof_wallet::testing::{
    FundedTestWallet as RustFundedTestWallet, GENESIS_MINT_WALLET_SEED_HEX as RUST_GENESIS_HEX,
};
use napi::bindgen_prelude::*;
use napi_derive::napi;

use crate::abstractions::NetworkId;

fn ser<T: Serializable + Tagged>(value: &T, context: &'static str) -> Result<Buffer> {
    let mut buf = Vec::with_capacity(64);
    tagged_serialize(value, &mut buf).map_err(|e| Error::from_reason(format!("{context}: {e}")))?;
    Ok(Buffer::from(buf))
}

/// 32-byte hex seed (no `0x` prefix) of the protocol-level genesis
/// mint wallet. **Tests + local-dev funding only — never use for a
/// real wallet.**
#[napi]
#[must_use]
pub fn genesis_mint_wallet_seed_hex() -> String {
    RUST_GENESIS_HEX.to_string()
}

/// Deterministic wallet derived from a 32-byte seed.
#[napi]
pub struct FundedTestWallet {
    inner: RustFundedTestWallet,
}

#[napi]
impl FundedTestWallet {
    /// Derive the genesis wallet for the given network.
    #[napi(factory)]
    pub fn genesis(network: NetworkId) -> Result<Self> {
        let inner = RustFundedTestWallet::genesis(network.into())
            .map_err(|e| Error::from_reason(e.to_string()))?;
        Ok(Self { inner })
    }

    /// Derive a wallet from a hex-encoded 32-byte seed (with or
    /// without `0x` prefix).
    #[napi(factory)]
    pub fn from_hex_seed(hex_seed: String, network: NetworkId) -> Result<Self> {
        let inner = RustFundedTestWallet::from_hex_seed(&hex_seed, network.into())
            .map_err(|e| Error::from_reason(e.to_string()))?;
        Ok(Self { inner })
    }

    /// Raw 32-byte owner-bytes — what unshielded transfer outputs
    /// expect as the recipient.
    #[napi]
    pub fn owner_bytes(&self) -> Buffer {
        Buffer::from(self.inner.owner_bytes().to_vec())
    }

    /// Tagged-serialized `SigningKey`. Pair with `verifyingKeyBytes`
    /// when threading TransferSigningKeys.
    #[napi]
    pub fn signing_key_bytes(&self) -> Result<Buffer> {
        ser(&self.inner.signing_key, "FundedTestWallet.signing_key")
    }

    /// Tagged-serialized `VerifyingKey`.
    #[napi]
    pub fn verifying_key_bytes(&self) -> Result<Buffer> {
        ser(&self.inner.verifying_key, "FundedTestWallet.verifying_key")
    }

    /// Bech32m-encoded unshielded address.
    #[napi]
    pub fn bech32_address(&self) -> String {
        self.inner.bech32_address.clone()
    }

    /// Network this wallet was built for.
    #[napi]
    pub fn network(&self) -> NetworkId {
        self.inner.network.clone().into()
    }

    /// Tagged-serialized `DustPublicKey` — round-trip into
    /// [`DustPublicKey.fromBytes`] when needed.
    #[napi]
    pub fn dust_public_key_bytes(&self) -> Result<Buffer> {
        use midnight_ledger::dust::DustPublicKey;
        let pk = DustPublicKey::from(self.inner.dust_secret_key());
        ser(&pk, "FundedTestWallet.dust_public_key")
    }

    /// Encode the shielded encryption secret key as a bech32m
    /// `mn_shield-esk_<network>…` string — the payload the indexer's
    /// `connect(viewingKey)` mutation accepts.
    #[napi]
    pub fn viewing_key_bech32m(&self) -> Result<String> {
        self.inner
            .viewing_key_bech32m()
            .map_err(|e| Error::from_reason(e.to_string()))
    }

    /// Sign arbitrary data with the wallet's NightExternal signing
    /// key. Mirrors `@midnight-ntwrk/dapp-connector-api`'s `signData`
    /// — the wallet decodes `data` using `encoding`
    /// (`"hex" | "base64" | "text"`), signs the resulting bytes via
    /// Schnorr, returns hex-encoded `data`, `signature`, and
    /// `verifyingKey`.
    #[napi]
    pub fn sign_data(&self, data: String, encoding: Option<String>) -> Result<SignedDataOutput> {
        let enc = moonproof_wallet::DataEncoding::from_label(
            encoding.as_deref().unwrap_or("text"),
        );
        let bytes = enc
            .decode(&data)
            .map_err(|e| Error::from_reason(format!("decode signData payload: {e}")))?;
        let out = moonproof_wallet::sign_data(&self.inner.signing_key, &bytes)
            .map_err(|e| Error::from_reason(format!("sign_data: {e}")))?;
        Ok(SignedDataOutput {
            data: out.data_hex,
            signature: out.signature_hex,
            verifying_key: out.verifying_key_hex,
        })
    }
}

#[napi(object)]
pub struct SignedDataOutput {
    /// Hex of the bytes that were signed.
    pub data: String,
    /// Hex of the Schnorr signature.
    pub signature: String,
    /// Hex of the verifying key.
    pub verifying_key: String,
}
