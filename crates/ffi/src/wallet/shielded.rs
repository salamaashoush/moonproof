//! Shielded (zswap) sub-wallet — `ShieldedState` Object + the
//! `ShieldedTransfer` recipe builder.
//!
//! `ShieldedState` is exposed as a `Mutex`-wrapped Object (mirroring
//! the unshielded sub-wallet). Read accessors return primitives;
//! mutators apply chain events / progress updates in place.
//!
//! The result of [`build_shielded_transfer_recipe`] is a
//! [`ShieldedTransferRecipe`] handle — opaque on the host side because
//! its internal lists hold midnight `QualifiedInfo` / `CoinInfo`
//! values that are storage-bound and not directly FFI-marshalable.
//! Hosts thread the handle into the higher-level facade pipeline
//! (transfer / submission) where it ends up as a serialized
//! transaction blob.

use std::sync::{Arc, Mutex};

use moonproof_wallet::address::ShieldedAddress as RustShieldedAddress;
use moonproof_wallet::shielded::{
    build_shielded_transfer_recipe as rust_build_shielded_transfer_recipe,
    ShieldedState as RustShieldedState, ShieldedTransfer as RustShieldedTransfer,
    ShieldedTransferRecipe as RustShieldedTransferRecipe,
};
use moonproof_wallet::ProtocolVersion as RustProtocolVersion;
use rand::rngs::OsRng;

use moonproof_ledger::coin_structure::coin::ShieldedTokenType as RustShieldedTokenType;
use moonproof_ledger::transient_crypto::hash::HashOutput;

use crate::error::WalletError;
use crate::wallet::abstractions::{NetworkId, ProtocolVersion, SyncProgress};
use crate::wallet::address::ShieldedAddress;
use crate::wallet::midnight_keys::ZswapSecretKeys;

// =============================================================================
// ShieldedState — opaque wallet state machine.
// =============================================================================

#[derive(uniffi::Object)]
pub struct ShieldedState {
    inner: Mutex<RustShieldedState>,
}

impl ShieldedState {
    pub(crate) fn snapshot(&self) -> RustShieldedState {
        self.inner
            .lock()
            .expect("ShieldedState mutex poisoned")
            .clone()
    }

    /// Wrap an already-constructed `RustShieldedState` in the FFI
    /// Object. Used by sync helpers that produce a fresh state and
    /// hand it back to the host.
    pub(crate) fn from_inner(inner: RustShieldedState) -> Self {
        Self {
            inner: Mutex::new(inner),
        }
    }

    fn read<R, F>(&self, f: F) -> R
    where
        F: FnOnce(&RustShieldedState) -> R,
    {
        let g = self.inner.lock().expect("ShieldedState mutex poisoned");
        f(&g)
    }

    fn mutate<F>(&self, f: F)
    where
        F: FnOnce(RustShieldedState) -> RustShieldedState,
    {
        let mut g = self.inner.lock().expect("ShieldedState mutex poisoned");
        let next = f(g.clone());
        *g = next;
    }
}

