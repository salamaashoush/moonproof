//! Deterministic Midnight development accounts & BIP-39 wallet helpers for
//! the in-browser playground simulator.

use bip39::Mnemonic;
use rand::RngCore;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// Default NIGHT balance granted to each funded simulator account (1,000,000 NIGHT).
pub const DEFAULT_NIGHT_BALANCE: u64 = 1_000_000;
/// Default DUST balance granted to each funded simulator account (10,000 DUST).
pub const DEFAULT_DUST_BALANCE: u64 = 10_000;

/// A local simulator / dev-wallet account on Midnight.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DevAccount {
    pub name: String,
    pub coin_public_key: String,
    pub encryption_public_key: String,
    pub unshielded_address: String,
    pub shielded_address: String,
    pub night_balance: u64,
    pub dust_balance: u64,
    pub dev: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mnemonic: Option<String>,
}

impl DevAccount {
    /// Derive a deterministic dev account from a human label and seed phrase.
    #[must_use]
    pub fn derive(name: &str, seed_material: &str, dev: bool, mnemonic: Option<String>) -> Self {
        let coin_pk = domain_hash(b"moonproof:coin-pk:v1:", seed_material);
        let enc_pk = domain_hash(b"moonproof:enc-pk:v1:", seed_material);
        let addr_hash = domain_hash(b"moonproof:unshielded:v1:", seed_material);

        let coin_hex = hex::encode(coin_pk);
        let enc_hex = hex::encode(enc_pk);
        let unshielded_address = format!("mn_addr_local1{}", &hex::encode(addr_hash)[..42]);
        let shielded_address =
            format!("mn_shield-addr_local1{}{}", &coin_hex[..24], &enc_hex[..24]);

        Self {
            name: name.to_owned(),
            coin_public_key: coin_hex,
            encryption_public_key: enc_hex,
            unshielded_address,
            shielded_address,
            night_balance: DEFAULT_NIGHT_BALANCE,
            dust_balance: DEFAULT_DUST_BALANCE,
            dev,
            mnemonic,
        }
    }

    /// 32-byte raw coin public key for `CircuitCallContext` / `ConstructorContext`.
    #[must_use]
    pub fn coin_public_key_bytes(&self) -> [u8; 32] {
        let mut out = [0u8; 32];
        if let Ok(raw) = hex::decode(&self.coin_public_key)
            && raw.len() == 32
        {
            out.copy_from_slice(&raw);
        }
        out
    }
}

/// Built-in funded simulator accounts, named as `@moonproof/test`'s
/// fixtures are, so a test's `carol` is the playground's carol.
#[must_use]
pub fn default_dev_accounts() -> Vec<DevAccount> {
    [
        ("alice", "moonproof-playground-dev-alice-v1"),
        ("bob", "moonproof-playground-dev-bob-v1"),
        ("carol", "moonproof-playground-dev-carol-v1"),
        ("dave", "moonproof-playground-dev-dave-v1"),
        ("eve", "moonproof-playground-dev-eve-v1"),
    ]
    .into_iter()
    .map(|(name, seed)| DevAccount::derive(name, seed, true, None))
    .collect()
}

/// Generate a fresh BIP-39 mnemonic phrase (12 or 24 words).
pub fn generate_mnemonic(word_count: usize) -> Result<String, String> {
    let entropy_len = match word_count {
        12 => 16,
        24 => 32,
        other => {
            return Err(format!("unsupported word count {other}; expected 12 or 24"));
        }
    };
    let mut entropy = vec![0u8; entropy_len];
    rand::rngs::OsRng.fill_bytes(&mut entropy);
    let mnemonic =
        Mnemonic::from_entropy(&entropy).map_err(|e| format!("generate mnemonic: {e}"))?;
    Ok(mnemonic.to_string())
}

/// Validate a BIP-39 mnemonic phrase.
#[must_use]
pub fn validate_mnemonic(phrase: &str) -> bool {
    Mnemonic::parse_normalized(phrase.trim()).is_ok()
}

/// Derive a user wallet account from a BIP-39 mnemonic phrase.
pub fn account_from_mnemonic(name: &str, phrase: &str) -> Result<DevAccount, String> {
    let trimmed = phrase.trim();
    if !validate_mnemonic(trimmed) {
        return Err("invalid BIP-39 mnemonic phrase".to_owned());
    }
    Ok(DevAccount::derive(
        name,
        trimmed,
        false,
        Some(trimmed.to_owned()),
    ))
}

fn domain_hash(prefix: &[u8], material: &str) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(prefix);
    hasher.update(material.as_bytes());
    let digest = hasher.finalize();
    let mut out = [0u8; 32];
    out.copy_from_slice(&digest);
    out
}
