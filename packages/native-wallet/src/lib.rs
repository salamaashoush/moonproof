#![deny(clippy::all)]

//! Moonproof native-wallet — NAPI-RS bindings for the
//! [`moonproof_wallet`] crate.
//!
//! Exposes the BIP32/BIP44 HD derivation surface, address types, and
//! mnemonic→seed conversion. The full wallet sub-state machines
//! (shielded / unshielded / dust / facade) are not yet bound here —
//! they're available through the UniFFI surface in
//! `crates/ffi-uniffi`. This package targets the read-only / key-
//! material-only flows that don't need a live chain or proving
//! provider.
//!
//! Mirrors the layering of `packages/native-proof`: a single-purpose
//! NAPI-RS wrapper with a focused class API and a workspace-aligned
//! Rust dep. NAPI-RS's tokio_rt feature is wired up so future async
//! additions (e.g. the indexer-driven fan-in helpers in
//! `moonproof_wallet::facade::sync`) drop in without runtime
//! bookkeeping changes.

use moonproof_wallet::address::{
    ShieldedAddress, ShieldedCoinPublicKey, ShieldedEncryptionPublicKey, UnshieldedAddress,
};
use moonproof_wallet::hd::{HDWallet as RustHDWallet, Role as RustRole};
use moonproof_wallet::NetworkId as RustNetworkId;
use napi::bindgen_prelude::*;
use napi_derive::napi;

// ============================================================================
// Network identifier
// ============================================================================

/// Midnight network identifier — matches `moonproof_wallet::NetworkId`.
#[napi]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NetworkId {
    Undeployed,
    DevNet,
    TestNet,
    MainNet,
}

impl From<NetworkId> for RustNetworkId {
    fn from(v: NetworkId) -> Self {
        match v {
            NetworkId::Undeployed => RustNetworkId::Undeployed,
            NetworkId::DevNet => RustNetworkId::DevNet,
            NetworkId::TestNet => RustNetworkId::TestNet,
            NetworkId::MainNet => RustNetworkId::MainNet,
        }
    }
}

// ============================================================================
// Role (BIP44 derivation role)
// ============================================================================

/// Derivation role for the Midnight BIP44 scheme. The role nibble in
/// `m/44'/2400'/account'/role/index` selects between the wallet's
/// distinct key trees.
#[napi]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    NightExternal,
    NightInternal,
    Dust,
    Zswap,
    Metadata,
}

impl From<Role> for RustRole {
    fn from(v: Role) -> Self {
        match v {
            Role::NightExternal => RustRole::NightExternal,
            Role::NightInternal => RustRole::NightInternal,
            Role::Dust => RustRole::Dust,
            Role::Zswap => RustRole::Zswap,
            Role::Metadata => RustRole::Metadata,
        }
    }
}

// ============================================================================
// HDWallet
// ============================================================================

/// BIP32/BIP44 hierarchical deterministic wallet for the Midnight
/// network. Construct from a BIP39 mnemonic, a raw 64-byte seed, or
/// a hex-encoded seed; derive child keys via [`HDWallet#derive`].
#[napi]
pub struct HDWallet {
    inner: RustHDWallet,
}

#[napi]
impl HDWallet {
    /// Build a wallet from a BIP39 mnemonic phrase. The phrase is
    /// validated against the English wordlist; an optional
    /// passphrase is applied per BIP39.
    #[napi(factory)]
    pub fn from_mnemonic(phrase: String, passphrase: Option<String>) -> Result<Self> {
        let pass = passphrase.unwrap_or_default();
        let inner = RustHDWallet::from_mnemonic(&phrase, &pass)
            .map_err(|e| Error::from_reason(e.to_string()))?;
        Ok(Self { inner })
    }

    /// Build a wallet from a raw BIP32 master seed (16..=64 bytes,
    /// typically 64).
    #[napi(factory)]
    pub fn from_seed(seed: Buffer) -> Result<Self> {
        let inner = RustHDWallet::from_seed(&seed[..])
            .map_err(|e| Error::from_reason(e.to_string()))?;
        Ok(Self { inner })
    }

    /// Build a wallet from a hex-encoded seed (with or without `0x`
    /// prefix).
    #[napi(factory)]
    pub fn from_hex_seed(hex_seed: String) -> Result<Self> {
        let trimmed = hex_seed.strip_prefix("0x").unwrap_or(&hex_seed);
        let bytes =
            hex::decode(trimmed).map_err(|e| Error::from_reason(format!("hex decode: {e}")))?;
        let inner = RustHDWallet::from_seed(&bytes)
            .map_err(|e| Error::from_reason(e.to_string()))?;
        Ok(Self { inner })
    }

