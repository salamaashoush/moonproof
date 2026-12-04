//! Pre-fund simulator accounts via system transactions and
//! proof-erased mint transactions.
//!
//! Three flavors:
//!
//! - **NIGHT (unshielded)**: uses [`SystemTransaction::DistributeReserve`]
//!   and [`SystemTransaction::DistributeNight`] to seed
//!   `unclaimed_block_rewards`. Recipient submits a
//!   [`ClaimRewardsTransaction`] to convert into a spendable UTXO.
//! - **Custom unshielded token**: builds an `UnshieldedOffer` with a
//!   single `UtxoOutput` and applies it via
//!   [`moonproof_ledger::ledger::structure::LedgerState::apply`] with
//!   `enforce_balancing=false` strictness. No proving needed —
//!   strictness disables both proof + signature verification.
//! - **Shielded**: builds a `ZswapOffer` with a single `Output` to
//!   the recipient's `coin_public_key` and applies via the same
//!   strictness-disabled path.
//!
//! All mint paths bypass the simulator's normal mempool /
//! block-production pipeline — they directly mutate the underlying
//! [`moonproof_ledger::ledger::structure::LedgerState`] via system or
//! preimage transactions. This keeps the simulator's main flow
//! clean of test-only state-injection helpers.

use moonproof_ledger::base_crypto::hash::HashOutput;
use moonproof_ledger::base_crypto::time::Timestamp;
use moonproof_ledger::coin_structure::coin::PublicKey as CoinPublicKey;
use moonproof_ledger::coin_structure::coin::{
    Info as CoinInfo, Nonce, ShieldedTokenType, UnshieldedTokenType, UserAddress,
};
use moonproof_ledger::ledger::structure::{
    ClaimKind, Intent, OutputInstructionUnshielded, ProofPreimageMarker, SystemTransaction,
    Transaction, UtxoOutput,
};
use moonproof_ledger::onchain_runtime::context::BlockContext;
use moonproof_ledger::storage::arena::Sp;
use moonproof_ledger::storage::db::InMemoryDB;
use moonproof_ledger::storage::storage::HashMap as StorageHashMap;
use moonproof_ledger::transient_crypto::encryption::PublicKey as EncryptionPublicKey;
use moonproof_ledger::zswap::{Delta, Offer as ZswapOffer, Output as ZswapOutput};
use rand::{CryptoRng, Rng};

use crate::block::next_block_context_from_block;
use crate::error::{Result, SimulatorError};
use crate::simulator::Simulator;
use crate::strictness::StrictnessConfig;

/// One genesis-mint instruction.
pub enum GenesisMint {
    /// Mint NIGHT to `recipient`. Lands in `unclaimed_block_rewards`;
    /// recipient claims via [`moonproof_ledger::ledger::structure::ClaimRewardsTransaction`]
    /// to convert to a spendable UTXO. Amount is in atomic stars.
    UnshieldedNight {
        recipient: UserAddress,
        amount: u128,
    },
    /// Mint a custom unshielded token directly into the recipient's
    /// UTXO set.
    UnshieldedToken {
        recipient: UserAddress,
        token: UnshieldedTokenType,
        amount: u128,
    },
    /// Mint a shielded coin to the recipient's coin public key. The
    /// optional encryption public key lets the recipient's wallet
    /// decrypt the output's ciphertext during sync.
    Shielded {
        coin_public_key: CoinPublicKey,
        encryption_public_key: Option<EncryptionPublicKey>,
        token: ShieldedTokenType,
        amount: u128,
    },
}

impl std::fmt::Debug for GenesisMint {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UnshieldedNight { amount, .. } => f
                .debug_struct("UnshieldedNight")
                .field("amount", amount)
                .finish_non_exhaustive(),
            Self::UnshieldedToken { amount, .. } => f
                .debug_struct("UnshieldedToken")
                .field("amount", amount)
                .finish_non_exhaustive(),
            Self::Shielded { amount, .. } => f
                .debug_struct("Shielded")
                .field("amount", amount)
                .finish_non_exhaustive(),
        }
    }
}

