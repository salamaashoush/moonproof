//! Swap orchestration — merges caller-supplied legs and optionally
//! dust-balances.
//!
//! Port of `WalletFacade.initSwap` from
//! `@midnight-ntwrk/wallet-sdk-facade/src/index.ts`, scoped to the
//! composition layer only.
//!
//! # Scope note
//!
//! The TS `initSwap` delegates to `shielded.initSwap` / `unshielded.initSwap`,
//! which each build an **unbalanced** zswap offer / unshielded intent — the
//! inputs–outputs delta is exactly what the caller asked for, no change
//! emitted. That's the piece a DEX pool fills on the counter side. Moonproof's
//! sub-wallet recipe builders currently always emit change, so there's no
//! symmetric `initSwap` at the sub-wallet level yet — adding one is a
//! dedicated follow-up (tracked alongside the contract runtime port).
//!
//! For this phase the facade exposes the **merge + dust-balance** layer only:
//! callers pre-build their shielded / unshielded legs (the unbalanced ones)
//! and hand them in. The facade merges them, optionally dust-balances the
//! merged transaction, and returns a single [`UnprovenTransactionRecipe`].
//! This mirrors the structure of TS `initSwap`'s internal pipeline past the
//! sub-wallet `initSwap` calls — which IS the composition layer.
//!
//! When per-sub-wallet `initSwap` recipe builders land, this module will
//! gain a higher-level convenience that owns the full pipeline. The
//! existing merge-based entry point stays as a lower-level escape hatch
//! for DEX / bridge integrators.
//!
//! # Why `pay_fees` defaults to FALSE for swaps
//!
//! Swaps are typically routed through a DEX pool or bridge contract that
//! pays its own fees. Forcing the caller to fund the fee out of their
//! own dust would double-charge the swap. The TS `initSwap` hard-codes
//! `payFees = false` as the default; moonproof matches.

use moonproof_ledger::base_crypto::time::Timestamp;
use moonproof_ledger::ledger::dust::DustSecretKey;
use rand::{CryptoRng, Rng};

use crate::error::{Result, WalletError};
use crate::facade::state::FacadeState;
use crate::facade::transfer::{
    balance_dust_fee, FeeContext, UnprovenTransaction, UnprovenTransactionRecipe,
};

/// Secrets the swap composer needs. Shielded and night signing keys are
/// the caller's responsibility on the sub-wallet legs (they should
/// already be populated inside the `shielded_leg` / `unshielded_leg`
/// arguments); the dust secret is used iff `options.pay_fees` is true.
#[derive(Debug)]
pub struct SwapSigningKeys<'a> {
    pub dust_secret_key: &'a DustSecretKey,
}

/// Options shaping a swap recipe. `pay_fees` defaults to `false` in the
/// TS reference — DEX pool fees, not wallet-paid. Callers who need
/// wallet-paid fees flip to `true`.
#[derive(Debug, Clone, Copy)]
pub struct SwapOptions {
    pub ttl: Timestamp,
    pub current_time: Timestamp,
    pub pay_fees: bool,
}

/// Per-sub-wallet input spec for a swap — mirrors TS `CombinedSwapInputs`.
/// Only exposed to keep the surface source-shape-compatible with the TS
/// reference; currently unused by the facade (pre-built legs are passed
/// directly). Populated by sub-wallet `initSwap` helpers when they land.
#[derive(Debug, Default, Clone)]
pub struct SwapInputs {
    /// `token_type → amount` map of shielded coins the caller wants to
    /// spend.
    pub shielded: std::collections::BTreeMap<String, u128>,
    /// Same for unshielded.
    pub unshielded: std::collections::BTreeMap<String, u128>,
}