    /// Derive the secret key at `m/44'/2400'/account'/role/index`.
    /// Returns the raw 32-byte secret-key payload.
    #[napi]
    pub fn derive(&self, account: u32, role: Role, index: u32) -> Result<Buffer> {
        let sk = self
            .inner
            .account(account)
            .role(role.into())
            .derive(index)
            .map_err(|e| Error::from_reason(e.to_string()))?;
        Ok(Buffer::from(sk.as_bytes().to_vec()))
    }

    /// Derive every role's secret key at one `(account, index)` slot.
    /// Faster than repeated [`HDWallet#derive`] calls because the
    /// shared `m/44'/2400'/account'` prefix is derived once.
    #[napi]
    pub fn derive_all_roles(&self, account: u32, index: u32) -> Result<Vec<RoleSecretKey>> {
        let all_roles = [
            RustRole::NightExternal,
            RustRole::NightInternal,
            RustRole::Dust,
            RustRole::Zswap,
            RustRole::Metadata,
        ];
        let entries = self
            .inner
            .account(account)
            .roles(&all_roles)
            .derive(index)
            .map_err(|e| Error::from_reason(e.to_string()))?;
        Ok(entries
            .into_iter()
            .map(|(role, sk)| RoleSecretKey {
                role: match role {
                    RustRole::NightExternal => Role::NightExternal,
                    RustRole::NightInternal => Role::NightInternal,
                    RustRole::Dust => Role::Dust,
                    RustRole::Zswap => Role::Zswap,
                    RustRole::Metadata => Role::Metadata,
                },
                secret_key: Buffer::from(sk.as_bytes().to_vec()),
            })
            .collect())
    }
}

/// Pair of `(role, secret_key)` returned by [`HDWallet#deriveAllRoles`].
#[napi(object)]
pub struct RoleSecretKey {
    pub role: Role,
    pub secret_key: Buffer,
}

// ============================================================================
// Address helpers
// ============================================================================

/// Encode a 32-byte unshielded owner-bytes payload as a Bech32m
/// `mn_shield-addr_<network>…` address — the form indexer GraphQL
/// queries and the TS SDK accept.
#[napi]
pub fn encode_unshielded_address(owner_bytes: Buffer, network: NetworkId) -> Result<String> {
    let net: RustNetworkId = network.into();
    let address = UnshieldedAddress::from_bytes(&owner_bytes[..])
        .map_err(|e| Error::from_reason(e.to_string()))?;
    let bech = address
        .encode(&net)
        .map_err(|e| Error::from_reason(e.to_string()))?;
    bech.to_string().map_err(|e| Error::from_reason(e.to_string()))
}

/// Decode a Bech32m unshielded address string into its 32-byte
/// owner-bytes payload.
#[napi]
pub fn decode_unshielded_address(encoded: String) -> Result<Buffer> {
    let address =
        UnshieldedAddress::parse(&encoded).map_err(|e| Error::from_reason(e.to_string()))?;
    Ok(Buffer::from(address.0.to_vec()))
}

/// Encode a shielded coin/encryption public-key pair as a Bech32m
/// shielded address.
#[napi]
pub fn encode_shielded_address(
    coin_public_key: Buffer,
    encryption_public_key: Buffer,
    network: NetworkId,
) -> Result<String> {
    let cpk = ShieldedCoinPublicKey::from_bytes(&coin_public_key[..])
        .map_err(|e| Error::from_reason(e.to_string()))?;
    let epk = ShieldedEncryptionPublicKey::from_bytes(&encryption_public_key[..])
        .map_err(|e| Error::from_reason(e.to_string()))?;
    let net: RustNetworkId = network.into();
    let address = ShieldedAddress::new(cpk, epk);
    let bech = address
        .encode(&net)
        .map_err(|e| Error::from_reason(e.to_string()))?;
    bech.to_string().map_err(|e| Error::from_reason(e.to_string()))
}

// ============================================================================
// Crate-level metadata
// ============================================================================

/// Returns the package version. Useful for wiring assertions in
/// integration tests that pin against a known build.
#[napi]
pub fn version() -> String {
    env!("CARGO_PKG_VERSION").to_string()
}