#[uniffi::export]
impl ShieldedState {
    /// Empty state bound to the given secret keys + network.
    #[uniffi::constructor]
    pub fn init_empty(
        #[expect(
            clippy::needless_pass_by_value,
            reason = "UniFFI passes exported arguments by value"
        )]
        secret_keys: Arc<ZswapSecretKeys>,
        network_id: NetworkId,
    ) -> Arc<Self> {
        let st = RustShieldedState::init_empty(&secret_keys.inner, network_id.into());
        Arc::new(Self {
            inner: Mutex::new(st),
        })
    }

    /// Count of locally-pending spends.
    pub fn pending_spend_count(&self) -> u64 {
        self.read(|s| s.pending_spend_count() as u64)
    }

    /// Count of pending outputs.
    pub fn pending_output_count(&self) -> u64 {
        self.read(|s| s.pending_output_count() as u64)
    }

    /// Count of confirmed, unspent coins.
    pub fn coin_count(&self) -> u64 {
        self.read(|s| s.coin_count() as u64)
    }

    /// Network this state is bound to.
    pub fn network_id(&self) -> NetworkId {
        self.read(|s| s.network_id().clone().into())
    }

    /// Current sync progress — applied / highest indexes plus
    /// connectivity.
    pub fn progress(&self) -> SyncProgress {
        self.read(|s| s.progress().into())
    }

    /// Last-known protocol version.
    pub fn protocol_version(&self) -> ProtocolVersion {
        self.read(|s| s.protocol_version().into())
    }

    /// Update one or more progress fields in place.
    pub fn update_progress(
        &self,
        applied_index: Option<u64>,
        highest_relevant_wallet_index: Option<u64>,
        highest_index: Option<u64>,
        highest_relevant_index: Option<u64>,
        is_connected: Option<bool>,
    ) {
        self.mutate(|s| {
            s.with_progress_update(
                applied_index,
                highest_relevant_wallet_index,
                highest_index,
                highest_relevant_index,
                is_connected,
            )
        });
    }

    /// Stamp the protocol version the chain last advertised.
    pub fn set_protocol_version(&self, v: ProtocolVersion) {
        self.mutate(|s| s.with_protocol_version(RustProtocolVersion::from(v)));
    }

    /// The wallet's own shielded address (coin + encryption public
    /// keys, suitable for receiving shielded transfers to self).
    pub fn own_shielded_address(&self) -> Result<Arc<ShieldedAddress>, WalletError> {
        let addr = self.read(|s| {
            moonproof_wallet::shielded::own_shielded_address(s).map_err(WalletError::from)
        })?;
        Ok(Arc::new(ShieldedAddress::from_rust(addr)))
    }

    /// True if `nullifier_bytes` (a tagged-serialized `Nullifier`) is
    /// in the local pending-spends set.
    pub fn is_pending_spend(
        &self,
        #[expect(
            clippy::needless_pass_by_value,
            reason = "UniFFI passes exported arguments by value"
        )]
        nullifier_bytes: Vec<u8>,
    ) -> Result<bool, WalletError> {
        let n = de_tagged::<moonproof_ledger::coin_structure::coin::Nullifier>(
            &nullifier_bytes,
            "is_pending_spend(nullifier)",
        )?;
        Ok(self.read(|s| s.is_pending_spend(&n)))
    }

    /// Compute the commitment for a coin (`coin_bytes` is a
    /// tagged-serialized `Info`) under this wallet's coin public key.
    /// Returns the tagged-serialized `Commitment`.
    pub fn commitment_for(
        &self,
        #[expect(
            clippy::needless_pass_by_value,
            reason = "UniFFI passes exported arguments by value"
        )]
        coin_bytes: Vec<u8>,
    ) -> Result<Vec<u8>, WalletError> {
        let coin = de_tagged::<moonproof_ledger::coin_structure::coin::Info>(
            &coin_bytes,
            "commitment_for(coin)",
        )?;
        let c = self.read(|s| s.commitment_for(&coin));
        ser_tagged(&c, "commitment_for(commitment)")
    }

    /// Tagged-serialized `Nonce` for every coin the wallet currently
    /// owns (confirmed unspent + pending output). Order: confirmed
    /// coins first, then pending outputs.
    pub fn all_coin_nonces(&self) -> Result<Vec<Vec<u8>>, WalletError> {
        let nonces = self.read(moonproof_wallet::shielded::ShieldedState::all_coin_nonces);
        nonces
            .iter()
            .map(|n| ser_tagged(n, "all_coin_nonces(nonce)"))
            .collect()
    }

    /// Apply a collapsed Merkle-tree update.
    /// `update_bytes` is a tagged-serialized
    /// `moonproof_ledger::transient_crypto::merkle_tree::MerkleTreeCollapsedUpdate`.
    pub fn apply_collapsed_update(
        &self,
        #[expect(
            clippy::needless_pass_by_value,
            reason = "UniFFI passes exported arguments by value"
        )]
        update_bytes: Vec<u8>,
    ) -> Result<(), WalletError> {
        let update = de_tagged::<
            moonproof_ledger::transient_crypto::merkle_tree::MerkleTreeCollapsedUpdate,
        >(&update_bytes, "apply_collapsed_update(update)")?;
        let mut g = self.inner.lock().expect("ShieldedState mutex poisoned");
        let next =
            g.clone()
                .apply_collapsed_update(&update)
                .map_err(|e| WalletError::ShieldedSync {
                    details: format!("apply_collapsed_update: {e}"),
                })?;
        *g = next;
        Ok(())
    }

    /// Apply a chain-confirmed [`ZswapOffer`] to the state. `offer_bytes`
    /// is a tagged-serialized
    /// `moonproof_ledger::zswap::Offer<P, InMemoryDB>` produced by the indexer
    /// or extracted from a finalized transaction.
    pub fn apply_offer(
        &self,
        #[expect(
            clippy::needless_pass_by_value,
            reason = "UniFFI passes exported arguments by value"
        )]
        secret_keys: Arc<ZswapSecretKeys>,
        #[expect(
            clippy::needless_pass_by_value,
            reason = "UniFFI passes exported arguments by value"
        )]
        offer_bytes: Vec<u8>,
    ) -> Result<(), WalletError> {
        let offer = de_tagged::<
            moonproof_ledger::zswap::Offer<
                moonproof_ledger::transient_crypto::proofs::Proof,
                moonproof_ledger::storage::db::InMemoryDB,
            >,
        >(&offer_bytes, "apply_offer(offer)")?;
        let mut g = self.inner.lock().expect("ShieldedState mutex poisoned");
        let next =
            g.clone()
                .apply(&secret_keys.inner, &offer)
                .map_err(|e| WalletError::ShieldedSync {
                    details: format!("apply_offer: {e}"),
                })?;
        *g = next;
        Ok(())
    }

    /// Roll back a chain-rejected offer — drops local pending spends
    /// and pending outputs that show up in the offer.
    pub fn apply_failed_offer(
        &self,
        #[expect(
            clippy::needless_pass_by_value,
            reason = "UniFFI passes exported arguments by value"
        )]
        offer_bytes: Vec<u8>,
    ) -> Result<(), WalletError> {
        let offer = de_tagged::<
            moonproof_ledger::zswap::Offer<
                moonproof_ledger::transient_crypto::proofs::Proof,
                moonproof_ledger::storage::db::InMemoryDB,
            >,
        >(&offer_bytes, "apply_failed_offer(offer)")?;
        let mut g = self.inner.lock().expect("ShieldedState mutex poisoned");
        let next = g.clone().apply_failed(&offer);
        *g = next;
        Ok(())
    }

    /// Track a future output we expect to receive (e.g. a change coin
    /// we're emitting to ourselves). `coin_bytes` is a tagged-
    /// serialized `Info`.
    pub fn watch_for(
        &self,
        #[expect(
            clippy::needless_pass_by_value,
            reason = "UniFFI passes exported arguments by value"
        )]
        coin_bytes: Vec<u8>,
    ) -> Result<(), WalletError> {
        let coin = de_tagged::<moonproof_ledger::coin_structure::coin::Info>(
            &coin_bytes,
            "watch_for(coin)",
        )?;
        self.mutate(|s| s.watch_for(&coin));
        Ok(())
    }
}

