//! Concrete [`WalletProvider`] bridging the runtime's submit pipeline
//! to [`moonproof_wallet`]'s facade layer.
//!
//! # Scope note — fee balancing
//!
//! The TS reference's `WalletProvider.balanceTx` adds dust-fee coverage
//! to the proven transaction before sealing. The moonproof pipeline
//! splits the two steps apart: [`ProofProvider::prove_tx`] proves, and
//! [`WalletProvider::balance_tx`] seals. At the moment this seal is
//! **pure** — no dust-fee intent is injected. A faithful end-to-end
//! port needs fee balancing, which touches both
//! [`crate::unproven_deploy_tx`] / [`crate::unproven_call_tx`] (to
//! include the balancing intent at the preimage stage) and this
//! provider (to expose the caller's coin / encryption public keys).
//! Tracked in `HANDOVER.md` under "Open questions / blockers" so the
//! next session picks up the gap as the first item.
//!
//! # Transaction stages
//!
//! - **Input**: tagged-serialized
//!   `Transaction<Signature, ProofMarker, PedersenRandomness,
//!   InMemoryDB>` — the output of [`ProofProvider::prove_tx`].
//! - **Output**: tagged-serialized
//!   `Transaction<Signature, ProofMarker, PureGeneratorPedersen,
//!   InMemoryDB>` — the wire form the node's
//!   `pallet_midnight.send_mn_transaction` extrinsic accepts.

use async_trait::async_trait;
use midnight_base_crypto::signatures::Signature;
use midnight_ledger::structure::{ProofMarker, Transaction};
use midnight_serialize::{tagged_deserialize, tagged_serialize};
use midnight_storage::db::InMemoryDB;
use midnight_transient_crypto::commitment::{PedersenRandomness, PureGeneratorPedersen};
use rand::rngs::OsRng;

use crate::error::{ContractRuntimeError, Result};
use crate::providers::wallet::WalletProvider;
use crate::types::{CoinPublicKey, EncPublicKey};

/// Concrete [`WalletProvider`] that seals a proven contract
/// transaction and exposes the caller's Zswap keys.
#[derive(Debug, Clone)]
pub struct FacadeWalletProvider {
    coin_public_key: CoinPublicKey,
    encryption_public_key: EncPublicKey,
}

impl FacadeWalletProvider {
    /// Construct from the caller's Zswap coin + encryption public
    /// keys. 32-byte arrays in each newtype — see [`CoinPublicKey`]
    /// and [`EncPublicKey`].
    #[must_use]
    pub fn new(coin_public_key: CoinPublicKey, encryption_public_key: EncPublicKey) -> Self {
        Self {
            coin_public_key,
            encryption_public_key,
        }
    }

    /// Construct a `FacadeWalletProvider` with all-zero keys — used by
    /// tests that drive a stateless contract (no coin outputs, no
    /// encryption addressing).
    #[must_use]
    pub fn zero_keys() -> Self {
        Self {
            coin_public_key: CoinPublicKey([0u8; 32]),
            encryption_public_key: EncPublicKey([0u8; 32]),
        }
    }
}

#[async_trait]
impl WalletProvider for FacadeWalletProvider {
    async fn balance_tx(&self, unbound_tx_bytes: Vec<u8>, _ttl_ms: Option<i64>) -> Result<Vec<u8>> {
        // Deserialize the proven, not-yet-sealed transaction.
        let proven: Transaction<Signature, ProofMarker, PedersenRandomness, InMemoryDB> =
            tagged_deserialize(&mut unbound_tx_bytes.as_slice()).map_err(|e| {
                ContractRuntimeError::Deserialize {
                    context: "FacadeWalletProvider::balance_tx(proven)",
                    source: e,
                }
            })?;
        let sealed: Transaction<Signature, ProofMarker, PureGeneratorPedersen, InMemoryDB> =
            proven.seal(OsRng);
        let mut out = Vec::with_capacity(unbound_tx_bytes.len());
        tagged_serialize(&sealed, &mut out).map_err(|e| ContractRuntimeError::Serialize {
            context: "FacadeWalletProvider::balance_tx(serialize sealed)",
            source: e,
        })?;
        Ok(out)
    }

    fn coin_public_key(&self) -> CoinPublicKey {
        self.coin_public_key
    }

    fn encryption_public_key(&self) -> EncPublicKey {
        self.encryption_public_key
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zero_keys_constructor_returns_zeros() {
        let p = FacadeWalletProvider::zero_keys();
        assert_eq!(p.coin_public_key().0, [0u8; 32]);
        assert_eq!(p.encryption_public_key().0, [0u8; 32]);
    }

    #[test]
    fn with_supplied_keys_constructor_propagates_values() {
        let cpk = CoinPublicKey([0xabu8; 32]);
        let epk = EncPublicKey([0xcdu8; 32]);
        let p = FacadeWalletProvider::new(cpk, epk);
        assert_eq!(p.coin_public_key().0, [0xabu8; 32]);
        assert_eq!(p.encryption_public_key().0, [0xcdu8; 32]);
    }

    #[test]
    fn provider_is_send_sync() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<FacadeWalletProvider>();
    }

    #[tokio::test]
    async fn balance_tx_rejects_garbage_input() {
        let p = FacadeWalletProvider::zero_keys();
        let err = p.balance_tx(vec![0u8; 3], None).await.unwrap_err();
        matches!(err, ContractRuntimeError::Deserialize { .. });
    }
}