impl Simulator {
    /// Apply a single [`GenesisMint`] against the simulator's
    /// ledger. Mempool + block history are unaffected — the mint
    /// goes around the per-tx flow.
    ///
    /// `rng` drives output randomness for shielded mints + intent
    /// nonces; passing a deterministic seeded RNG keeps tests
    /// reproducible. `nonce` is the 32-byte system-tx nonce used by
    /// the NIGHT mint path (ignored for the other variants).
    pub fn apply_genesis_mint<R: Rng + CryptoRng>(
        &mut self,
        mint: &GenesisMint,
        rng: &mut R,
        nonce: [u8; 32],
    ) -> Result<()> {
        match mint {
            GenesisMint::UnshieldedNight { recipient, amount } => {
                self.distribute_night(*recipient, *amount, nonce)
            }
            GenesisMint::UnshieldedToken {
                recipient,
                token,
                amount,
            } => self.mint_unshielded_token(rng, *recipient, *token, *amount),
            GenesisMint::Shielded {
                coin_public_key,
                encryption_public_key,
                token,
                amount,
            } => self.mint_shielded(
                rng,
                coin_public_key,
                encryption_public_key.as_ref(),
                *token,
                *amount,
            ),
        }
    }

    /// Convenience: apply many mints in sequence. Each gets a
    /// derived NIGHT nonce so callers don't need to thread one per
    /// mint.
    pub fn apply_genesis_mints<R: Rng + CryptoRng>(
        &mut self,
        mints: &[GenesisMint],
        rng: &mut R,
        nonce_seed: [u8; 32],
    ) -> Result<()> {
        for (i, mint) in mints.iter().enumerate() {
            let mut nonce = nonce_seed;
            let i_bytes = u32::try_from(i)
                .map_err(|_| SimulatorError::Genesis(format!("genesis mint {i} exceeds u32")))?
                .to_le_bytes();
            for (n, b) in nonce[..4].iter_mut().zip(i_bytes.iter()) {
                *n ^= b;
            }
            self.apply_genesis_mint(mint, rng, nonce)?;
        }
        Ok(())
    }

    /// Mint NIGHT to `recipient`. Internal helper used by
    /// [`apply_genesis_mint`].
    fn distribute_night(
        &mut self,
        recipient: UserAddress,
        amount: u128,
        nonce: [u8; 32],
    ) -> Result<()> {
        // Step 1: top up the reserve pool.
        let distribute =
            moonproof_ledger::ledger::structure::SystemTransaction::DistributeReserve { amount };
        let block_time = self.state().current_time;
        self.apply_system(&distribute, block_time)?;

        // Step 2: mint NIGHT from the reserve into the recipient's
        // UTXO set.
        let rewards = SystemTransaction::DistributeNight(
            ClaimKind::Reward,
            vec![OutputInstructionUnshielded {
                amount,
                target_address: recipient,
                nonce: Nonce(HashOutput(nonce)),
            }],
        );
        self.apply_system(&rewards, block_time)?;
        Ok(())
    }

    fn apply_system(&mut self, tx: &SystemTransaction, time: Timestamp) -> Result<()> {
        let (new_state, _events) = self
            .state()
            .ledger
            .apply_system_tx(tx, time)
            .map_err(|e| SimulatorError::Genesis(format!("system tx: {e:?}")))?;
        self.state_mut().ledger = new_state;
        Ok(())
    }

    /// Mint a custom unshielded token directly into `recipient`'s
    /// UTXO set. Mirror of upstream `TestState::rewards_unshielded`
    /// for the non-NIGHT path: build an `UnshieldedOffer` carrying
    /// one `UtxoOutput`, wrap in an empty `Intent`, apply with
    /// strictness fully disabled.
    fn mint_unshielded_token<R: Rng + CryptoRng>(
        &mut self,
        rng: &mut R,
        recipient: UserAddress,
        token: UnshieldedTokenType,
        amount: u128,
    ) -> Result<()> {
        let utxo = UtxoOutput {
            owner: recipient,
            type_: token,
            value: amount,
        };
        let offer: moonproof_ledger::ledger::structure::UnshieldedOffer<(), InMemoryDB> =
            moonproof_ledger::ledger::structure::UnshieldedOffer {
                inputs: vec![].into(),
                outputs: vec![utxo].into(),
                signatures: vec![].into(),
            };
        let block_time = self.state().current_time;
        let ttl = block_time + moonproof_ledger::base_crypto::time::Duration::from_secs(3600);
        let mut intent: Intent<
            (),
            ProofPreimageMarker,
            moonproof_ledger::transient_crypto::commitment::PedersenRandomness,
            InMemoryDB,
        > = Intent::empty(rng, ttl);
        intent.guaranteed_unshielded_offer = Some(Sp::new(offer));
        let intents: StorageHashMap<u16, _, InMemoryDB> =
            StorageHashMap::new().insert(1u16, intent);
        let tx: Transaction<
            (),
            ProofPreimageMarker,
            moonproof_ledger::transient_crypto::commitment::PedersenRandomness,
            InMemoryDB,
        > = Transaction::from_intents(self.state().network_id.clone(), intents);
        self.apply_unverified_tx(&tx, block_time)
    }

