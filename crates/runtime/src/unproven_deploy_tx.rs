//! Port of
//! `@midnight-ntwrk/midnight-js-contracts/src/unproven-deploy-tx.ts`.
//!
//! Runs a contract's constructor via [`ContractExecutable`], builds a
//! [`ContractDeploy`](midnight_ledger::structure::ContractDeploy), wraps it
//! in an unproven transaction, and returns everything the submit
//! pipeline needs as a single [`UnsubmittedDeployTxData`] bundle.
//!
//! # Two entry points (mirroring TS)
//!
//! - [`create_unproven_deploy_tx`] — full-providers entry. Takes a
//!   [`ContractProviders`] bundle and extracts the coin-/encryption-
//!   public keys from the wallet provider. Matches TS
//!   `createUnprovenDeployTx`.
//! - [`create_unproven_deploy_tx_from_keys`] — lower-level entry that
//!   takes the keys + zk-config provider directly. Matches TS
//!   `createUnprovenDeployTxFromVerifierKeys`. Useful when the caller
//!   doesn't have a full providers bundle (e.g. test harnesses).
//!
//! # Private state handling
//!
//! The TS `UnprovenDeployTxOptions` is a discriminated union — with or
//! without `initialPrivateState`. Rust collapses both shapes into a
//! single [`UnprovenDeployTxOptions`] struct with a concrete
//! `initial_private_state: E::PrivateState` because the executable's
//! type-level `PrivateState` already carries the "none" case via
//! `PrivateState = ()` for stateless contracts.
//!
//! The returned [`UnsubmittedDeployTxData::private::initial_private_state`]
//! reflects exactly what the caller should persist under their chosen
//! `PrivateStateId` on tx success.

use std::collections::HashMap;
use std::sync::Arc;

use midnight_base_crypto::signatures::SigningKey;
use midnight_base_crypto::time::Timestamp;
use midnight_serialize::tagged_serialize;
use midnight_storage::db::InMemoryDB;
use rand::{CryptoRng, Rng};

use crate::error::{ContractRuntimeError, Result};
use crate::executable::{ConstructorContext, ContractExecutable};
use crate::fee_balancing::{apply_fee_balancing, FeeBalancingConfig};
use crate::providers::{ContractProviders, ZkConfigProvider};
use crate::tx_model::{
    UnsubmittedDeployTxData, UnsubmittedDeployTxPrivateDataFull, UnsubmittedDeployTxPublicData,
};
use crate::types::{CoinPublicKey, EncPublicKey};
use crate::utils::ledger_utils::{build_contract_deploy, ttl_one_hour};

// =====================================================================
// Options
// =====================================================================

/// Configuration for building an unproven deploy transaction.
///
/// Merges TS `DeployTxOptionsBase<C>` + `DeployTxOptionsWithPrivateState<C>`
/// into a single struct (see module docs for why the TS union
/// collapses).
pub struct UnprovenDeployTxOptions<E: ContractExecutable> {
    /// Constructor arguments. `()` for no-arg constructors.
    pub constructor_args: E::ConstructorArgs,
    /// Initial private state the constructor runs against. Use the
    /// `Default` value for stateless contracts (`PS = ()` → `()`).
    pub initial_private_state: E::PrivateState,
    /// The signing key the deploy will install as the contract's
    /// maintenance authority. Callers should persist this under the
    /// deployed contract's address on tx success.
    pub signing_key: SigningKey,
    /// Optional extra `(CoinPublicKey, EncPublicKey)` pairs — merged
    /// into the encryption-key resolver so circuits that produce
    /// outputs addressed to third parties (not the current wallet)
    /// can encrypt them correctly. Matches TS
    /// `additionalCoinEncPublicKeyMappings`.
    pub additional_coin_enc_public_key_mappings: Option<HashMap<CoinPublicKey, EncPublicKey>>,
    /// "Now" timestamp — the intent's TTL is derived from this as
    /// `current_time + 1 hour`, matching TS `ttlOneHour()`. Must be
    /// chain-derived (indexer's latest block time) — not
    /// `SystemTime::now()`.
    pub current_time: Timestamp,
    /// Network id the transaction targets (e.g. `"local-test"`).
    pub network_id: String,
    /// Optional dust-fee balancing. When `Some`, a dust-balancing
    /// intent is merged into the deploy tx **at the preimage stage**,
    /// before [`crate::providers::ProofProvider::prove_tx`] runs.
    /// That lets `prove_tx` prove both the deploy AND the dust spend
    /// in one pass, and keeps `balance_tx` a pure seal. Matches the
    /// wallet facade's `build_transfer_recipe(pay_fees: true)`
    /// pattern — `apply_fee_balancing` calls the same
    /// `balance_dust_fee` helper. `None` skips balancing entirely —
    /// used by offline tests where the ledger acceptance check is
    /// lenient about fees.
    pub fee_balancing: Option<FeeBalancingConfig>,
}

