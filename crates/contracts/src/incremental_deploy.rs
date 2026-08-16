//! Deploy a contract whose full verifier-key set is too large for one
//! transaction, by splitting the work across several transactions.
//!
//! The Midnight ledger rejects any transaction over
//! `transaction_byte_limit` (1 MiB). A contract's deploy embeds one
//! verifier key per circuit in its `ContractState.operations` table, so
//! a contract with enough circuits — or large enough keys — produces a
//! deploy transaction the ledger refuses (`TransactionTooLarge`).
//!
//! The Contract Maintenance Authority makes the circuit set mutable
//! after deploy: [`submit_insert_verifier_keys_tx`](crate::submit_insert_verifier_keys_tx)
//! installs verifier keys for circuits that did not exist at deploy
//! time. So a too-large contract can be deployed in passes:
//!
//! 1. **Deploy pass** — deploy the ledger state (the constructor runs
//!    once, fixing the ledger schema) plus the subset of circuits whose
//!    keys fit alongside it in one transaction
//!    ([`DeployOptions::register_circuits`](crate::DeployOptions::register_circuits)).
//! 2. **Maintenance passes** — install the remaining circuits, one
//!    batch (one transaction) at a time, each batch sized to fit.
//!
//! This module owns the two halves of that: [`plan_incremental_deploy`]
//! decides the batches (pure bin-packing against measured sizes), and
//! [`deploy_contract_incremental`] executes them.
//!
//! ## Constraints inherited from the maintenance mechanism
//!
//! - **The ledger schema is fixed at deploy.** Only the circuit set is
//!   mutable afterwards. Every ledger field the contract will ever use
//!   must be declared up front — splitting moves *circuits* across
//!   transactions, never *state*.
//! - **The maintenance authority key is the single point of control.**
//!   The deploy installs it; every maintenance pass signs with it. Lose
//!   it and the circuit set freezes permanently. The same key is reused
//!   across all passes here — the deploy persists it under the contract
//!   address and the maintenance passes read it back.

use std::sync::Arc;
use std::time::{Duration, Instant};

use moonproof_ledger::base_crypto::time::Timestamp;
use moonproof_ledger::ledger::structure::SingleUpdate;
use moonproof_ledger::onchain_runtime::state::{
    ContractMaintenanceAuthority, ContractState, EntryPointBuf, StateValue,
};
use moonproof_ledger::storage::db::InMemoryDB;
use moonproof_ledger::storage::storage::HashMap as StorageHashMap;
use rand::{CryptoRng, Rng};

use moonproof_runtime::ir::witnesses::Witnesses;
use moonproof_runtime::ir_executable::IrExecutable;

use crate::contract::{deploy_contract, Contract};
use crate::error::{ContractRuntimeError, Result};
use crate::fee_balancing::FeeBalancingConfig;
use crate::maintenance::{build_unproven_maintenance_tx, MaintenanceTxOptions};
use crate::providers::{ErasedProviders, Providers, PublicDataProvider};
use crate::submit_insert_vk_tx::{submit_insert_verifier_keys_tx, SubmitInsertVerifierKeysTxOptions};
use crate::types::{CircuitId, FinalizedTxData};
use crate::unproven_deploy_tx::{create_unproven_deploy_tx, DeployOptions};

mod plan;

pub use plan::{plan_incremental_deploy, CircuitWeight, DeployPlan, PackBudget};

/// Default per-transaction byte budget the planner packs against. Well
/// under the ledger's 1 MiB (`1 << 20`) hard cap so the proof,
/// dust-balancing intent, and serialization framing added after sizing
/// still leave the final transaction within the limit.
pub const DEFAULT_MAX_TX_BYTES: usize = 768 * 1024;

/// The ledger's hard per-transaction byte limit
/// (`TransactionLimits::transaction_byte_limit`). A transaction larger
/// than this is rejected at the well-formedness check. The planner's
/// `max_tx_bytes` must stay at or below this; it defaults well under it
/// ([`DEFAULT_MAX_TX_BYTES`]) to leave proving headroom.
pub const LEDGER_TX_BYTE_LIMIT: usize = 1 << 20;