/// Build a swap-style [`UnprovenTransactionRecipe`] by merging the
/// caller-supplied shielded / unshielded legs and (optionally) attaching
/// a dust-balancing intent.
///
/// At least one of the two legs must be `Some`; passing both `None` is
/// a caller error.
///
/// ## Legs
///
/// Each leg is an already-built
/// [`UnprovenTransaction`]:
///
/// - `shielded_leg`: a transaction whose
///   [`guaranteed_coins`](moonproof_ledger::ledger::structure::StandardTransaction::guaranteed_coins)
///   carries the caller's shielded offer (built via
///   [`crate::shielded::build_shielded_transaction`]).
/// - `unshielded_leg`: a transaction whose
///   [`intents`](moonproof_ledger::ledger::structure::StandardTransaction::intents)
///   carry the caller's unshielded swap intent (built via
///   [`crate::unshielded::ledger_adapter::build_transaction`]).
///
/// The facade does not inspect the legs — callers own the responsibility
/// for intent-segment-id non-collision and offer well-formedness. Any
/// `Transaction::merge` error is surfaced as
/// [`WalletError::Serialization`].
///
/// ## Dust fee balancing
///
/// When `options.pay_fees = true` and the facade's dust state holds
/// coins, a dust-balancing intent is produced covering the merged
/// transaction's fee and merged in. The intent goes in the first free
/// segment after the legs' combined set. When `pay_fees = false`, the
/// merged transaction is returned unchanged.
pub fn build_init_swap_recipe<R>(
    rng: &mut R,
    state: FacadeState,
    shielded_leg: Option<UnprovenTransaction>,
    unshielded_leg: Option<UnprovenTransaction>,
    keys: &SwapSigningKeys<'_>,
    options: &SwapOptions,
) -> Result<(UnprovenTransactionRecipe, FacadeState)>
where
    R: Rng + CryptoRng,
{
    let base_tx = match (shielded_leg, unshielded_leg) {
        (Some(sh), Some(un)) => sh
            .merge(&un)
            .map_err(|e| WalletError::Serialization(format!("swap merge failed: {e:?}")))?,
        (Some(t), None) | (None, Some(t)) => t,
        (None, None) => {
            return Err(WalletError::SigningFailed(
                "swap requires at least one shielded or unshielded leg".to_owned(),
            ));
        }
    };

    let network_label = state.network_id().as_str().to_owned();
    let mut facade_state = state;

    let final_tx = if options.pay_fees {
        let (new_dust_state, balanced_tx) = balance_dust_fee(
            rng,
            facade_state.dust.clone(),
            keys.dust_secret_key,
            &base_tx,
            &FeeContext {
                current_time: options.current_time,
                ttl: options.ttl,
                network_id: &network_label,
                ledger_parameters: facade_state.ledger_parameters(),
            },
        )?;
        facade_state = facade_state.with_dust(new_dust_state);
        balanced_tx
    } else {
        base_tx
    };

    Ok((
        UnprovenTransactionRecipe {
            transaction: final_tx,
        },
        facade_state,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::abstractions::NetworkId;
    use crate::address::{ShieldedCoinPublicKey, ShieldedEncryptionPublicKey};
    use crate::dust::DustState;
    use crate::facade::transfer::PRIMARY_SEGMENT_ID;
    use crate::shielded::{
        build_shielded_offer, build_shielded_transaction, build_shielded_transfer_recipe,
        ShieldedState, ShieldedTransfer,
    };
    use crate::types::{TokenType, TransactionCostModel};
    use crate::unshielded::ledger_adapter::{
        build_intent, build_transaction, signing_key_from_bytes, IntentParams,
    };
    use crate::unshielded::{
        build_transfer_recipe as build_unshielded_recipe, UnshieldedState, UnshieldedTransfer,
        UnshieldedUpdate, UnshieldedUtxo, UtxoId, UtxoMeta, UtxoWithMeta,
    };
    use moonproof_ledger::base_crypto::time::Duration;
    use moonproof_ledger::coin_structure::coin::{Info as CoinInfo, Nonce, ShieldedTokenType, UserAddress};
    use moonproof_ledger::ledger::dust::{DustParameters, DustSecretKey};
    use moonproof_ledger::ledger::structure::Transaction;
    use moonproof_ledger::serialize::Serializable;
    use moonproof_ledger::storage::db::InMemoryDB;
    use moonproof_ledger::transient_crypto::hash::HashOutput;
    use moonproof_ledger::zswap::keys::{SecretKeys as ZswapSecretKeys, Seed as ZswapSeed};
    use rand::rngs::StdRng;
    use rand::SeedableRng;

    fn zswap_keys(b: u8) -> ZswapSecretKeys {
        ZswapSecretKeys::from(ZswapSeed::from([b; 32]))
    }

    fn dust_params() -> DustParameters {
        DustParameters {
            night_dust_ratio: 1_000,
            generation_decay_rate: 1,
            dust_grace_period: Duration::from_secs(60),
        }
    }

    fn empty_facade(network: NetworkId) -> FacadeState {
        let sh = ShieldedState::init_empty(&zswap_keys(0x01), network.clone());
        let du = DustState::init_empty(
            dust_params(),
            &DustSecretKey::derive_secret_key(&[0x02u8; 32]),
            network.clone(),
        );
        FacadeState::new(sh, UnshieldedState::empty(), du, network)
    }

    /// Build a shielded leg that contains one 500-unit self-transfer.
    /// Used to produce a non-empty `guaranteed_coins` offer in tests.
    fn build_shielded_leg_for_tests(rng: &mut StdRng) -> UnprovenTransaction {
        let keys = zswap_keys(0x05);
        let mut local = moonproof_ledger::zswap::local::State::<InMemoryDB>::new();
        let tt = ShieldedTokenType(HashOutput([0xAB; 32]));
        let coin = CoinInfo {
            nonce: Nonce(HashOutput([0x01; 32])),
            type_: tt,
            value: 1_000,
        };
        local = local.insert_coin(&keys, coin).unwrap();
        let state = ShieldedState::init(local, &keys, NetworkId::Undeployed);

        let coin_pk = ShieldedCoinPublicKey(keys.coin_public_key().0 .0);
        let mut enc_buf = Vec::new();
        keys.enc_public_key().serialize(&mut enc_buf).unwrap();
        let enc_pk = ShieldedEncryptionPublicKey(<[u8; 32]>::try_from(enc_buf.as_slice()).unwrap());
        let recipient = crate::address::ShieldedAddress::new(coin_pk, enc_pk);

        let transfers = vec![ShieldedTransfer::new(300, tt, recipient)];
        let recipe = build_shielded_transfer_recipe(rng, &state, &keys, &transfers).unwrap();
        let (offer, _) = build_shielded_offer(rng, state, &keys, &recipe, PRIMARY_SEGMENT_ID)
            .unwrap()
            .unwrap();
        build_shielded_transaction(offer, "undeployed".to_owned())
    }

    /// Build an unshielded leg that transfers 100 NIGHT from the
    /// supplied owner to a stub destination.
    fn build_unshielded_leg_for_tests(rng: &mut StdRng, owner: [u8; 32]) -> UnprovenTransaction {
        let utxos = vec![UtxoWithMeta::new(
            UnshieldedUtxo::new(
                UtxoId::new([0x11; 32], 0),
                1_000_000,
                TokenType::new("native"),
                owner,
            ),
            UtxoMeta::new(0, false),
        )];
        let state = UnshieldedState::empty()
            .apply_update(&UnshieldedUpdate::success(utxos, vec![]))
            .unwrap();
        let sk = signing_key_from_bytes(&[0x77u8; 32]).unwrap();
        let vk = sk.verifying_key();
        let transfers = vec![UnshieldedTransfer::new(
            100,
            TokenType::new("native"),
            [0xBB; 32],
        )];
        let recipe = build_unshielded_recipe(
            &state,
            owner,
            &transfers,
            TokenType::new("native"),
            TransactionCostModel::ZERO,
        )
        .unwrap();
        let intent = build_intent(
            &recipe,
            &IntentParams {
                spender_verifying_key: vk,
                ttl: Timestamp::from_secs(3600),
            },
            rng,
        )
        .unwrap()
        .unwrap();
        build_transaction(intent, PRIMARY_SEGMENT_ID, "undeployed".to_owned())
    }

    #[test]
    fn swap_with_both_legs_merges_into_standard_tx() {
        let mut rng = StdRng::seed_from_u64(1);
        let owner = {
            let sk = signing_key_from_bytes(&[0x77u8; 32]).unwrap();
            UserAddress::from(sk.verifying_key()).0 .0
        };
        let shielded = build_shielded_leg_for_tests(&mut rng);
        let unshielded = build_unshielded_leg_for_tests(&mut rng, owner);
        let f = empty_facade(NetworkId::Undeployed);

        let dsk = DustSecretKey::derive_secret_key(&[0x02u8; 32]);
        let keys = SwapSigningKeys {
            dust_secret_key: &dsk,
        };
        let (recipe, _new_state) = build_init_swap_recipe(
            &mut rng,
            f,
            Some(shielded),
            Some(unshielded),
            &keys,
            &SwapOptions {
                ttl: Timestamp::from_secs(3600),
                current_time: Timestamp::from_secs(0),
                pay_fees: false,
            },
        )
        .unwrap();
        match recipe.transaction {
            Transaction::Standard(stx) => {
                assert!(stx.guaranteed_coins.is_some(), "shielded offer preserved");
                assert_eq!(stx.intents.size(), 1, "unshielded intent preserved");
            }
            Transaction::ClaimRewards(_) => panic!("expected Standard"),
        }
    }

    #[test]
    fn swap_shielded_only_returns_leg_unchanged_when_pay_fees_false() {
        let mut rng = StdRng::seed_from_u64(2);
        let shielded = build_shielded_leg_for_tests(&mut rng);
        let f = empty_facade(NetworkId::Undeployed);
        let dsk = DustSecretKey::derive_secret_key(&[0x02u8; 32]);
        let keys = SwapSigningKeys {
            dust_secret_key: &dsk,
        };
        let (recipe, _) = build_init_swap_recipe(
            &mut rng,
            f,
            Some(shielded),
            None,
            &keys,
            &SwapOptions {
                ttl: Timestamp::from_secs(3600),
                current_time: Timestamp::from_secs(0),
                pay_fees: false,
            },
        )
        .unwrap();
        match recipe.transaction {
            Transaction::Standard(stx) => {
                assert!(stx.guaranteed_coins.is_some());
                assert_eq!(stx.intents.size(), 0);
            }
            Transaction::ClaimRewards(_) => panic!("expected Standard"),
        }
    }

    #[test]
    fn swap_unshielded_only_returns_leg_unchanged_when_pay_fees_false() {
        let mut rng = StdRng::seed_from_u64(3);
        let owner = {
            let sk = signing_key_from_bytes(&[0x77u8; 32]).unwrap();
            UserAddress::from(sk.verifying_key()).0 .0
        };
        let unshielded = build_unshielded_leg_for_tests(&mut rng, owner);
        let f = empty_facade(NetworkId::Undeployed);
        let dsk = DustSecretKey::derive_secret_key(&[0x02u8; 32]);
        let keys = SwapSigningKeys {
            dust_secret_key: &dsk,
        };
        let (recipe, _) = build_init_swap_recipe(
            &mut rng,
            f,
            None,
            Some(unshielded),
            &keys,
            &SwapOptions {
                ttl: Timestamp::from_secs(3600),
                current_time: Timestamp::from_secs(0),
                pay_fees: false,
            },
        )
        .unwrap();
        match recipe.transaction {
            Transaction::Standard(stx) => {
                assert!(stx.guaranteed_coins.is_none());
                assert_eq!(stx.intents.size(), 1);
            }
            Transaction::ClaimRewards(_) => panic!("expected Standard"),
        }
    }

    #[test]
    fn swap_rejects_both_legs_none() {
        let mut rng = StdRng::seed_from_u64(4);
        let f = empty_facade(NetworkId::Undeployed);
        let dsk = DustSecretKey::derive_secret_key(&[0x02u8; 32]);
        let keys = SwapSigningKeys {
            dust_secret_key: &dsk,
        };
        let err = build_init_swap_recipe(
            &mut rng,
            f,
            None,
            None,
            &keys,
            &SwapOptions {
                ttl: Timestamp::from_secs(3600),
                current_time: Timestamp::from_secs(0),
                pay_fees: false,
            },
        )
        .unwrap_err();
        assert!(matches!(err, WalletError::SigningFailed(_)));
    }

    #[test]
    fn swap_pay_fees_true_with_no_dust_errors() {
        let mut rng = StdRng::seed_from_u64(5);
        let shielded = build_shielded_leg_for_tests(&mut rng);
        let f = empty_facade(NetworkId::Undeployed);
        let dsk = DustSecretKey::derive_secret_key(&[0x02u8; 32]);
        let keys = SwapSigningKeys {
            dust_secret_key: &dsk,
        };
        let err = build_init_swap_recipe(
            &mut rng,
            f,
            Some(shielded),
            None,
            &keys,
            &SwapOptions {
                ttl: Timestamp::from_secs(3600),
                current_time: Timestamp::from_secs(0),
                pay_fees: true,
            },
        )
        .unwrap_err();
        assert!(matches!(
            err,
            WalletError::InsufficientFunds { .. } | WalletError::Dust(_)
        ));
    }

    #[test]
    fn swap_inputs_defaults_are_empty_maps() {
        let s = SwapInputs::default();
        assert!(s.shielded.is_empty());
        assert!(s.unshielded.is_empty());
    }
}