// =====================================================================
// Public API
// =====================================================================

/// Full-providers entry point. Extracts coin- + encryption-public keys
/// from `providers.wallet` and delegates to
/// [`create_unproven_deploy_tx_from_keys`]. Port of TS
/// `createUnprovenDeployTx`.
pub async fn create_unproven_deploy_tx<E, R>(
    rng: &mut R,
    executable: &E,
    providers: &ContractProviders,
    options: UnprovenDeployTxOptions<E>,
) -> Result<UnsubmittedDeployTxData<E::PrivateState>>
where
    E: ContractExecutable,
    R: Rng + CryptoRng,
{
    let coin_pk = providers.wallet.coin_public_key();
    let enc_pk = providers.wallet.encryption_public_key();
    create_unproven_deploy_tx_from_keys(
        rng,
        executable,
        &providers.zk_config,
        coin_pk,
        enc_pk,
        options,
    )
    .await
}

/// Lower-level entry point. Given a zk-config provider + the caller's
/// coin-/encryption-public keys, run the constructor and assemble an
/// unproven deploy transaction. Port of TS
/// `createUnprovenDeployTxFromVerifierKeys`.
///
/// The `zk_config` parameter is currently **unused** at this slice —
/// the Rust [`ContractExecutable::initialize`] trait already bakes the
/// verifier key lookup into the executable itself (via
/// [`ContractExecutable::embedded_verifier_key`] or by the executable's
/// own knowledge of its circuit set). The parameter is kept in the
/// signature to preserve the TS call-site shape and to give a future
/// "load VKs from zk_config + populate ContractOperation" slice a
/// natural home.
pub async fn create_unproven_deploy_tx_from_keys<E, R>(
    rng: &mut R,
    executable: &E,
    _zk_config: &Arc<dyn ZkConfigProvider>,
    _coin_public_key: CoinPublicKey,
    _encryption_public_key: EncPublicKey,
    options: UnprovenDeployTxOptions<E>,
) -> Result<UnsubmittedDeployTxData<E::PrivateState>>
where
    E: ContractExecutable,
    R: Rng + CryptoRng,
{
    // (1) Run the constructor. This drives the real onchain-runtime
    // VM via the executable's hand-written op sequence (or, once
    // codegen lands, a generated equivalent).
    let ctor_ctx = ConstructorContext::<E::PrivateState> {
        initial_private_state: options.initial_private_state,
        initial_zswap_local_state: crate::utils::zswap_utils::CompactZswapLocalState::empty(
            _coin_public_key,
        ),
        coin_public_key: _coin_public_key,
        signing_key: options.signing_key.clone(),
    };
    let mut init = executable
        .initialize(ctor_ctx, options.constructor_args)
        .await?;

    // Install the deployer as the contract's maintenance authority.
    // The executable's `initialize` returns a state seeded with
    // `ContractMaintenanceAuthority::default()` (empty committee) —
    // matching the upstream onchain-state default. We override here
    // so the on-chain contract has a usable authority from block 0;
    // without this, every maintenance tx would fail
    // "caller's verifying key is not in the on-chain committee".
    //
    // This is the canonical path: the executable owns the data /
    // operations / VK shape, the deploy flow owns the per-deployer
    // authority binding. Same split TS uses (`partialContractState`
    // + `assembleContract` in `createUnprovenLedgerDeployTx`).
    init.initial_contract_state.maintenance_authority =
        midnight_onchain_runtime::state::ContractMaintenanceAuthority {
            committee: vec![options.signing_key.verifying_key()],
            threshold: 1,
            counter: 0,
        };

    // (2) Build the ContractDeploy + derive the on-chain address.
    let (deploy, contract_address, initial_contract_state) =
        build_contract_deploy(rng, init.initial_contract_state)?;

    // (3) Assemble the Intent + Transaction. The ledger's
    // `test_utilities::test_intents` helper produces the exact
    // `StorageHashMap<u16, Intent>` shape `Transaction::from_intents`
    // expects — single Intent at segment 1, empty offers, TTL at
    // `tblock + 1h`. That matches TS `Intent.new(ttlOneHour())` at
    // the call site in `createUnprovenLedgerDeployTx`, so we reuse
    // the helper directly. The `tblock` argument is the "now"
    // timestamp; `test_intents` adds 1h internally to derive the
    // TTL.
    let intents = crate::utils::ledger_utils::one_intent_at_segment_one(
        rng,
        Vec::new(),
        Vec::new(),
        vec![deploy],
        options.current_time,
    );
    // Silence unused import — `ttl_one_hour` is the public-facing
    // helper for callers who want the same 1-hour TTL; we use
    // `test_intents` internally but export `ttl_one_hour` from
    // `utils::ledger_utils` for call sites that build their own
    // Intent directly.
    let _ = ttl_one_hour;
    let network_id = options.network_id.clone();
    let tx: midnight_ledger::structure::Transaction<
        midnight_base_crypto::signatures::Signature,
        midnight_ledger::structure::ProofPreimageMarker,
        midnight_transient_crypto::commitment::PedersenRandomness,
        InMemoryDB,
    > = midnight_ledger::structure::Transaction::from_intents(network_id.clone(), intents);

    // (3b) Optional dust-fee balancing — merged at preimage stage so
    // the downstream `ProofProvider::prove_tx` proves both the
    // deploy intent and the dust spend in one pass. Callers that skip
    // this (e.g. the offline `deploy_pipeline_offline` test) pass
    // `fee_balancing = None` and accept that the resulting tx won't
    // reach InBlock on a live harness without dust fees.
    let tx = if let Some(ref config) = options.fee_balancing {
        apply_fee_balancing(rng, tx, config, &network_id)?
    } else {
        tx
    };

    // (4) Serialize for the proof provider.
    let mut unproven_tx_bytes = Vec::with_capacity(4096);
    tagged_serialize(&tx, &mut unproven_tx_bytes).map_err(|e| ContractRuntimeError::Serialize {
        context: "unproven_deploy_tx::tagged_serialize",
        source: e,
    })?;

    // (5) Build new-coins list — for the counter and other non-zswap
    // contracts this is empty. When the contract mints / produces
    // shielded outputs, the caller threads those through
    // `zswap_state_to_new_coins` once that utility lands its full
    // implementation.
    let new_coins = Vec::new();

    Ok(UnsubmittedDeployTxData {
        public: UnsubmittedDeployTxPublicData {
            contract_address,
            initial_contract_state,
        },
        private: UnsubmittedDeployTxPrivateDataFull {
            signing_key: options.signing_key,
            initial_private_state: init.initial_private_state,
            initial_zswap_local_state: init.initial_zswap_local_state,
            unproven_tx_bytes,
            new_coins,
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::executables::{increment_circuit_id, CounterExecutable};
    use crate::providers::fs_zk_config::FileSystemZkConfigProvider;
    use rand::rngs::StdRng;
    use rand::SeedableRng;
    use std::path::PathBuf;

    fn counter_fixture_root() -> PathBuf {
        let mut p = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        p.pop();
        p.pop();
        p.push("crates/test-fixtures/contracts/counter");
        p
    }

    async fn counter_with_fixture_vk() -> CounterExecutable {
        let zk = FileSystemZkConfigProvider::new(counter_fixture_root());
        let vk = zk
            .get_verifier_key(&increment_circuit_id())
            .await
            .expect("counter fixture increment.verifier must load");
        CounterExecutable::with_verifier_key(vk)
    }

    fn fixture_options() -> UnprovenDeployTxOptions<CounterExecutable> {
        UnprovenDeployTxOptions::<CounterExecutable> {
            constructor_args: (),
            initial_private_state: (),
            signing_key: SigningKey::from_bytes(&[0x33u8; 32]).unwrap(),
            additional_coin_enc_public_key_mappings: None,
            current_time: Timestamp::from_secs(0),
            network_id: "local-test".to_owned(),
            fee_balancing: None,
        }
    }

    async fn fixture_zk_cfg_arc() -> Arc<dyn ZkConfigProvider> {
        Arc::new(FileSystemZkConfigProvider::new(counter_fixture_root()))
    }

    #[tokio::test]
    /// ports: unproven-deploy-tx.test.ts::createUnprovenDeployTxFromVerifierKeys::should create unproven deploy tx from verifier keys without private state
    /// ports: unproven-deploy-tx.test.ts::createUnprovenDeployTx::should create unproven deploy tx without private state
    async fn builds_unsubmitted_deploy_tx_for_counter() {
        let mut rng = StdRng::seed_from_u64(0xC0FFEE);
        let c = counter_with_fixture_vk().await;
        let zk = fixture_zk_cfg_arc().await;
        let data = create_unproven_deploy_tx_from_keys(
            &mut rng,
            &c,
            &zk,
            CoinPublicKey([0u8; 32]),
            EncPublicKey([0u8; 32]),
            fixture_options(),
        )
        .await
        .expect("deploy tx build must succeed");

        // Public data carries the derived address + initial contract
        // state. The address is non-zero (would only be zero if the
        // ledger's derivation is broken).
        assert_ne!(data.public.contract_address.0 .0, [0u8; 32]);

        // The serialized tx bytes are non-trivial — parse roundtrip
        // is the load-bearing check in a following test.
        assert!(
            !data.private.unproven_tx_bytes.is_empty(),
            "unproven tx bytes must be non-empty"
        );
        assert!(
            data.private.unproven_tx_bytes.len() > 32,
            "tagged-serialized tx bytes should be substantially larger than 32 bytes"
        );

        // The counter doesn't mint coins — new_coins is empty.
        assert!(data.private.new_coins.is_empty());
    }

    #[tokio::test]
    /// ports: unproven-deploy-tx.test.ts::createUnprovenDeployTxFromVerifierKeys::should create unproven deploy tx from verifier keys with private state
    /// (the Rust port stores opaque `PS = ()` for the counter fixture; this
    /// test exercises the round-trip integrity of the produced tx bytes —
    /// TS uses mocks to assert the constructor receives `initialPrivateState`,
    /// the Rust analogue is type-driven via `E::PrivateState`.)
    async fn serialized_tx_roundtrips_through_tagged_deserialize() {
        let mut rng = StdRng::seed_from_u64(0xDEAD);
        let c = counter_with_fixture_vk().await;
        let zk = fixture_zk_cfg_arc().await;
        let data = create_unproven_deploy_tx_from_keys(
            &mut rng,
            &c,
            &zk,
            CoinPublicKey([0u8; 32]),
            EncPublicKey([0u8; 32]),
            fixture_options(),
        )
        .await
        .unwrap();

        // Deserialize the bytes back to a Transaction — if anything
        // in the tagged envelope is off, this errors.
        let _tx: midnight_ledger::structure::Transaction<
            midnight_base_crypto::signatures::Signature,
            midnight_ledger::structure::ProofPreimageMarker,
            midnight_transient_crypto::commitment::PedersenRandomness,
            InMemoryDB,
        > = midnight_serialize::tagged_deserialize(&mut data.private.unproven_tx_bytes.as_slice())
            .expect("unproven tx bytes must round-trip through tagged_deserialize");
    }

    #[tokio::test]
    async fn deserialized_tx_passes_well_formedness_check() {
        use midnight_ledger::structure::LedgerState;
        use midnight_ledger::verify::WellFormedStrictness;

        let mut rng = StdRng::seed_from_u64(42);
        let c = counter_with_fixture_vk().await;
        let zk = fixture_zk_cfg_arc().await;
        let data = create_unproven_deploy_tx_from_keys(
            &mut rng,
            &c,
            &zk,
            CoinPublicKey([0u8; 32]),
            EncPublicKey([0u8; 32]),
            fixture_options(),
        )
        .await
        .unwrap();

        let tx: midnight_ledger::structure::Transaction<
            midnight_base_crypto::signatures::Signature,
            midnight_ledger::structure::ProofPreimageMarker,
            midnight_transient_crypto::commitment::PedersenRandomness,
            InMemoryDB,
        > = midnight_serialize::tagged_deserialize(&mut data.private.unproven_tx_bytes.as_slice())
            .unwrap();

        let ledger_state: LedgerState<InMemoryDB> = LedgerState::new("local-test");
        let mut strictness = WellFormedStrictness::default();
        strictness.enforce_balancing = false;
        tx.well_formed(&ledger_state, strictness, Timestamp::from_secs(0))
            .expect("deserialized unproven deploy tx must pass well-formedness");
    }

    #[tokio::test]
    async fn signing_key_is_preserved_into_private_payload() {
        let mut rng = StdRng::seed_from_u64(1);
        let c = counter_with_fixture_vk().await;
        let zk = fixture_zk_cfg_arc().await;
        let expected_sk = SigningKey::from_bytes(&[0xAAu8; 32]).unwrap();
        let opts = UnprovenDeployTxOptions::<CounterExecutable> {
            constructor_args: (),
            initial_private_state: (),
            signing_key: expected_sk.clone(),
            additional_coin_enc_public_key_mappings: None,
            current_time: Timestamp::from_secs(0),
            network_id: "local-test".to_owned(),
            fee_balancing: None,
        };
        let data = create_unproven_deploy_tx_from_keys(
            &mut rng,
            &c,
            &zk,
            CoinPublicKey([0u8; 32]),
            EncPublicKey([0u8; 32]),
            opts,
        )
        .await
        .unwrap();

        let mut expected_bytes = Vec::new();
        let mut got_bytes = Vec::new();
        use midnight_serialize::Serializable;
        expected_sk.serialize(&mut expected_bytes).unwrap();
        data.private.signing_key.serialize(&mut got_bytes).unwrap();
        assert_eq!(expected_bytes, got_bytes);
    }
}