/// A circuit named in a plan, paired with its verifier key.
///
/// The orchestrator threads these from the zk-config provider into both
/// the planner (which only reads the key length) and the executors
/// (which install the key bytes).
#[derive(Clone)]
pub struct PlannedCircuit {
    pub id: CircuitId,
    pub vk: crate::types::VerifierKey,
}

impl PlannedCircuit {
    /// The planner weight for this circuit — the serialized length of
    /// its verifier key, which is what actually consumes transaction
    /// bytes.
    #[must_use]
    pub fn weight(&self) -> CircuitWeight {
        CircuitWeight {
            id: self.id.clone(),
            vk_bytes: self.vk.as_bytes().len(),
        }
    }
}

/// Fresh dust fee-balancing inputs for one maintenance pass.
pub struct PassFee {
    pub fee_balancing: FeeBalancingConfig,
    /// Chain-tip timestamp for this pass's intent TTL.
    pub current_time: Timestamp,
}

/// Supplies fee-balancing inputs for each maintenance transaction.
///
/// Every pass spends dust, so the same `FeeBalancingConfig` cannot be
/// reused across passes — its `DustState` would double-spend. The
/// orchestrator calls [`PassFees::next_pass`] once before each
/// maintenance transaction; the implementor (the CLI) re-syncs the
/// wallet so each call returns unspent dust and a current chain tip.
#[async_trait::async_trait]
pub trait PassFees: Send + Sync {
    async fn next_pass(&self) -> Result<PassFee>;
}

/// Inputs to [`deploy_contract_incremental`].
pub struct IncrementalDeployOptions<'a> {
    /// The deploy transaction's options. `register_circuits` is
    /// overwritten with the planner's deploy batch — set it to `None`.
    /// `fee_balancing` / `current_time` here apply to the deploy
    /// transaction only; maintenance passes get theirs from
    /// [`IncrementalDeployOptions::pass_fees`].
    pub deploy: DeployOptions,
    /// Every provable circuit and its verifier key. Drives both the
    /// plan (key sizes) and the maintenance inserts (key bytes).
    pub circuits: Vec<PlannedCircuit>,
    /// Per-transaction byte budget the planner packs against. Use
    /// [`DEFAULT_MAX_TX_BYTES`]; must be `<= `[`LEDGER_TX_BYTE_LIMIT`].
    pub max_tx_bytes: usize,
    /// Network id for the maintenance transactions (matches the
    /// deploy's network).
    pub network_id: String,
    /// Fee source for maintenance passes.
    pub pass_fees: &'a dyn PassFees,
    /// How long to wait for the indexer to reflect a landed transaction
    /// before the next pass (the maintenance counter must advance and
    /// inserted circuits must be visible). Defaults to 60s via
    /// [`IncrementalDeployOptions::new`].
    pub sync_timeout: Duration,
}

impl<'a> IncrementalDeployOptions<'a> {
    /// Build options with the default budget and a 60s indexer-sync
    /// timeout.
    #[must_use]
    pub fn new(
        deploy: DeployOptions,
        circuits: Vec<PlannedCircuit>,
        network_id: String,
        pass_fees: &'a dyn PassFees,
    ) -> Self {
        Self {
            deploy,
            circuits,
            max_tx_bytes: DEFAULT_MAX_TX_BYTES,
            network_id,
            pass_fees,
            sync_timeout: Duration::from_mins(1),
        }
    }
}

/// Result of one maintenance pass.
pub struct MaintenancePassResult {
    pub circuits: Vec<CircuitId>,
    pub tx: FinalizedTxData,
}

/// Outcome of an incremental deploy.
pub struct IncrementalDeployOutcome<W: Witnesses + 'static> {
    /// The deployed contract handle (from the deploy transaction).
    pub contract: Contract<W>,
    /// The plan that was executed.
    pub plan: DeployPlan,
    /// One entry per maintenance transaction, in order.
    pub maintenance_passes: Vec<MaintenancePassResult>,
}

const SYNC_POLL_INTERVAL: Duration = Duration::from_secs(2);