    /// Mint a shielded coin to `coin_public_key`. Mirror of upstream
    /// `TestState::rewards_shielded`. Strictness is fully disabled,
    /// so the proof-preimage form applies without a prover round.
    fn mint_shielded<R: Rng + CryptoRng>(
        &mut self,
        rng: &mut R,
        coin_public_key: &CoinPublicKey,
        encryption_public_key: Option<&EncryptionPublicKey>,
        token: ShieldedTokenType,
        amount: u128,
    ) -> Result<()> {
        let delta = i128::try_from(amount).map_err(|_| {
            SimulatorError::Genesis(format!("shielded mint of {amount} exceeds i128"))
        })?;
        let coin = CoinInfo {
            nonce: rng.r#gen(),
            value: amount,
            type_: token,
        };
        let output = ZswapOutput::<_, InMemoryDB>::new(
            rng,
            &coin,
            Some(0u16),
            coin_public_key,
            encryption_public_key.copied(),
        )
        .map_err(|e| SimulatorError::Genesis(format!("ZswapOutput::new: {e:?}")))?;
        let offer: ZswapOffer<_, InMemoryDB> = ZswapOffer {
            inputs: vec![].into(),
            outputs: vec![output].into(),
            transient: vec![].into(),
            deltas: vec![Delta {
                token_type: token,
                value: -delta,
            }]
            .into(),
        };
        let block_time = self.state().current_time;
        let intents: StorageHashMap<
            u16,
            Intent<
                (),
                ProofPreimageMarker,
                moonproof_ledger::transient_crypto::commitment::PedersenRandomness,
                InMemoryDB,
            >,
            InMemoryDB,
        > = StorageHashMap::new();
        let tx: Transaction<
            (),
            ProofPreimageMarker,
            moonproof_ledger::transient_crypto::commitment::PedersenRandomness,
            InMemoryDB,
        > = Transaction::new(
            self.state().network_id.clone(),
            intents,
            Some(offer),
            StorageHashMap::new(),
        );
        self.apply_unverified_tx(&tx, block_time)
    }

