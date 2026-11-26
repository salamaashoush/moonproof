//! Test-only wallet derivation — `Wallet` +
//! `GENESIS_MINT_WALLET_SEED_HEX`.
//!
//! Mirrors `crates/sdk-ffi/src/wallet/testing.rs`. The genesis
//! seed constant matches the protocol-level value `midnight-node`
//! mints NIGHT to at genesis on the `undeployed` harness.

use moonproof_ledger::serialize::{Serializable, Tagged, tagged_serialize};
use moonproof_macros::js_export;
use moonproof_wallet::testing::{
    GENESIS_MINT_WALLET_SEED_HEX as RUST_GENESIS_HEX, Wallet as RustWallet,
};

use crate::js::{JsBytes, Result, err};
use crate::wallet::abstractions::NetworkId;

fn ser<T: Serializable + Tagged>(value: &T, context: &'static str) -> Result<JsBytes> {
    let mut buf = Vec::with_capacity(64);
    tagged_serialize(value, &mut buf).map_err(|e| err(format!("{context}: {e}")))?;
    Ok(JsBytes::from(buf))
}

/// 32-byte hex seed (no `0x` prefix) of the protocol-level genesis
/// mint wallet. **Tests + local-dev funding only — never use for a
/// real wallet.**
#[js_export]
#[must_use]
pub fn genesis_mint_wallet_seed_hex() -> String {
    RUST_GENESIS_HEX.to_string()
}

/// Deterministic wallet derived from a 32-byte seed.
#[js_export]
pub struct Wallet {
    inner: RustWallet,
}

#[js_export]
impl Wallet {
    /// Derive the genesis wallet for the given network.
    #[js_export(factory)]
    pub fn genesis(network: NetworkId) -> Result<Self> {
        let inner = RustWallet::genesis(network.into()).map_err(err)?;
        Ok(Self { inner })
    }

    /// Derive a wallet from a hex-encoded 32-byte seed (with or
    /// without `0x` prefix).
    #[js_export(factory)]
    pub fn from_hex_seed(
        #[expect(
            clippy::needless_pass_by_value,
            reason = "napi passes exported arguments by value"
        )]
        hex_seed: String,
        network: NetworkId,
    ) -> Result<Self> {
        let inner = RustWallet::from_hex_seed(&hex_seed, network.into()).map_err(err)?;
        Ok(Self { inner })
    }

    /// Raw 32-byte owner-bytes — what unshielded transfer outputs
    /// expect as the recipient.
    #[js_export]
    pub fn owner_bytes(&self) -> JsBytes {
        JsBytes::from(self.inner.owner_bytes().to_vec())
    }

    /// Tagged-serialized `SigningKey`. Pair with `verifyingKeyBytes`
    /// when threading `TransferSigningKeys`.
    #[js_export]
    pub fn signing_key_bytes(&self) -> Result<JsBytes> {
        ser(&self.inner.signing_key, "Wallet.signing_key")
    }

    /// Tagged-serialized `VerifyingKey`.
    #[js_export]
    pub fn verifying_key_bytes(&self) -> Result<JsBytes> {
        ser(&self.inner.verifying_key, "Wallet.verifying_key")
    }

    /// Bech32m-encoded unshielded address.
    #[js_export]
    pub fn bech32_address(&self) -> String {
        self.inner.bech32_address.clone()
    }

    /// Network this wallet was built for.
    #[js_export]
    pub fn network(&self) -> NetworkId {
        self.inner.network.clone().into()
    }

    /// Tagged-serialized `DustPublicKey` — round-trip into
    /// [`DustPublicKey.fromBytes`] when needed.
    #[js_export]
    pub fn dust_public_key_bytes(&self) -> Result<JsBytes> {
        use moonproof_ledger::ledger::dust::DustPublicKey;
        let pk = DustPublicKey::from(self.inner.dust_secret_key());
        ser(&pk, "Wallet.dust_public_key")
    }

    /// Encode the shielded encryption secret key as a bech32m
    /// `mn_shield-esk_<network>…` string — the payload the indexer's
    /// `connect(viewingKey)` mutation accepts.
    #[js_export]
    pub fn viewing_key_bech32m(&self) -> Result<String> {
        self.inner.viewing_key_bech32m().map_err(err)
    }

    /// Sign arbitrary data with the wallet's `NightExternal` signing
    /// key. Mirrors `@midnight-ntwrk/dapp-connector-api`'s `signData`
    /// — the wallet decodes `data` using `encoding`
    /// (`"hex" | "base64" | "text"`), signs the resulting bytes via
    /// Schnorr, returns hex-encoded `data`, `signature`, and
    /// `verifyingKey`.
    #[js_export]
    pub fn sign_data(
        &self,
        #[expect(
            clippy::needless_pass_by_value,
            reason = "napi passes exported arguments by value"
        )]
        data: String,
        #[expect(
            clippy::needless_pass_by_value,
            reason = "napi passes exported arguments by value"
        )]
        encoding: Option<String>,
    ) -> Result<SignedDataOutput> {
        let enc = moonproof_wallet::DataEncoding::from_label(encoding.as_deref().unwrap_or("text"));
        let bytes = enc
            .decode(&data)
            .map_err(|e| err(format!("decode signData payload: {e}")))?;
        let out = moonproof_wallet::sign_data(&self.inner.signing_key, &bytes)
            .map_err(|e| err(format!("sign_data: {e}")))?;
        Ok(SignedDataOutput {
            data: out.data_hex,
            signature: out.signature_hex,
            verifying_key: out.verifying_key_hex,
            scheme: out.scheme.to_owned(),
        })
    }
}

#[js_export(object)]
pub struct SignedDataOutput {
    /// Hex of the bytes that were signed.
    pub data: String,
    /// Hex of the 64-byte `r || s` signature.
    pub signature: String,
    /// Hex of the verifying key (32-byte x-only for `schnorr_bip340`).
    pub verifying_key: String,
    /// `schnorr_bip340` or `ecdsa_secp256k1_sha256`.
    pub scheme: String,
}
