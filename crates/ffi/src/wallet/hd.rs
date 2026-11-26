//! BIP32/BIP44 HD derivation surface.
//!
//! Rust's `HDWallet` exposes lifetime-borrowed `AccountKey<'_>` /
//! `RoleKey<'_>` / `CompositeRoleKey<'_>` intermediates for cheap
//! repeated derivation; `UniFFI` can't model lifetimes, so we collapse
//! the API to a flat `derive(account, role, index)` plus a
//! `derive_composite(account, roles, index)` helper that preserves the
//! per-prefix optimization for batched derivation.
//!
//! The inner `RustHDWallet` is wrapped in a `Mutex` because `UniFFI`
//! requires `Sync` for opaque interfaces; each derive call holds the
//! lock just long enough to walk the BIP32 path.

use std::fmt;
use std::sync::{Arc, Mutex};

use moonproof_wallet::{HDWallet as RustHDWallet, Role as RustRole, SecretKey as RustSecretKey};

use crate::error::WalletError;

/// Which key family to derive under an account. Mirrors
/// `moonproof_wallet::Role`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum Role {
    NightExternal,
    NightInternal,
    Dust,
    Zswap,
    Metadata,
}

impl From<RustRole> for Role {
    fn from(r: RustRole) -> Self {
        match r {
            RustRole::NightExternal => Self::NightExternal,
            RustRole::NightInternal => Self::NightInternal,
            RustRole::Dust => Self::Dust,
            RustRole::Zswap => Self::Zswap,
            RustRole::Metadata => Self::Metadata,
        }
    }
}

impl From<Role> for RustRole {
    fn from(r: Role) -> Self {
        match r {
            Role::NightExternal => Self::NightExternal,
            Role::NightInternal => Self::NightInternal,
            Role::Dust => Self::Dust,
            Role::Zswap => Self::Zswap,
            Role::Metadata => Self::Metadata,
        }
    }
}

/// 32-byte BIP32 child key. Bytes zeroize on drop.
#[derive(uniffi::Object)]
pub struct SecretKey {
    inner: RustSecretKey,
}

#[uniffi::export]
impl SecretKey {
    /// Read the wrapped 32-byte key. Hosts MUST NOT retain the returned
    /// slice past the immediate call.
    pub fn as_bytes(&self) -> Vec<u8> {
        self.inner.as_bytes().to_vec()
    }

    /// Lower-hex string form of the 32 bytes. Convenience for logging —
    /// printing this leaks the private key to host-language logs.
    pub fn as_hex(&self) -> String {
        hex::encode(self.inner.as_bytes())
    }
}

/// One element of a composite-derive output. Pairs a role with the
/// secret key derived for that role at the given index.
#[derive(uniffi::Record)]
pub struct RoleSecretKey {
    pub role: Role,
    pub key: Arc<SecretKey>,
}

impl fmt::Debug for RoleSecretKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RoleSecretKey")
            .field("role", &self.role)
            .field("key", &"SecretKey { bytes: <redacted> }")
            .finish()
    }
}

/// BIP32/BIP44 HD wallet root.
#[derive(uniffi::Object)]
pub struct HDWallet {
    inner: Mutex<RustHDWallet>,
}

#[uniffi::export]
impl HDWallet {
    /// Build a wallet from a BIP32 master seed (16..=64 bytes, typically
    /// 64).
    #[uniffi::constructor]
    pub fn from_seed(
        #[expect(
            clippy::needless_pass_by_value,
            reason = "UniFFI passes exported arguments by value"
        )]
        seed: Vec<u8>,
    ) -> Result<Arc<Self>, WalletError> {
        let inner = RustHDWallet::from_seed(&seed).map_err(WalletError::from)?;
        Ok(Arc::new(Self {
            inner: Mutex::new(inner),
        }))
    }

    /// Build from a BIP39 mnemonic phrase. The phrase is validated
    /// against the English wordlist and `passphrase` is applied per
    /// BIP39.
    #[uniffi::constructor]
    pub fn from_mnemonic(
        #[expect(
            clippy::needless_pass_by_value,
            reason = "UniFFI passes exported arguments by value"
        )]
        phrase: String,
        #[expect(
            clippy::needless_pass_by_value,
            reason = "UniFFI passes exported arguments by value"
        )]
        passphrase: String,
    ) -> Result<Arc<Self>, WalletError> {
        let inner = RustHDWallet::from_mnemonic(&phrase, &passphrase).map_err(WalletError::from)?;
        Ok(Arc::new(Self {
            inner: Mutex::new(inner),
        }))
    }

    /// Derive `m/44'/2400'/account'/role/index`.
    pub fn derive(
        &self,
        account: u32,
        role: Role,
        index: u32,
    ) -> Result<Arc<SecretKey>, WalletError> {
        let guard = self.inner.lock().expect("HDWallet mutex poisoned");
        let key = guard
            .account(account)
            .role(role.into())
            .derive(index)
            .map_err(WalletError::from)?;
        Ok(Arc::new(SecretKey { inner: key }))
    }

    /// Derive one secret key per role at the given index. Output
    /// preserves the order of `roles` and reuses the
    /// `m/44'/2400'/account'` prefix across roles for cheaper batched
    /// derivation.
    pub fn derive_composite(
        &self,
        account: u32,
        #[expect(
            clippy::needless_pass_by_value,
            reason = "UniFFI passes exported arguments by value"
        )]
        roles: Vec<Role>,
        index: u32,
    ) -> Result<Vec<RoleSecretKey>, WalletError> {
        let guard = self.inner.lock().expect("HDWallet mutex poisoned");
        let rust_roles: Vec<RustRole> = roles.iter().copied().map(RustRole::from).collect();
        let derived = guard
            .account(account)
            .roles(&rust_roles)
            .derive(index)
            .map_err(WalletError::from)?;
        Ok(derived
            .into_iter()
            .map(|(r, k)| RoleSecretKey {
                role: r.into(),
                key: Arc::new(SecretKey { inner: k }),
            })
            .collect())
    }
}