/// Deploy a contract across as many transactions as its verifier-key
/// set requires.
///
/// Plans the split ([`plan_incremental_deploy`]) from each circuit's
/// measured key size and the measured deploy / maintenance overheads,
/// deploys the ledger plus the deploy batch in one transaction, then
/// installs each remaining batch with a maintenance transaction —
/// waiting for the indexer to reflect each pass before the next so the
/// maintenance authority counter and circuit set are read fresh.
///
/// The deploy installs the maintenance authority signing key and
/// persists it under the contract address; every maintenance pass signs
/// with that same key (read back from the private-state provider).
///
/// # Errors
///
/// Propagates planning errors, the deploy error, any maintenance-pass
/// submission error, and a timeout if the indexer does not reflect a
/// landed pass within `sync_timeout`.
pub async fn deploy_contract_incremental<W, R>(
    rng: &mut R,
    executable: Arc<IrExecutable<W>>,
    providers: Arc<ErasedProviders>,
    options: IncrementalDeployOptions<'_>,
) -> Result<IncrementalDeployOutcome<W>>
where
    W: Witnesses + 'static,
    R: Rng + CryptoRng,
{
    let IncrementalDeployOptions {
        deploy: deploy_opts,
        circuits,
        max_tx_bytes,
        network_id,
        pass_fees,
        sync_timeout,
    } = options;

    // Plan the split from measured transaction sizes.
    let plan = plan_deploy(
        rng,
        executable.as_ref(),
        providers.as_ref(),
        &deploy_opts,
        &circuits,
        max_tx_bytes,
    )
    .await?;

    // Index the verifier keys by circuit id for the maintenance passes.
    let vk_of = |id: &CircuitId| {
        circuits
            .iter()
            .find(|c| &c.id == id)
            .map(|c| c.vk.clone())
            .expect("planner only emits circuit ids drawn from `circuits`")
    };

    // (1) Deploy pass — ledger state + the deploy batch's verifier keys.
    let mut deploy_opts = deploy_opts;
    deploy_opts.register_circuits = Some(plan.deploy_batch.clone());
    let contract =
        deploy_contract(rng, executable.clone(), providers.clone(), deploy_opts).await?;
    let address = *contract.contract_address();

    // Wait for the indexer to surface the freshly-deployed contract
    // before any maintenance query reads its (initially) empty state.
    if !plan.maintenance_batches.is_empty() {
        wait_for_contract_visible(providers.as_ref(), &address, sync_timeout).await?;
    }

    // (2) Maintenance passes — one transaction per remaining batch.
    let mut maintenance_passes = Vec::with_capacity(plan.maintenance_batches.len());
    for batch in &plan.maintenance_batches {
        // Skip circuits already on-chain so a re-run (after an
        // interruption or a partially-applied batch) is idempotent and
        // never trips the "circuit already defined" guard.
        let missing = filter_absent(providers.as_ref(), &address, batch).await?;
        if missing.is_empty() {
            continue;
        }

        let fee = pass_fees.next_pass().await?;
        let batch_circuits: Vec<(CircuitId, crate::types::VerifierKey)> =
            missing.iter().map(|id| (id.clone(), vk_of(id))).collect();

        let tx = submit_insert_verifier_keys_tx(
            rng,
            providers.as_ref(),
            SubmitInsertVerifierKeysTxOptions {
                contract_address: address,
                circuits: batch_circuits,
                current_time: fee.current_time,
                network_id: network_id.clone(),
                fee_balancing: Some(fee.fee_balancing),
            },
        )
        .await?;

        // Gate the next pass on the indexer reflecting this one — the
        // maintenance counter advances per applied update, and the next
        // submit reads it fresh.
        wait_for_circuits_present(providers.as_ref(), &address, &missing, sync_timeout).await?;

        maintenance_passes.push(MaintenancePassResult {
            circuits: missing,
            tx,
        });
    }

    Ok(IncrementalDeployOutcome {
        contract,
        plan,
        maintenance_passes,
    })
}