    /// Apply a proof-erased transaction with strictness fully
    /// disabled — every check (proofs, signatures, balancing,
    /// limits) is skipped. Used by the genesis-mint paths and by
    /// e2e dApp tests that drive deploys / calls without a real
    /// prover.
    ///
    /// Direct ledger mutation: bypasses the mempool / block-history
    /// pipeline. The block timestamp comes from the simulator's
    /// current clock; advance it via [`Simulator::advance_time`]
    /// first if you need a specific time stamped on the tx.
    pub fn apply_unverified_tx<S, P, B>(
        &mut self,
        tx: &Transaction<S, P, B, InMemoryDB>,
        block_time: Timestamp,
    ) -> Result<()>
    where
        S: moonproof_ledger::ledger::structure::SignatureKind<InMemoryDB>
            + moonproof_ledger::serialize::Tagged,
        P: moonproof_ledger::ledger::structure::ProofKind<InMemoryDB>
            + moonproof_ledger::storage::Storable<InMemoryDB>,
        B: moonproof_ledger::storage::Storable<InMemoryDB>
            + moonproof_ledger::serialize::Serializable
            + moonproof_ledger::ledger::structure::PedersenDowngradeable<InMemoryDB>
            + moonproof_ledger::ledger::structure::BindingKind<S, P, InMemoryDB>
            + moonproof_ledger::serialize::Tagged,
        Transaction<S, P, B, InMemoryDB>: moonproof_ledger::serialize::Serializable,
    {
        let strictness = StrictnessConfig::genesis().to_ledger();
        let verified = tx
            .well_formed(&self.state().ledger, strictness, block_time)
            .map_err(|e| SimulatorError::Genesis(format!("genesis well_formed: {e:?}")))?;
        let block_context: BlockContext =
            next_block_context_from_block(self.state().blocks.last(), block_time);
        let context = moonproof_ledger::ledger::semantics::TransactionContext {
            ref_state: self.state().ledger.clone(),
            block_context,
            whitelist: None,
        };
        let (new_ledger, _result) = self.state().ledger.apply(&verified, &context);
        self.state_mut().ledger = new_ledger;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use moonproof_ledger::base_crypto::hash::HashOutput;
    use rand::SeedableRng;

    fn dummy_address() -> UserAddress {
        UserAddress(HashOutput([0xabu8; 32]))
    }

    fn deterministic_rng() -> rand::rngs::StdRng {
        rand::rngs::StdRng::seed_from_u64(42)
    }

    fn unclaimed_balance(sim: &Simulator, recipient: UserAddress) -> u128 {
        sim.state()
            .ledger
            .unclaimed_block_rewards
            .get(&recipient)
            .copied()
            .unwrap_or(0)
    }

    #[test]
    fn genesis_mint_distribute_night_lands_in_unclaimed_rewards() {
        let mut sim = Simulator::new("undeployed");
        let recipient = dummy_address();
        let mut rng = deterministic_rng();
        // Min claimable rewards in INITIAL_PARAMETERS is non-trivial;
        // pick a generously large amount to clear it.
        let mints = vec![GenesisMint::UnshieldedNight {
            recipient,
            amount: 100_000_000,
        }];
        sim.apply_genesis_mints(&mints, &mut rng, [0u8; 32])
            .unwrap();
        // Mint goes to unclaimed_block_rewards — the recipient must
        // submit a ClaimRewardsTransaction to convert it into a
        // spendable UTXO. The simulator parks the reward here so
        // wallet integration tests can exercise the claim flow.
        assert!(
            unclaimed_balance(&sim, recipient) >= 100_000_000,
            "expected unclaimed rewards ≥ minted amount"
        );
    }

    #[test]
    fn unshielded_token_mint_lands_in_utxo_set() {
        use moonproof_ledger::coin_structure::coin::ShieldedTokenType as _CoinShieldedTokenType;
        let _ = _CoinShieldedTokenType::default; // touch to keep import path stable
        let mut sim = Simulator::new("undeployed");
        let mut rng = deterministic_rng();
        let recipient = dummy_address();
        // Custom token type — pick a non-NIGHT discriminant.
        let token = UnshieldedTokenType(HashOutput([0x42u8; 32]));
        let mint = GenesisMint::UnshieldedToken {
            recipient,
            token,
            amount: 12_345,
        };
        sim.apply_genesis_mint(&mint, &mut rng, [0u8; 32]).unwrap();
        let utxo_count = sim
            .state()
            .ledger
            .utxo
            .utxos
            .iter()
            .filter(|kv| kv.0.owner == recipient && kv.0.type_ == token)
            .count();
        assert!(
            utxo_count >= 1,
            "expected ≥1 custom-token UTXO for recipient"
        );
    }

    #[test]
    fn shielded_mint_advances_zswap_state() {
        use moonproof_ledger::coin_structure::coin::ShieldedTokenType;
        use moonproof_ledger::zswap::keys::{SecretKeys as ZswapSecretKeys, Seed as ZswapSeed};
        let mut sim = Simulator::new("undeployed");
        let mut rng = deterministic_rng();
        let zswap_keys = ZswapSecretKeys::from(ZswapSeed::from([0x07u8; 32]));
        let token = ShieldedTokenType(HashOutput([0x99u8; 32]));
        let mint = GenesisMint::Shielded {
            coin_public_key: zswap_keys.coin_public_key(),
            encryption_public_key: Some(zswap_keys.enc_public_key()),
            token,
            amount: 99_999,
        };
        let zswap_root_before = sim.state().ledger.zswap.coin_coms.root();
        sim.apply_genesis_mint(&mint, &mut rng, [0u8; 32]).unwrap();
        let zswap_root_after = sim.state().ledger.zswap.coin_coms.root();
        // A successful mint advances the zswap merkle tree.
        assert_ne!(
            zswap_root_before, zswap_root_after,
            "zswap state root should advance after shielded mint"
        );
    }

    #[test]
    fn genesis_mints_accumulate_unclaimed_rewards() {
        let mut sim = Simulator::new("undeployed");
        let recipient = dummy_address();
        let per_mint = 100_000_000u128;
        let mints: Vec<GenesisMint> = (0u32..3)
            .map(|_| GenesisMint::UnshieldedNight {
                recipient,
                amount: per_mint,
            })
            .collect();
        let mut rng = deterministic_rng();
        sim.apply_genesis_mints(&mints, &mut rng, [0xabu8; 32])
            .unwrap();
        let bal = unclaimed_balance(&sim, recipient);
        assert!(
            bal >= per_mint * 3,
            "expected accumulated unclaimed rewards ≥ {} got {bal}",
            per_mint * 3
        );
    }
}