/// Compute the nullifier for a coin under a given set of zswap secret
/// keys. `coin_bytes` is a tagged-serialized `Info`; the returned
/// bytes are a tagged-serialized `Nullifier`.
#[uniffi::export]
pub fn shielded_nullifier_for(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    coin_bytes: Vec<u8>,
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    secret_keys: Arc<ZswapSecretKeys>,
) -> Result<Vec<u8>, WalletError> {
    let coin = de_tagged::<moonproof_ledger::coin_structure::coin::Info>(
        &coin_bytes,
        "shielded_nullifier_for(coin)",
    )?;
    let n = RustShieldedState::nullifier_for(&coin, &secret_keys.inner);
    ser_tagged(&n, "shielded_nullifier_for(nullifier)")
}

// =============================================================================
// Tagged-serialize helpers — local to this module so the surface tier
// stays self-contained.
// =============================================================================

fn ser_tagged<
    T: moonproof_ledger::serialize::Serializable + moonproof_ledger::serialize::Tagged,
>(
    value: &T,
    context: &'static str,
) -> Result<Vec<u8>, WalletError> {
    let mut buf = Vec::with_capacity(64);
    moonproof_ledger::serialize::tagged_serialize(value, &mut buf).map_err(|e| {
        WalletError::Serialization {
            details: format!("{context}: {e}"),
        }
    })?;
    Ok(buf)
}

fn de_tagged<
    T: moonproof_ledger::serialize::Deserializable + moonproof_ledger::serialize::Tagged,
>(
    bytes: &[u8],
    context: &'static str,
) -> Result<T, WalletError> {
    moonproof_ledger::serialize::tagged_deserialize::<T>(&mut std::io::Cursor::new(bytes)).map_err(
        |e| WalletError::Serialization {
            details: format!("{context}: {e}"),
        },
    )
}

// =============================================================================
// ShieldedTransfer — caller-facing transfer instruction.
// =============================================================================

