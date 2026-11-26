//! BIP32/BIP44 hierarchical deterministic wallet derivation —
//! `HDWallet`, Role, `RoleSecretKey`.
//!
//! Mirrors `moonproof_wallet::hd`.

use moonproof_macros::js_export;
use moonproof_wallet::hd::{HDWallet as RustHDWallet, Role as RustRole};

use crate::js::{JsBytes, Result, err};

// ============================================================================
// Role
// ============================================================================

/// Derivation role for the Midnight BIP44 scheme. The role nibble in
/// `m/44'/2400'/account'/role/index` selects between the wallet's
/// distinct key trees.
#[js_export]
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

impl From<RustRole> for Role {
    fn from(v: RustRole) -> Self {
        match v {
            RustRole::NightExternal => Role::NightExternal,
            RustRole::NightInternal => Role::NightInternal,
            RustRole::Dust => Role::Dust,
            RustRole::Zswap => Role::Zswap,
            RustRole::Metadata => Role::Metadata,
        }
    }
}

// ============================================================================
// HDWallet
// ============================================================================

/// BIP32/BIP44 hierarchical deterministic wallet for the Midnight
/// network. Construct from a BIP39 mnemonic, a raw 64-byte seed, or
/// a hex-encoded seed; derive child keys via [`HDWallet#derive`] /
/// [`HDWallet#deriveAllRoles`].
#[js_export]
pub struct HDWallet {
    inner: RustHDWallet,
}

#[js_export]
impl HDWallet {
    /// Build a wallet from a BIP39 mnemonic phrase. The phrase is
    /// validated against the English wordlist; an optional
    /// passphrase is applied per BIP39.
    #[js_export(factory)]
    pub fn from_mnemonic(
        #[expect(
            clippy::needless_pass_by_value,
            reason = "napi passes exported arguments by value"
        )]
        phrase: String,
        passphrase: Option<String>,
    ) -> Result<Self> {
        let pass = passphrase.unwrap_or_default();
        let inner = RustHDWallet::from_mnemonic(&phrase, &pass).map_err(err)?;
        Ok(Self { inner })
    }

    /// Build a wallet from a raw BIP32 master seed (16..=64 bytes,
    /// typically 64).
    #[js_export(factory)]
    pub fn from_seed(
        #[expect(
            clippy::needless_pass_by_value,
            reason = "napi passes exported arguments by value"
        )]
        seed: JsBytes,
    ) -> Result<Self> {
        let inner = RustHDWallet::from_seed(&seed[..]).map_err(err)?;
        Ok(Self { inner })
    }

    /// Build a wallet from a hex-encoded seed (with or without `0x`
    /// prefix).
    #[js_export(factory)]
    pub fn from_hex_seed(
        #[expect(
            clippy::needless_pass_by_value,
            reason = "napi passes exported arguments by value"
        )]
        hex_seed: String,
    ) -> Result<Self> {
        let trimmed = hex_seed.strip_prefix("0x").unwrap_or(&hex_seed);
        let bytes = hex::decode(trimmed).map_err(|e| err(format!("hex decode: {e}")))?;
        let inner = RustHDWallet::from_seed(&bytes).map_err(err)?;
        Ok(Self { inner })
    }

    /// Derive the secret key at `m/44'/2400'/account'/role/index`.
    /// Returns the raw 32-byte secret-key payload.
    #[js_export]
    pub fn derive(&self, account: u32, role: Role, index: u32) -> Result<JsBytes> {
        let sk = self
            .inner
            .account(account)
            .role(role.into())
            .derive(index)
            .map_err(err)?;
        Ok(JsBytes::from(sk.as_bytes().to_vec()))
    }

    /// Derive every role's secret key at one `(account, index)` slot.
    /// Faster than repeated [`HDWallet#derive`] calls because the
    /// shared `m/44'/2400'/account'` prefix is derived once.
    #[js_export]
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
            .map_err(err)?;
        Ok(entries
            .into_iter()
            .map(|(role, sk)| RoleSecretKey {
                role: role.into(),
                secret_key: JsBytes::from(sk.as_bytes().to_vec()),
            })
            .collect())
    }
}

/// Pair of `(role, secret_key)` returned by [`HDWallet#deriveAllRoles`].
#[js_export(object)]
pub struct RoleSecretKey {
    pub role: Role,
    pub secret_key: JsBytes,
}