/// Plan an incremental deploy: measure the deploy and maintenance
/// transaction overheads, then bin-pack the circuits under
/// `max_tx_bytes`.
///
/// Exposed so callers can preview the split — e.g. `moonproof deploy`
/// uses it to detect a contract that won't fit one transaction and to
/// report how many passes an `--incremental` deploy would take.
///
/// # Errors
///
/// Propagates measurement (tx-build) errors and
/// [`plan_incremental_deploy`] errors.
pub async fn plan_deploy<W>(
    rng: &mut (impl Rng + CryptoRng),
    executable: &IrExecutable<W>,
    providers: &ErasedProviders,
    base: &DeployOptions,
    circuits: &[PlannedCircuit],
    max_tx_bytes: usize,
) -> Result<DeployPlan>
where
    W: Witnesses + 'static,
{
    let deploy_overhead =
        measure_deploy_tx_bytes(rng, executable, providers, base, Some(Vec::new())).await?;
    let maintenance_overhead = match circuits.first() {
        Some(first) => {
            measure_maintenance_overhead(rng, first, &base.network_id, base.current_time)?
        }
        None => 0,
    };
    let weights: Vec<CircuitWeight> = circuits.iter().map(PlannedCircuit::weight).collect();
    plan_incremental_deploy(
        &weights,
        &PackBudget {
            max_tx_bytes,
            deploy_overhead,
            maintenance_overhead,
        },
    )
}

/// Build a deploy transaction for `register_circuits` (all circuits when
/// `None`) and return its serialized size, without fee balancing.
///
/// With `Some(vec![])` this is the fixed deploy overhead (ledger state +
/// authority + intent + framing). With `None` it is the would-be size of
/// a single-shot deploy — what `moonproof deploy` checks against the
/// byte budget before attempting one.
///
/// # Errors
///
/// Propagates tx-build and serialization errors.
pub async fn measure_deploy_tx_bytes<W>(
    rng: &mut (impl Rng + CryptoRng),
    executable: &IrExecutable<W>,
    providers: &ErasedProviders,
    base: &DeployOptions,
    register_circuits: Option<Vec<CircuitId>>,
) -> Result<usize>
where
    W: Witnesses + 'static,
{
    let sizing = DeployOptions {
        constructor_args: base.constructor_args.clone(),
        initial_private_state: base.initial_private_state.clone(),
        signing_key: None,
        additional_coin_enc_public_key_mappings: base
            .additional_coin_enc_public_key_mappings
            .clone(),
        current_time: base.current_time,
        network_id: base.network_id.clone(),
        persistent_state: None,
        // No balancing — we measure the bare deploy and pack under a
        // budget that leaves headroom for the proof added at submit.
        fee_balancing: None,
        register_circuits,
    };
    let unproven = create_unproven_deploy_tx(rng, executable, providers, sizing).await?;
    let bytes = unproven
        .private
        .unproven_tx
        .as_ref()
        .ok_or_else(|| ContractRuntimeError::Provider {
            provider: "measure_deploy_tx_bytes",
            message: "sizing deploy tx was not populated".to_owned(),
        })?
        .to_tagged_bytes()
        .map_err(|e| ContractRuntimeError::Provider {
            provider: "measure_deploy_tx_bytes",
            message: format!("serializing sizing deploy tx: {e}"),
        })?;
    Ok(bytes.len())
}

/// Build a single-circuit maintenance transaction against a synthetic
/// state and return the fixed cost (update framing + signature + intent)
/// with the verifier-key payload subtracted out.
fn measure_maintenance_overhead(
    rng: &mut (impl Rng + CryptoRng),
    sample: &PlannedCircuit,
    network_id: &str,
    current_time: Timestamp,
) -> Result<usize> {
    // A throwaway authority whose committee accepts the signature — the
    // transaction's serialized size is independent of which key signs.
    let sizing_sk = moonproof_ledger::signatures::schnorr_signing_key(&[0x01u8; 32])
        .expect("32 bytes parse into a SigningKey");
    let sizing_state = ContractState::<InMemoryDB>::new(
        StateValue::Null,
        StorageHashMap::new(),
        ContractMaintenanceAuthority {
            committee: vec![moonproof_ledger::signatures::maintenance_verifying_key(&sizing_sk)],
            threshold: 1,
            counter: 0,
        },
    );
    let entry: EntryPointBuf = sample.id.as_str().as_bytes().into();
    let ledger_vk: moonproof_ledger::transient_crypto::proofs::VerifierKey =
        moonproof_ledger::serialize::tagged_deserialize(&mut sample.vk.as_bytes()).map_err(|e| {
            ContractRuntimeError::Deserialize {
                context: "measure_maintenance_overhead::tagged_deserialize(VerifierKey)",
                source: e,
            }
        })?;
    let unproven = build_unproven_maintenance_tx(
        rng,
        MaintenanceTxOptions {
            contract_address: moonproof_ledger::coin_structure::contract::ContractAddress(
                moonproof_ledger::base_crypto::hash::HashOutput([0u8; 32]),
            ),
            on_chain_state: &sizing_state,
            signing_key: &sizing_sk,
            updates: vec![SingleUpdate::VerifierKeyInsert(
                entry,
                moonproof_ledger::versioned_verifier_key(ledger_vk),
            )],
            current_time,
            network_id: network_id.to_owned(),
            fee_balancing: None,
        },
    )?;
    let total = unproven
        .to_tagged_bytes()
        .map_err(|e| ContractRuntimeError::Provider {
            provider: "deploy_contract_incremental",
            message: format!("serializing sizing maintenance tx: {e}"),
        })?
        .len();
    Ok(total.saturating_sub(sample.vk.as_bytes().len()))
}

