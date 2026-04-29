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
//! `initial_private_state: serde_json::Value` because the executable's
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
use crate::executable::ConstructorContext;
use crate::fee_balancing::{apply_fee_balancing, FeeBalancingConfig};
use crate::ir::witnesses::Witnesses;
use crate::ir_executable::IrExecutable;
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
pub struct UnprovenDeployTxOptions {
    /// Constructor arguments. `()` for no-arg constructors.
    pub constructor_args: serde_json::Value,
    /// Initial private state the constructor runs against. Use the
    /// `Default` value for stateless contracts (`PS = ()` → `()`).
    pub initial_private_state: serde_json::Value,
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
pub async fn create_unproven_deploy_tx<W, R>(
    rng: &mut R,
    executable: &IrExecutable<W>,
    providers: &ContractProviders,
    options: UnprovenDeployTxOptions,
) -> Result<UnsubmittedDeployTxData<serde_json::Value>>
where
    W: Witnesses + 'static,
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
pub async fn create_unproven_deploy_tx_from_keys<W, R>(
    rng: &mut R,
    executable: &IrExecutable<W>,
    _zk_config: &Arc<dyn ZkConfigProvider>,
    _coin_public_key: CoinPublicKey,
    _encryption_public_key: EncPublicKey,
    options: UnprovenDeployTxOptions,
) -> Result<UnsubmittedDeployTxData<serde_json::Value>>
where
    W: Witnesses + 'static,
    R: Rng + CryptoRng,
{
    // (1) Run the constructor. This drives the real onchain-runtime
    // VM via the executable's hand-written op sequence (or, once
    // codegen lands, a generated equivalent).
    let ctor_ctx = ConstructorContext {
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

// NOTE: the in-source `#[cfg(test)] mod tests { ... }` block was
// removed during the Phase 4 cleanup that deleted the per-contract
// `*Executable` types and the `ContractExecutable` trait. The tests
// asserted FakeExecutable stub interactions and counter/registry
// integration paths against the trait-typed API. They need to be
// rewritten against `IrExecutable<W>` and the JSON-arg surface;
// recover the original from git (commit before this slice landed).