/// One "send `amount` of `token` to `recipient`" instruction. `amount`
/// is decimal-string `u128`; `token_type_hex` is the lowercase 64-char
/// hex form of the 32-byte ledger token type (the all-zero hash is the
/// canonical NIGHT token); `recipient` is a parsed
/// [`ShieldedAddress`].
#[derive(Clone, uniffi::Record)]
pub struct ShieldedTransfer {
    pub amount: String,
    pub token_type_hex: String,
    pub recipient: Arc<ShieldedAddress>,
}

fn parse_token_type(hex_str: &str) -> Result<RustShieldedTokenType, WalletError> {
    if hex_str.is_empty() {
        // Empty string is the convention for the canonical NIGHT-equivalent
        // shielded token: `ShieldedTokenType(HashOutput([0u8; 32]))`. The
        // ledger's `NIGHT` constant is the *unshielded* form; shielded
        // domain uses the all-zero hash as the same conceptual token.
        return Ok(RustShieldedTokenType(HashOutput([0u8; 32])));
    }
    let bytes = hex::decode(hex_str).map_err(|e| WalletError::InvalidTokenType {
        details: format!("token_type_hex `{hex_str}`: {e}"),
    })?;
    let arr =
        <[u8; 32]>::try_from(bytes.as_slice()).map_err(|_| WalletError::InvalidTokenType {
            details: format!(
                "token_type_hex `{hex_str}` decoded to {} bytes; expected 32",
                bytes.len()
            ),
        })?;
    Ok(RustShieldedTokenType(HashOutput(arr)))
}

impl TryFrom<ShieldedTransfer> for RustShieldedTransfer {
    type Error = WalletError;
    fn try_from(v: ShieldedTransfer) -> Result<Self, Self::Error> {
        let amount = v
            .amount
            .parse::<u128>()
            .map_err(|e| WalletError::InvalidAmount {
                details: format!("ShieldedTransfer.amount: {e}"),
            })?;
        let token = parse_token_type(&v.token_type_hex)?;
        let recipient: RustShieldedAddress = v.recipient.into_rust();
        Ok(RustShieldedTransfer::new(amount, token, recipient))
    }
}

// =============================================================================
// ShieldedTransferRecipe — opaque handle.
// =============================================================================

/// Result of [`build_shielded_transfer_recipe`] — opaque on the host
/// side. Carries the selected `QualifiedInfo` inputs plus produced
/// recipient + change `ShieldedOutputSpec`s. The deeper midnight
/// types embedded inside aren't directly FFI-marshalable, so we
/// expose summary accessors and let hosts thread the handle into
/// downstream pipelines (the facade's transfer / submission helpers
/// will accept a `ShieldedTransferRecipe` once those land).
#[derive(uniffi::Object)]
pub struct ShieldedTransferRecipe {
    pub(crate) inner: RustShieldedTransferRecipe,
}

#[uniffi::export]
impl ShieldedTransferRecipe {
    pub fn input_count(&self) -> u64 {
        self.inner.inputs.len() as u64
    }

    pub fn recipient_output_count(&self) -> u64 {
        self.inner.recipient_outputs.len() as u64
    }

    pub fn change_output_count(&self) -> u64 {
        self.inner.change_outputs.len() as u64
    }

    pub fn total_output_count(&self) -> u64 {
        self.inner.total_output_count() as u64
    }
}

// =============================================================================
// build_shielded_transfer_recipe — entry point.
// =============================================================================

/// Build a shielded transfer recipe — UTXO selection + recipient
/// outputs + change. Uses an OS-provided RNG internally so each call
/// generates fresh nonces; callers that need deterministic builds
/// must run their own assemblers in Rust.
#[uniffi::export]
pub fn build_shielded_transfer_recipe(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    state: Arc<ShieldedState>,
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    secret_keys: Arc<ZswapSecretKeys>,
    transfers: Vec<ShieldedTransfer>,
) -> Result<Arc<ShieldedTransferRecipe>, WalletError> {
    let snap = state.snapshot();
    let transfers: Vec<RustShieldedTransfer> = transfers
        .into_iter()
        .map(RustShieldedTransfer::try_from)
        .collect::<Result<_, _>>()?;
    let mut rng = OsRng;
    let recipe =
        rust_build_shielded_transfer_recipe(&mut rng, &snap, &secret_keys.inner, &transfers)
            .map_err(WalletError::from)?;
    Ok(Arc::new(ShieldedTransferRecipe { inner: recipe }))
}