/// Return the circuits in `batch` that are NOT yet present in the
/// on-chain operations table. Used to make maintenance passes
/// idempotent across re-runs.
async fn filter_absent<C: Providers + ?Sized>(
    providers: &C,
    address: &moonproof_ledger::coin_structure::contract::ContractAddress,
    batch: &[CircuitId],
) -> Result<Vec<CircuitId>> {
    let state = providers
        .public_data()
        .query_contract_state(address, None)
        .await?;
    let Some(state) = state else {
        // No state visible yet — treat everything as absent; the submit
        // path will re-check and the pre-submit query will catch a truly
        // missing contract.
        return Ok(batch.to_vec());
    };
    Ok(batch
        .iter()
        .filter(|id| {
            let entry: EntryPointBuf = id.as_str().as_bytes().into();
            state.operations.get(&entry).is_none()
        })
        .cloned()
        .collect())
}

/// Poll the indexer until a contract state is visible at `address`.
async fn wait_for_contract_visible<C: Providers + ?Sized>(
    providers: &C,
    address: &moonproof_ledger::coin_structure::contract::ContractAddress,
    timeout: Duration,
) -> Result<()> {
    let start = Instant::now();
    loop {
        if providers
            .public_data()
            .query_contract_state(address, None)
            .await?
            .is_some()
        {
            return Ok(());
        }
        if start.elapsed() >= timeout {
            return Err(ContractRuntimeError::Provider {
                provider: "deploy_contract_incremental",
                message: format!(
                    "timed out after {:?} waiting for the indexer to surface deployed contract {}",
                    timeout,
                    moonproof_runtime::state::contract_address_to_hex(address),
                ),
            });
        }
        tokio::time::sleep(SYNC_POLL_INTERVAL).await;
    }
}

/// Poll the indexer until every circuit in `batch` is present in the
/// on-chain operations table — confirming the prior maintenance pass
/// applied and the indexer caught up.
async fn wait_for_circuits_present<C: Providers + ?Sized>(
    providers: &C,
    address: &moonproof_ledger::coin_structure::contract::ContractAddress,
    batch: &[CircuitId],
    timeout: Duration,
) -> Result<()> {
    let start = Instant::now();
    loop {
        if let Some(state) = providers
            .public_data()
            .query_contract_state(address, None)
            .await?
        {
            let all_present = batch.iter().all(|id| {
                let entry: EntryPointBuf = id.as_str().as_bytes().into();
                state.operations.get(&entry).is_some()
            });
            if all_present {
                return Ok(());
            }
        }
        if start.elapsed() >= timeout {
            return Err(ContractRuntimeError::Provider {
                provider: "deploy_contract_incremental",
                message: format!(
                    "timed out after {:?} waiting for the indexer to reflect an inserted batch \
                     ({} circuit(s)) on contract {}",
                    timeout,
                    batch.len(),
                    moonproof_runtime::state::contract_address_to_hex(address),
                ),
            });
        }
        tokio::time::sleep(SYNC_POLL_INTERVAL).await;
    }
}
