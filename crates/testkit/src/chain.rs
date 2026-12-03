//! The in-process chain: deployed contracts, one clock, and snapshots.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};

use moonproof_contracts::types::ContractAddress;
use moonproof_ledger::base_crypto::hash::HashOutput;
use moonproof_ledger::base_crypto::time::Timestamp;
use moonproof_ledger::onchain_runtime::state::{
    ContractMaintenanceAuthority, ContractState, EntryPointBuf,
};
use moonproof_ledger::signatures::{self, SigningKey};
use moonproof_ledger::Db;
use moonproof_runtime::witnesses::WitnessResult;
use moonproof_runtime::{
    CalleeContract, ExecutionTrace, IrCoverageSnapshot, IrExecutable, TraceLevel,
};
use moonproof_runtime_ir::RuntimeValue;
#[cfg(all(feature = "zkir-check", not(feature = "ledger8")))]
use moonproof_simulator::ZkirVerifier;
use moonproof_simulator::{
    diff_ledger, inspect_ledger, CallSample, CircuitProfile, CircuitSimulator, ContractAuditReport,
    DynamicWitnesses, LedgerValue, SimProfiler, StateDiff, WitnessCall, WitnessSnapshot,
    ZkirCheckReport,
};
use sha2::{Digest, Sha256};
use tokio::sync::Mutex;

use crate::account::Account;
use crate::artifact::Artifact;
use crate::audit::{
    audit_trace_against_public_data, ExposureFinding, PrivacyAudit, PrivacyAuditMode,
};
use crate::coverage::{Coverage, Outcome};
use crate::effects::{self, BalanceChange, CallEffects, Holder, Token};
use crate::error::{Error, Result};
use crate::events::Event;
use crate::invariant::ChainInvariantSuite;

/// The witnesses a contract's circuits call into, supplied by the host
/// (a JavaScript object of functions, a Rust implementation).
pub type Witnesses = Arc<dyn moonproof_runtime::witnesses::Witnesses>;

/// The block time a chain starts at: fixed, so a test that reads the
/// clock sees the same value on every run.
const GENESIS_TIME_SECS: u64 = 1_767_225_600;

/// Witness provider that checks dynamic test overrides first and falls back to
/// the host-supplied [`Witnesses`] callback, recording both into one call log.
#[derive(Clone)]
pub(crate) struct LayeredWitnesses {
    overrides: DynamicWitnesses,
    fallback: Witnesses,
}

impl LayeredWitnesses {
    pub(crate) fn new(fallback: Witnesses) -> Self {
        Self {
            overrides: DynamicWitnesses::new(),
            fallback,
        }
    }

    pub(crate) fn overrides(&self) -> &DynamicWitnesses {
        &self.overrides
    }
}

impl std::fmt::Debug for LayeredWitnesses {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LayeredWitnesses")
            .field("overrides", &self.overrides)
            .field("fallback", &self.fallback)
            .finish()
    }
}

impl moonproof_runtime::witnesses::Witnesses for LayeredWitnesses {
    fn invoke(
        &self,
        witness_name: &str,
        args: &RuntimeValue,
        private_state: &RuntimeValue,
    ) -> moonproof_runtime::ir::error::Result<WitnessResult> {
        if let Some(res) = self.overrides.try_invoke(witness_name, args, private_state) {
            return res;
        }
        let res = self.fallback.invoke(witness_name, args, private_state)?;
        self.overrides.record_external_call(WitnessCall {
            name: witness_name.to_owned(),
            args: args.clone(),
            observed: res.observed.clone(),
            next_private_state: res.next_private_state.clone(),
        });
        Ok(res)
    }
}

/// Per-contract structured ledger state diff returned by
/// [`Chain::call_with_diff`], [`Chain::diff_since`], [`CallOutcome::state_diffs`],
/// and invariant failure reports.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct ContractStateDiff {
    /// Name of the contract artifact.
    pub contract_name: String,
    /// Hex-encoded contract address.
    pub contract_address: String,
    /// Per-field additions, removals, and modifications.
    pub diff: StateDiff,
}

impl ContractStateDiff {
    /// Returns `true` when no ledger field changed on this contract.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.diff.is_empty()
    }

    /// Render a crisp Foundry-style diff header and field delta lines.
    #[must_use]
    pub fn pretty(&self) -> String {
        let mut out = format!("{} ({}):\n", self.contract_name, self.contract_address);
        for line in self.diff.pretty().lines() {
            out.push_str("  ");
            out.push_str(line);
            out.push('\n');
        }
        out.trim_end_matches('\n').to_owned()
    }
}

impl std::fmt::Display for ContractStateDiff {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.pretty())
    }
}

/// Calls that land on a chain together, or not at all.
#[derive(Debug, PartialEq, Eq)]
pub struct Batch(u64);

impl Batch {
    #[must_use]
    pub fn id(&self) -> u64 {
        self.0
    }

    #[must_use]
    pub fn from_id(id: u64) -> Self {
        Self(id)
    }
}

/// A contract deployed on a [`Chain`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ContractId(usize);

impl ContractId {
    /// The contract's position on its chain, for a host that hands ids
    /// across a language boundary.
    #[must_use]
    pub fn index(self) -> usize {
        self.0
    }

    /// The id a host handed back by its position.
    #[must_use]
    pub fn from_index(index: usize) -> Self {
        Self(index)
    }
}

impl std::fmt::Display for ContractId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "#{}", self.0)
    }
}

/// A saved chain state that [`Chain::revert`] returns to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Snapshot(u64);

impl Snapshot {
    /// The number identifying the snapshot on its chain.
    #[must_use]
    pub fn id(self) -> u64 {
        self.0
    }

    /// The snapshot a host handed back by its number.
    #[must_use]
    pub fn from_id(id: u64) -> Self {
        Self(id)
    }
}

/// What a circuit call returned and did.
#[derive(Debug, Clone)]
pub struct CallOutcome {
    /// The circuit's return value; `Null` for a circuit returning `[]`.
    pub result: RuntimeValue,
    /// What it claimed and moved, as the ledger would check it.
    pub effects: CallEffects,
    /// What it emitted, in order.
    pub events: Vec<Event>,
    /// Each call it made to another contract, in order.
    pub calls: Vec<CalleeOutcome>,
    /// The balances it changed, across every contract it reached.
    pub balance_changes: Vec<BalanceChange>,
    /// Everything the call puts on chain, serialized: each contract call's
    /// public transcript (pushed values and path keys), the values it
    /// read back and its effects. A value appearing in these bytes is
    /// disclosed by the call.
    pub public_data: Vec<u8>,
    /// The transaction that carried the call, on a network.
    pub submitted: Option<Submitted>,
    /// Structured IR execution trace captured when tracing is enabled on the
    /// chain (`MOONPROOF_TRACE` or [`Chain::with_trace_level`]).
    pub trace: Option<ExecutionTrace>,
    /// Witness values whose bytes appeared in `public_data` when privacy
    /// auditing is enabled (`MOONPROOF_PRIVACY_AUDIT` or
    /// [`Chain::with_privacy_audit_mode`]).
    pub exposure_findings: Vec<ExposureFinding>,
    /// Live ZKIR v3.2 verification reports collected for the root and callee
    /// frames when ZKIR checking is enabled on the chain.
    pub zkir_reports: Vec<ZkirCheckReport>,
    /// Per-contract structured ledger state diffs produced by this call.
    pub state_diffs: Vec<ContractStateDiff>,
}

/// A transaction a network accepted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Submitted {
    pub tx_hash: String,
    pub block_height: u64,
}

/// The contracts a call tree ran, by name: its root and each callee.
struct CallNames {
    root: String,
    callees: Vec<String>,
}

/// A call one contract made to another.
#[derive(Debug, Clone)]
pub struct CalleeOutcome {
    /// The callee's address.
    pub contract: [u8; 32],
    pub circuit: String,
    pub effects: CallEffects,
}

/// A handle on a contract: the deployment itself, or a join of it with
/// witnesses and private state of its own. The deployment's simulator
/// holds the contract's state; a join's is brought up to date before it
/// runs and written back after.
struct Deployed {
    artifact: Artifact,
    sim: CircuitSimulator<LayeredWitnesses>,
    witnesses: DynamicWitnesses,
    /// The deployment this handle is on: its own index for a deploy.
    on: usize,
    /// The key this chain signs the contract's maintenance with, on the
    /// deployment's handle; replacing the authority replaces it.
    authority: Option<SigningKey>,
    #[cfg(all(feature = "zkir-check", not(feature = "ledger8")))]
    zkir_verifier: Option<Arc<ZkirVerifier>>,
}

#[derive(Clone)]
struct SavedContract {
    sim: moonproof_simulator::Snapshot,
    witnesses: WitnessSnapshot,
    authority: Option<SigningKey>,
    artifact: Artifact,
    address: String,
    on: usize,
}

struct Saved {
    now: Timestamp,
    contracts: Vec<SavedContract>,
    accounts: Balances,
    one_shot_prank: Option<Account>,
    persistent_prank: Option<Account>,
}

/// Users' unshielded balances, by user address.
type Balances = BTreeMap<[u8; 32], BTreeMap<Token, u128>>;

/// A batch's view of the chain: every contract and user balance as its
/// calls left them, and which of them those calls changed.
struct Working {
    contracts: Vec<(moonproof_simulator::Snapshot, WitnessSnapshot)>,
    accounts: Balances,
    touched: BTreeSet<usize>,
    users: BTreeSet<[u8; 32]>,
}

struct State {
    now: Timestamp,
    contracts: Vec<Deployed>,
    accounts: Balances,
    snapshots: BTreeMap<u64, Saved>,
    next_snapshot: u64,
    batches: BTreeMap<u64, Working>,
    next_batch: u64,
    one_shot_prank: Option<Account>,
    persistent_prank: Option<Account>,
    profiler: SimProfiler,
}

/// An in-process chain: contracts execute their circuits directly
/// against their ledger state, without proofs, fees or a node.
///
/// Calls are atomic: a circuit that fails leaves its contract's state as
/// it was. One clock governs every contract; [`Self::advance`] moves it.
pub struct Chain {
    state: Mutex<State>,
    coverage: Option<Arc<Coverage>>,
    flush_coverage_on_drop: bool,
    trace_level: TraceLevel,
    privacy_audit: PrivacyAuditMode,
    audit: Option<Arc<PrivacyAudit>>,
    flush_audit_on_drop: bool,
    zkir_check: AtomicBool,
}

impl Drop for Chain {
    fn drop(&mut self) {
        if self.flush_coverage_on_drop {
            if let (Some(cov), Some(dir)) = (&self.coverage, env_dir("MOONPROOF_COVERAGE_OUT")) {
                let _ = cov.write_to(&dir);
            }
        }
        if self.flush_audit_on_drop {
            if let (Some(audit), Some(dir)) = (&self.audit, env_dir("MOONPROOF_AUDIT_OUT")) {
                let _ = audit.write_to(&dir);
            }
        }
    }
}

fn env_dir(var: &str) -> Option<PathBuf> {
    std::env::var(var)
        .ok()
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

fn process_coverage() -> Arc<Coverage> {
    static COV: OnceLock<Arc<Coverage>> = OnceLock::new();
    Arc::clone(COV.get_or_init(|| Arc::new(Coverage::default())))
}

fn process_audit() -> Arc<PrivacyAudit> {
    static AUDIT: OnceLock<Arc<PrivacyAudit>> = OnceLock::new();
    Arc::clone(AUDIT.get_or_init(|| Arc::new(PrivacyAudit::from_env_allowlist())))
}

impl Default for Chain {
    fn default() -> Self {
        Self::simulator()
    }
}

impl std::fmt::Debug for Chain {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Chain").finish_non_exhaustive()
    }
}

impl Chain {
    #[must_use]
    pub fn simulator() -> Self {
        let privacy_audit = PrivacyAuditMode::from_env();
        let cov_from_env = env_dir("MOONPROOF_COVERAGE_OUT").is_some();
        let audit_dir_set = env_dir("MOONPROOF_AUDIT_OUT").is_some();
        let audit_from_env = privacy_audit.is_enabled() || audit_dir_set;
        Self {
            coverage: cov_from_env.then(process_coverage),
            flush_coverage_on_drop: cov_from_env,
            trace_level: TraceLevel::from_env(),
            privacy_audit: if audit_dir_set && !privacy_audit.is_enabled() {
                PrivacyAuditMode::Report
            } else {
                privacy_audit
            },
            audit: audit_from_env.then(process_audit),
            flush_audit_on_drop: audit_dir_set,
            zkir_check: AtomicBool::new(false),
            state: Mutex::new(State {
                now: Timestamp::from_secs(GENESIS_TIME_SECS),
                contracts: Vec::new(),
                accounts: BTreeMap::new(),
                snapshots: BTreeMap::new(),
                next_snapshot: 1,
                batches: BTreeMap::new(),
                next_batch: 1,
                one_shot_prank: None,
                persistent_prank: None,
                profiler: SimProfiler::new(),
            }),
        }
    }

    /// Enable or disable live ZKIR v3.2 verification after every circuit call
    /// (builder form).
    #[must_use]
    pub fn with_zkir_check(self, enabled: bool) -> Self {
        #[cfg(all(feature = "zkir-check", not(feature = "ledger8")))]
        self.zkir_check.store(enabled, Ordering::Relaxed);
        #[cfg(not(all(feature = "zkir-check", not(feature = "ledger8"))))]
        let _ = enabled;
        self
    }

    /// Enable or disable live ZKIR v3.2 verification on subsequent calls.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Unsupported`] when `enabled` is `true` on a build
    /// compiled without `zkir-check` or against `ledger8`.
    pub fn set_zkir_check(&self, enabled: bool) -> Result<()> {
        #[cfg(all(feature = "zkir-check", not(feature = "ledger8")))]
        {
            self.zkir_check.store(enabled, Ordering::Relaxed);
            Ok(())
        }
        #[cfg(not(all(feature = "zkir-check", not(feature = "ledger8"))))]
        {
            if enabled {
                return Err(Error::Unsupported {
                    operation: "set_zkir_check",
                    chain: "simulator".to_owned(),
                });
            }
            self.zkir_check.store(false, Ordering::Relaxed);
            Ok(())
        }
    }

    /// Whether live ZKIR v3.2 verification is currently enabled on this chain.
    #[must_use]
    pub fn zkir_check_enabled(&self) -> bool {
        self.zkir_check.load(Ordering::Relaxed)
    }

    /// The chain, counting every deploy and call into `coverage`.
    #[must_use]
    pub fn with_coverage(mut self, coverage: Arc<Coverage>) -> Self {
        self.coverage = Some(coverage);
        self.flush_coverage_on_drop = false;
        self
    }

    /// Enable or disable full execution tracing to stderr (also controlled by
    /// `MOONPROOF_TRACE`).
    #[must_use]
    pub fn with_trace(mut self, enabled: bool) -> Self {
        self.trace_level = if enabled {
            TraceLevel::Full
        } else {
            TraceLevel::Off
        };
        self
    }

    /// Set the IR execution trace verbosity (`Off`, `Calls`, or `Full`).
    #[must_use]
    pub fn with_trace_level(mut self, level: TraceLevel) -> Self {
        self.trace_level = level;
        self
    }

    /// Enable or disable strict witness privacy-leak auditing after every
    /// circuit call (also controlled by `MOONPROOF_PRIVACY_AUDIT`).
    #[must_use]
    pub fn with_privacy_audit(mut self, enabled: bool) -> Self {
        self.privacy_audit = if enabled {
            PrivacyAuditMode::Fail
        } else {
            PrivacyAuditMode::Off
        };
        self
    }

    /// Configure the witness privacy-audit mode (`Off`, `Report`, or `Fail`).
    #[must_use]
    pub fn with_privacy_audit_mode(mut self, mode: PrivacyAuditMode) -> Self {
        self.privacy_audit = mode;
        self
    }

    /// Attach a shared [`PrivacyAudit`] accumulator (with optional allowlisted
    /// disclosures and multi-process reporting).
    #[must_use]
    pub fn with_audit(mut self, audit: Arc<PrivacyAudit>) -> Self {
        if !self.privacy_audit.is_enabled() {
            self.privacy_audit = PrivacyAuditMode::Report;
        }
        self.audit = Some(audit);
        self.flush_audit_on_drop = false;
        self
    }

    /// Borrow the attached [`PrivacyAudit`] accumulator, if any.
    #[must_use]
    pub fn audit(&self) -> Option<&Arc<PrivacyAudit>> {
        self.audit.as_ref()
    }

    fn effective_trace_level(&self) -> TraceLevel {
        if self.privacy_audit.is_enabled() {
            // Privacy auditing inspects witness observations recorded by the
            // interpreter, which requires full trace capture during execution.
            TraceLevel::Full
        } else {
            self.trace_level
        }
    }

    /// Deploy `artifact`, running its constructor with `args` as
    /// `deployer`, with `witnesses` serving its circuits and
    /// `private_state` as its starting private state.
    ///
    /// # Errors
    ///
    /// When the IR does not load or the constructor fails.
    pub async fn deploy(
        &self,
        artifact: &Artifact,
        args: RuntimeValue,
        witnesses: Witnesses,
        private_state: RuntimeValue,
        deployer: &Account,
    ) -> Result<ContractId> {
        let fail = |message: String| Error::Deploy {
            contract: artifact.name().to_owned(),
            message,
        };
        let layered = LayeredWitnesses::new(witnesses);
        let dynamic_witnesses = layered.overrides().clone();
        let executable = IrExecutable::new(Arc::clone(artifact.ir()), Arc::new(layered))
            .with_contract_name(artifact.name())
            .with_verifier_keys(artifact.verifier_keys().clone());
        let mut state = self.state.lock().await;
        let id = ContractId(state.contracts.len());
        let address = address_for(artifact.name(), id);
        let mut sim = CircuitSimulator::deploy_as(
            Arc::new(executable),
            args,
            deployer.coin_public_key(),
            private_state,
            state.now,
        )
        .await
        .map_err(|e| fail(e.to_string()))?
        .with_address(address);
        // A network deploy makes the deployer's key the contract's
        // maintenance committee, as the constructor's state does not.
        let authority = authority_for(&address).map_err(fail)?;
        let mut initial = sim.contract_state().clone();
        initial.maintenance_authority = ContractMaintenanceAuthority {
            committee: vec![signatures::maintenance_verifying_key(&authority)],
            threshold: 1,
            counter: 0,
        };
        sim.set_contract_state(initial);
        state.contracts.push(Deployed {
            artifact: artifact.clone(),
            sim,
            witnesses: dynamic_witnesses,
            on: id.0,
            authority: Some(authority),
            #[cfg(all(feature = "zkir-check", not(feature = "ledger8")))]
            zkir_verifier: None,
        });
        if let Some(coverage) = &self.coverage {
            coverage.deployed(artifact);
        }
        Ok(id)
    }

    /// Join the contract deployed at `address` as compiled into
    /// `artifact`, with `witnesses` of its own serving its circuits from
    /// `private_state`. Calls through either handle act on the one
    /// contract.
    ///
    /// # Errors
    ///
    /// When no contract is deployed at `address`, or its circuits are not
    /// the ones `artifact` declares (a missing circuit or another
    /// verifier key).
    pub async fn join(
        &self,
        artifact: &Artifact,
        address: [u8; 32],
        witnesses: Witnesses,
        private_state: RuntimeValue,
    ) -> Result<ContractId> {
        let fail = |message: String| Error::Join {
            contract: artifact.name().to_owned(),
            address: effects::hex(&address),
            message,
        };
        let mut state = self.state.lock().await;
        let on = state
            .contracts
            .iter()
            .enumerate()
            .position(|(i, d)| d.on == i && d.sim.contract_address().0 .0 == address)
            .ok_or_else(|| fail("no contract is deployed there on this chain".to_owned()))?;
        let deployed = &state.contracts[on];
        matches_artifact(artifact, deployed.sim.contract_state()).map_err(fail)?;
        let layered = LayeredWitnesses::new(witnesses);
        let dynamic_witnesses = layered.overrides().clone();
        let executable = IrExecutable::new(Arc::clone(artifact.ir()), Arc::new(layered))
            .with_contract_name(artifact.name())
            .with_verifier_keys(artifact.verifier_keys().clone());
        let sim = CircuitSimulator::from_state(
            Arc::new(executable),
            deployed.sim.contract_state().clone(),
            *deployed.sim.contract_address(),
            private_state,
            deployed.sim.coin_public_key(),
        );
        let id = ContractId(state.contracts.len());
        state.contracts.push(Deployed {
            artifact: artifact.clone(),
            sim,
            witnesses: dynamic_witnesses,
            on,
            authority: None,
            #[cfg(all(feature = "zkir-check", not(feature = "ledger8")))]
            zkir_verifier: None,
        });
        Ok(id)
    }

    /// Call `circuit` of contract `id` with `args` as `caller`. `args` is
    /// `Null` for a circuit taking none, the value itself for one taking
    /// one, and an array for several.
    ///
    /// # Errors
    ///
    /// When the contract has no such circuit, or the circuit's execution
    /// fails (an `assert` that does not hold); the contract's state is
    /// then unchanged.
    pub async fn call(
        &self,
        id: ContractId,
        circuit: &str,
        args: RuntimeValue,
        caller: &Account,
    ) -> Result<CallOutcome> {
        let mut state = self.state.lock().await;
        let trace_level = self.effective_trace_level();
        let collect_cov = self.coverage.is_some();
        let zkir_check = self.zkir_check_enabled();
        let (ran, diag) = call_tree(
            &mut state,
            id,
            circuit,
            args,
            caller,
            trace_level,
            collect_cov,
            zkir_check,
        )
        .await;
        self.record(circuit, ran, &diag)
    }

    /// Call `circuit` of contract `id` and return both its [`CallOutcome`] and
    /// the structured per-contract [`ContractStateDiff`]s for every contract
    /// whose ledger changed.
    ///
    /// # Errors
    ///
    /// Same as [`Self::call`].
    pub async fn call_with_diff(
        &self,
        id: ContractId,
        circuit: &str,
        args: RuntimeValue,
        caller: &Account,
    ) -> Result<(CallOutcome, Vec<ContractStateDiff>)> {
        let outcome = self.call(id, circuit, args, caller).await?;
        let diffs = outcome.state_diffs.clone();
        Ok((outcome, diffs))
    }

    /// Start a batch: calls made in it with [`Self::call_in`] see each
    /// other's effects at once and land in the chain together when it is
    /// committed, or not at all.
    pub async fn begin_batch(&self) -> Batch {
        let mut state = self.state.lock().await;
        let id = state.next_batch;
        state.next_batch += 1;
        let working = Working {
            contracts: state
                .contracts
                .iter()
                .map(|d| (d.sim.snapshot(), d.witnesses.snapshot()))
                .collect(),
            accounts: state.accounts.clone(),
            touched: BTreeSet::new(),
            users: BTreeSet::new(),
        };
        state.batches.insert(id, working);
        Batch(id)
    }

    /// Call `circuit` of contract `id` within `batch`: against the chain
    /// as the batch's earlier calls left it, the chain itself unchanged
    /// until the batch is committed.
    ///
    /// # Errors
    ///
    /// As [`Self::call`], and when `batch` is not open on this chain.
    pub async fn call_in(
        &self,
        batch: &Batch,
        id: ContractId,
        circuit: &str,
        args: RuntimeValue,
        caller: &Account,
    ) -> Result<CallOutcome> {
        let mut state = self.state.lock().await;
        let mut working = state
            .batches
            .remove(&batch.0)
            .ok_or(Error::UnknownBatch(batch.0))?;
        let live: Vec<(moonproof_simulator::Snapshot, WitnessSnapshot)> = state
            .contracts
            .iter()
            .map(|d| (d.sim.snapshot(), d.witnesses.snapshot()))
            .collect();
        let live_accounts = std::mem::replace(&mut state.accounts, working.accounts.clone());
        working
            .contracts
            .extend(live[working.contracts.len()..].iter().cloned());
        for (deployed, (snapshot, wsnap)) in state.contracts.iter_mut().zip(&working.contracts) {
            deployed.sim.revert_to(snapshot.clone());
            deployed.witnesses.revert_to(wsnap.clone());
        }
        let trace_level = self.effective_trace_level();
        let collect_cov = self.coverage.is_some();
        let zkir_check = self.zkir_check_enabled();
        let (ran, diag) = call_tree(
            &mut state,
            id,
            circuit,
            args,
            caller,
            trace_level,
            collect_cov,
            zkir_check,
        )
        .await;
        if let Ok((outcome, _)) = &ran {
            working.touched.insert(id.0);
            working.touched.insert(state.contracts[id.0].on);
            let addresses = outcome.calls.iter().map(|c| c.contract).chain(
                outcome
                    .balance_changes
                    .iter()
                    .filter_map(|change| match change.holder {
                        Holder::Contract(address) => Some(address),
                        Holder::User(_) => None,
                    }),
            );
            for address in addresses {
                if let Some(i) = deployment_at(&state.contracts, address) {
                    working.touched.insert(i);
                }
            }
            working
                .users
                .extend(
                    outcome
                        .balance_changes
                        .iter()
                        .filter_map(|change| match change.holder {
                            Holder::User(user) => Some(user),
                            Holder::Contract(_) => None,
                        }),
                );
            working.contracts = state
                .contracts
                .iter()
                .map(|d| (d.sim.snapshot(), d.witnesses.snapshot()))
                .collect();
            working.accounts = state.accounts.clone();
        }
        for (deployed, (snapshot, wsnap)) in state.contracts.iter_mut().zip(live) {
            deployed.sim.revert_to(snapshot);
            deployed.witnesses.revert_to(wsnap);
        }
        state.accounts = live_accounts;
        state.batches.insert(batch.0, working);
        drop(state);
        self.record(circuit, ran, &diag)
    }

    /// Land `batch`'s calls in the chain: every contract and balance they
    /// changed takes the state the batch left it in.
    ///
    /// # Errors
    ///
    /// When `batch` is not open on this chain.
    pub async fn commit_batch(&self, batch: Batch) -> Result<()> {
        let mut state = self.state.lock().await;
        let working = state
            .batches
            .remove(&batch.0)
            .ok_or(Error::UnknownBatch(batch.0))?;
        for i in working.touched {
            if let (Some(deployed), Some((snapshot, wsnap))) =
                (state.contracts.get_mut(i), working.contracts.get(i))
            {
                deployed.sim.revert_to(snapshot.clone());
                deployed.witnesses.revert_to(wsnap.clone());
            }
        }
        for user in working.users {
            match working.accounts.get(&user) {
                Some(tokens) => state.accounts.insert(user, tokens.clone()),
                None => state.accounts.remove(&user),
            };
        }
        Ok(())
    }

    /// Drop `batch`: none of its calls land.
    ///
    /// # Errors
    ///
    /// When `batch` is not open on this chain.
    pub async fn abort_batch(&self, batch: Batch) -> Result<()> {
        let mut state = self.state.lock().await;
        state
            .batches
            .remove(&batch.0)
            .ok_or(Error::UnknownBatch(batch.0))?;
        Ok(())
    }

    fn record(
        &self,
        circuit: &str,
        ran: Result<(CallOutcome, CallNames)>,
        diag: &CallDiagnostics,
    ) -> Result<CallOutcome> {
        if let Some(coverage) = &self.coverage {
            match &ran {
                Ok((outcome, names)) => {
                    coverage.record(&names.root, circuit, Outcome::Succeeded);
                    for (call, name) in outcome.calls.iter().zip(&names.callees) {
                        coverage.record(name, &call.circuit, Outcome::Succeeded);
                    }
                }
                Err(Error::Reverted { contract, .. }) => {
                    coverage.record(contract, circuit, Outcome::Reverted);
                }
                Err(Error::Call { contract, .. }) => {
                    coverage.record(contract, circuit, Outcome::Failed);
                }
                Err(_) => {}
            }
            if let Some((contract, snap)) = &diag.ir_coverage {
                coverage.record_ir(contract, snap);
            }
        }

        if self.trace_level.is_enabled() {
            match &ran {
                Ok((outcome, _)) => {
                    if let Some(trace) = &outcome.trace {
                        eprint!("{}", trace.render());
                    }
                }
                Err(err) => {
                    if let Some(trace) = diag.err_trace.as_ref() {
                        eprint!("{}", trace.render());
                    } else {
                        eprintln!("[trace] {circuit} -> err: {err}");
                    }
                }
            }
        }

        let (mut outcome, names) = ran?;
        if self.privacy_audit.is_enabled() {
            let findings = match (&outcome.trace, &self.audit) {
                (Some(trace), Some(audit)) => audit.record_trace(trace, &outcome.public_data),
                (Some(trace), None) => {
                    audit_trace_against_public_data(trace, &outcome.public_data, &BTreeSet::new())
                }
                (None, _) => Vec::new(),
            };
            outcome.exposure_findings = findings;
            if self.privacy_audit == PrivacyAuditMode::Fail {
                if let Some(first) = outcome.exposure_findings.first() {
                    return Err(Error::Call {
                        contract: names.root,
                        circuit: circuit.to_owned(),
                        message: format!(
                            "privacy leak detected: witness `{}` ({} significant bytes) appeared in public transcript",
                            first.field_path, first.significant_bytes
                        ),
                    });
                }
            }
        }
        if !self.trace_level.is_enabled() {
            // Trace was captured solely for privacy auditing; keep CallOutcome.trace
            // unset when the caller did not request tracing.
            outcome.trace = None;
        }
        Ok(outcome)
    }
}

#[derive(Default)]
struct CallDiagnostics {
    err_trace: Option<ExecutionTrace>,
    ir_coverage: Option<(String, IrCoverageSnapshot)>,
}

struct Stopwatch {
    #[cfg(not(target_arch = "wasm32"))]
    started: std::time::Instant,
}

impl Stopwatch {
    fn start() -> Self {
        Self {
            #[cfg(not(target_arch = "wasm32"))]
            started: std::time::Instant::now(),
        }
    }

    fn elapsed(&self) -> std::time::Duration {
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.started.elapsed()
        }
        #[cfg(target_arch = "wasm32")]
        {
            std::time::Duration::ZERO
        }
    }
}

struct VerifiedCallTree {
    reports: Vec<ZkirCheckReport>,
    root_stats: Option<(usize, u32)>,
    callee_stats: Vec<Option<(usize, u32)>>,
}

#[cfg(all(feature = "zkir-check", not(feature = "ledger8")))]
fn get_or_compile_verifier(deployed: &mut Deployed) -> Result<Arc<ZkirVerifier>> {
    if let Some(verifier) = &deployed.zkir_verifier {
        return Ok(Arc::clone(verifier));
    }
    let compiled =
        Arc::new(
            ZkirVerifier::compile(deployed.artifact.ir()).map_err(|e| Error::Verify {
                contract: deployed.artifact.name().to_owned(),
                message: e.to_string(),
            })?,
        );
    deployed.zkir_verifier = Some(Arc::clone(&compiled));
    Ok(compiled)
}

#[cfg(all(feature = "zkir-check", not(feature = "ledger8")))]
fn verify_call_tree(
    contracts: &mut [Deployed],
    root_on: usize,
    root_circuit: &str,
    tree: &moonproof_runtime::CallTreeResult,
    callees: &HashMap<ContractAddress, (usize, CalleeContract)>,
    zkir_check: bool,
) -> Result<VerifiedCallTree> {
    if !zkir_check {
        return Ok(VerifiedCallTree {
            reports: Vec::new(),
            root_stats: None,
            callee_stats: vec![None; tree.callees.len()],
        });
    }

    let mut reports = Vec::with_capacity(1 + tree.callees.len());

    let root_provable = contracts[root_on]
        .artifact
        .circuits()
        .iter()
        .any(|c| c.exported && c.proof && c.name == root_circuit);
    let root_stats = if root_provable {
        let verifier = get_or_compile_verifier(&mut contracts[root_on])?;
        let report = verifier
            .verify_call(root_circuit, &tree.root)
            .map_err(|e| Error::Verify {
                contract: contracts[root_on].artifact.name().to_owned(),
                message: e.to_string(),
            })?;
        let stats = (report.instruction_count, report.halo2_k);
        reports.push(report);
        Some(stats)
    } else {
        None
    };

    let mut callee_stats = Vec::with_capacity(tree.callees.len());
    for call in &tree.callees {
        if let Some((idx, _)) = callees.get(&call.contract_address) {
            let idx = *idx;
            let provable = contracts[idx]
                .artifact
                .circuits()
                .iter()
                .any(|c| c.exported && c.proof && c.name == call.circuit_id);
            if provable {
                let verifier = get_or_compile_verifier(&mut contracts[idx])?;
                let report = verifier
                    .verify_callee_call(call)
                    .map_err(|e| Error::Verify {
                        contract: contracts[idx].artifact.name().to_owned(),
                        message: e.to_string(),
                    })?;
                let stats = (report.instruction_count, report.halo2_k);
                reports.push(report);
                callee_stats.push(Some(stats));
            } else {
                callee_stats.push(None);
            }
        } else {
            callee_stats.push(None);
        }
    }

    Ok(VerifiedCallTree {
        reports,
        root_stats,
        callee_stats,
    })
}

#[cfg(not(all(feature = "zkir-check", not(feature = "ledger8"))))]
#[allow(clippy::unnecessary_wraps)]
fn verify_call_tree(
    _contracts: &mut [Deployed],
    _root_on: usize,
    _root_circuit: &str,
    tree: &moonproof_runtime::CallTreeResult,
    _callees: &HashMap<ContractAddress, (usize, CalleeContract)>,
    _zkir_check: bool,
) -> Result<VerifiedCallTree> {
    Ok(VerifiedCallTree {
        reports: Vec::new(),
        root_stats: None,
        callee_stats: vec![None; tree.callees.len()],
    })
}

#[allow(clippy::too_many_lines, clippy::too_many_arguments)]
async fn call_tree(
    state: &mut State,
    id: ContractId,
    circuit: &str,
    args: RuntimeValue,
    caller: &Account,
    trace_level: TraceLevel,
    collect_ir_coverage: bool,
    zkir_check: bool,
) -> (Result<(CallOutcome, CallNames)>, CallDiagnostics) {
    let State {
        now,
        contracts,
        accounts,
        one_shot_prank,
        persistent_prank,
        profiler,
        ..
    } = state;
    let on = match contracts.get(id.0) {
        Some(deployed) => deployed.on,
        None => {
            return (
                Err(Error::UnknownContractId(id.to_string())),
                CallDiagnostics::default(),
            )
        }
    };
    let name = contracts[id.0].artifact.name().to_owned();
    if let Err(err) = contracts[id.0].artifact.circuit(circuit) {
        return (Err(err), CallDiagnostics::default());
    }
    let fail = |message: String| Error::Call {
        contract: name.clone(),
        circuit: circuit.to_owned(),
        message,
    };
    if !has_operation(contracts[on].sim.contract_state(), circuit) {
        return (
            Err(fail(format!(
                "operation `{circuit}` has no verifier key on chain, so the ledger rejects the call"
            ))),
            CallDiagnostics::default(),
        );
    }
    let effective_caller = one_shot_prank
        .take()
        .or_else(|| persistent_prank.clone())
        .unwrap_or_else(|| caller.clone());

    let callees = callees_of(contracts, on);
    let before: Vec<(moonproof_simulator::Snapshot, WitnessSnapshot)> = contracts
        .iter()
        .map(|d| (d.sim.snapshot(), d.witnesses.snapshot()))
        .collect();
    let restore = |contracts: &mut Vec<Deployed>| {
        for (deployed, (snapshot, wsnap)) in contracts.iter_mut().zip(&before) {
            deployed.sim.revert_to(snapshot.clone());
            deployed.witnesses.revert_to(wsnap.clone());
        }
    };

    sync_handle(contracts, id.0, on);
    let deployed = &mut contracts[id.0];
    deployed.sim.prank(effective_caller.coin_public_key());
    deployed.sim.warp(*now);
    deployed.sim.set_trace_level(trace_level);
    deployed.sim.set_ir_coverage(collect_ir_coverage);
    let timer = Stopwatch::start();
    let tree = match deployed
        .sim
        .call_tree(circuit, args, &|address| {
            callees.get(address).map(|(_, c)| c.clone())
        })
        .await
    {
        Ok(tree) => tree,
        Err(e) => {
            let elapsed = timer.elapsed();
            let err_trace = deployed.sim.last_trace().cloned();
            let ir_coverage = deployed
                .sim
                .take_last_ir_coverage()
                .map(|snap| (name.clone(), snap));
            restore(contracts);
            profiler.record_failure(&name, circuit, elapsed);
            let mapped = match e {
                moonproof_simulator::SimulatorError::Reverted { reason, .. } => Error::Reverted {
                    contract: name.clone(),
                    circuit: circuit.to_owned(),
                    reason,
                },
                other => fail(other.to_string()),
            };
            return (
                Err(mapped),
                CallDiagnostics {
                    err_trace,
                    ir_coverage,
                },
            );
        }
    };
    let elapsed = timer.elapsed();
    let ir_coverage = deployed
        .sim
        .take_last_ir_coverage()
        .map(|snap| (name.clone(), snap));
    let root_address = *deployed.sim.contract_address();

    // Verify live ZKIR v3.2 transcripts across root & provable callees before
    // committing any state.
    let verified = match verify_call_tree(contracts, on, circuit, &tree, &callees, zkir_check) {
        Ok(v) => v,
        Err(err) => {
            restore(contracts);
            profiler.record_failure(&name, circuit, elapsed);
            return (
                Err(err),
                CallDiagnostics {
                    err_trace: tree.root.trace,
                    ir_coverage,
                },
            );
        }
    };

    sync_handle(contracts, on, id.0);
    for call in &tree.callees {
        if let Some((i, _)) = callees.get(&call.contract_address) {
            contracts[*i]
                .sim
                .set_contract_state(call.next_contract_state.clone());
        }
    }

    let public_data = match public_data(&tree) {
        Ok(bytes) => bytes,
        Err(e) => {
            restore(contracts);
            profiler.record_failure(&name, circuit, elapsed);
            return (
                Err(fail(format!("serializing the transcript: {e}"))),
                CallDiagnostics {
                    err_trace: None,
                    ir_coverage,
                },
            );
        }
    };
    let effects = CallEffects::from_ledger(&tree.root.effects);
    let callee_effects: Vec<([u8; 32], CallEffects)> = tree
        .callees
        .iter()
        .map(|call| {
            (
                call.contract_address.0 .0,
                CallEffects::from_ledger(&call.effects),
            )
        })
        .collect();
    let mut all: Vec<([u8; 32], &CallEffects)> = vec![(root_address.0 .0, &effects)];
    all.extend(callee_effects.iter().map(|(address, e)| (*address, e)));
    let balance_changes =
        match settle_tree(contracts, accounts, &all, effective_caller.user_address()) {
            Ok(changes) => changes,
            Err(message) => {
                restore(contracts);
                profiler.record_failure(&name, circuit, elapsed);
                return (
                    Err(fail(message)),
                    CallDiagnostics {
                        err_trace: tree.root.trace,
                        ir_coverage,
                    },
                );
            }
        };

    // Compute structured per-contract ledger state diffs across touched
    // primary deployments (root + cross-contract callees).
    let mut touched_deployments = BTreeSet::new();
    touched_deployments.insert(on);
    for call in &tree.callees {
        if let Some((i, _)) = callees.get(&call.contract_address) {
            touched_deployments.insert(*i);
        }
    }
    let mut state_diffs = Vec::new();
    for idx in touched_deployments {
        let deployed = &contracts[idx];
        let before_fields = inspect_ledger(deployed.artifact.ir(), before[idx].0.contract_state())
            .unwrap_or_default();
        let after_fields = inspect_ledger(deployed.artifact.ir(), deployed.sim.contract_state())
            .unwrap_or_default();
        let diff = diff_ledger(&before_fields, &after_fields);
        if !diff.is_empty() {
            state_diffs.push(ContractStateDiff {
                contract_name: deployed.artifact.name().to_owned(),
                contract_address: moonproof_runtime::contract_address_to_hex(
                    deployed.sim.contract_address(),
                ),
                diff,
            });
        }
    }

    // Record 5D profiling telemetry for root + callees.
    profiler.record_result(
        &name,
        circuit,
        elapsed,
        &tree.root,
        verified.root_stats.map(|(instrs, _)| instrs),
        verified.root_stats.map(|(_, k)| k),
    );
    for (idx, call) in tree.callees.iter().enumerate() {
        let callee_name = callees.get(&call.contract_address).map_or_else(
            || moonproof_runtime::contract_address_to_hex(&call.contract_address),
            |(i, _)| contracts[*i].artifact.name().to_owned(),
        );
        let zkir_stats = verified.callee_stats.get(idx).copied().flatten();
        profiler.record_sample(CallSample {
            contract: callee_name,
            circuit: call.circuit_id.clone(),
            duration_us: 0,
            public_transcript_ops: call.public_transcript.len(),
            popeq_reads: call.popeq_read_results.len(),
            private_transcript_outputs: call.private_transcript_outputs.len(),
            emitted_events: 0,
            compute_time: 0,
            read_time: 0,
            bytes_written: 0,
            bytes_deleted: 0,
            zkir_instructions: zkir_stats.map(|(instrs, _)| instrs),
            halo2_k: zkir_stats.map(|(_, k)| k),
            succeeded: true,
        });
    }

    let names = build_call_names(name, &tree.callees, &callees, contracts);
    let outcome = outcome_of(
        tree,
        effects,
        callee_effects,
        balance_changes,
        public_data,
        verified.reports,
        state_diffs,
    );
    (
        Ok((outcome, names)),
        CallDiagnostics {
            err_trace: None,
            ir_coverage,
        },
    )
}

fn build_call_names(
    root: String,
    calls: &[moonproof_runtime::CalleeCall],
    callees: &HashMap<ContractAddress, (usize, CalleeContract)>,
    contracts: &[Deployed],
) -> CallNames {
    CallNames {
        root,
        callees: calls
            .iter()
            .map(|call| {
                callees
                    .get(&call.contract_address)
                    .map_or_else(String::new, |(i, _)| {
                        contracts[*i].artifact.name().to_owned()
                    })
            })
            .collect(),
    }
}

/// What a call tree did, as the call's receipt reports it.
fn outcome_of(
    tree: moonproof_runtime::CallTreeResult,
    effects: CallEffects,
    callee_effects: Vec<([u8; 32], CallEffects)>,
    balance_changes: Vec<BalanceChange>,
    public_data: Vec<u8>,
    zkir_reports: Vec<ZkirCheckReport>,
    state_diffs: Vec<ContractStateDiff>,
) -> CallOutcome {
    CallOutcome {
        result: tree.root.result,
        events: tree
            .root
            .emitted_events
            .iter()
            .map(Event::from_runtime)
            .collect(),
        effects,
        calls: tree
            .callees
            .iter()
            .zip(callee_effects)
            .map(|(call, (contract, effects))| CalleeOutcome {
                contract,
                circuit: call.circuit_id.clone(),
                effects,
            })
            .collect(),
        balance_changes,
        public_data,
        submitted: None,
        trace: tree.root.trace,
        exposure_findings: Vec::new(),
        zkir_reports,
        state_diffs,
    }
}

impl Chain {
    /// Remove the verifier key of contract `id`'s circuit `circuit`, as
    /// its maintenance authority: calls to it are rejected until a key is
    /// inserted again.
    ///
    /// # Errors
    ///
    /// When the circuit has no key to remove, or this chain does not hold
    /// the contract's authority key.
    pub async fn remove_verifier_key(&self, id: ContractId, circuit: &str) -> Result<()> {
        self.maintain(id, Some(circuit), |state, _| {
            let entry: EntryPointBuf = circuit.as_bytes().into();
            let op = match state.operations.get(&entry) {
                Some(op) if moonproof_ledger::has_installed_verifier_key(&op) => (*op).clone(),
                _ => return Err(format!("the verifier key for `{circuit}` was not present")),
            };
            let next = moonproof_ledger::with_installed_verifier_key(&op, None);
            state.operations = if next == moonproof_ledger::contract_operation(None) {
                state.operations.remove(&entry)
            } else {
                state.operations.insert(entry, next)
            };
            Ok(())
        })
        .await
    }

    /// Insert `key` (a tagged-serialized verifier key, as compactc writes
    /// it) as contract `id`'s circuit `circuit`'s verifier key.
    ///
    /// # Errors
    ///
    /// When the circuit already has a key, `key` does not decode, or this
    /// chain does not hold the contract's authority key.
    pub async fn insert_verifier_key(
        &self,
        id: ContractId,
        circuit: &str,
        key: &[u8],
    ) -> Result<()> {
        self.maintain(id, Some(circuit), |state, _| {
            let parsed: moonproof_ledger::transient_crypto::proofs::VerifierKey =
                moonproof_ledger::serialize::tagged_deserialize(&mut &key[..])
                    .map_err(|e| format!("the verifier key does not decode: {e}"))?;
            let entry: EntryPointBuf = circuit.as_bytes().into();
            let op = state.operations.get(&entry).map_or_else(
                || moonproof_ledger::contract_operation(None),
                |op| (*op).clone(),
            );
            if moonproof_ledger::has_installed_verifier_key(&op) {
                return Err(format!(
                    "the verifier key for `{circuit}` was already present"
                ));
            }
            let next = moonproof_ledger::with_installed_verifier_key(&op, Some(parsed));
            state.operations = state.operations.insert(entry, next);
            Ok(())
        })
        .await
    }

    /// Make the holder of `signing_key` contract `id`'s sole maintenance
    /// authority; this chain signs with it from now on.
    ///
    /// # Errors
    ///
    /// When `signing_key` is not a signing key, or this chain does not
    /// hold the contract's current authority key.
    pub async fn replace_authority(&self, id: ContractId, signing_key: [u8; 32]) -> Result<()> {
        self.maintain(id, None, |state, authority| {
            let next = signatures::schnorr_signing_key(&signing_key)
                .map_err(|e| format!("not a signing key: {e}"))?;
            state.maintenance_authority = ContractMaintenanceAuthority {
                committee: vec![signatures::maintenance_verifying_key(&next)],
                threshold: 1,
                counter: state.maintenance_authority.counter,
            };
            *authority = next;
            Ok(())
        })
        .await
    }

    /// Apply one maintenance update to contract `id`'s deployment, as the
    /// ledger does: signed by an authority in its committee, the counter
    /// moved on, and the contract unchanged when `update` refuses.
    async fn maintain(
        &self,
        id: ContractId,
        circuit: Option<&str>,
        update: impl FnOnce(&mut ContractState<Db>, &mut SigningKey) -> std::result::Result<(), String>,
    ) -> Result<()> {
        let mut state = self.state.lock().await;
        let handle = state
            .contracts
            .get(id.0)
            .ok_or_else(|| Error::UnknownContractId(id.to_string()))?;
        if let Some(circuit) = circuit {
            handle.artifact.circuit(circuit)?;
        }
        let on = handle.on;
        let deployment = &mut state.contracts[on];
        let fail = |message: String| Error::Maintenance {
            contract: deployment.artifact.name().to_owned(),
            message,
        };
        let mut next = deployment.sim.contract_state().clone();
        let mut authority = deployment
            .authority
            .clone()
            .ok_or_else(|| fail("this chain holds no maintenance key for it".to_owned()))?;
        let committee = &next.maintenance_authority.committee;
        if signatures::committee_position(committee, &authority).is_none() {
            return Err(fail(
                "this chain's key is not in its maintenance committee".to_owned(),
            ));
        }
        if next.maintenance_authority.threshold > 1 {
            return Err(fail(format!(
                "its committee needs {} signatures, and this chain signs with one key",
                next.maintenance_authority.threshold
            )));
        }
        next.maintenance_authority.counter = next.maintenance_authority.counter.saturating_add(1);
        update(&mut next, &mut authority).map_err(fail)?;
        deployment.sim.set_contract_state(next);
        deployment.authority = Some(authority);
        Ok(())
    }

    /// Contract `id`'s full ledger [`ContractState`] (operations, data, balance,
    /// maintenance authority).
    ///
    /// # Errors
    ///
    /// When there is no contract `id`.
    pub async fn contract_state(&self, id: ContractId) -> Result<ContractState<Db>> {
        let state = self.state.lock().await;
        let deployed = deployment(&state.contracts, id)?;
        Ok(deployed.sim.contract_state().clone())
    }

    /// Contract `id`'s public state, serialized as the ledger holds it: a
    /// value appearing in these bytes is visible to everyone.
    ///
    /// # Errors
    ///
    /// When there is no contract `id`.
    pub async fn public_state(&self, id: ContractId) -> Result<Vec<u8>> {
        let state = self.state.lock().await;
        let deployed = deployment(&state.contracts, id)?;
        let mut out = Vec::new();
        moonproof_ledger::serialize::tagged_serialize(
            &deployed.sim.contract_state().data,
            &mut out,
        )
        .map_err(|e| Error::Ledger {
            contract: deployed.artifact.name().to_owned(),
            field: "<state>".to_owned(),
            message: e.to_string(),
        })?;
        Ok(out)
    }

    /// Add `amount` of `token` to `holder`'s balance: an account's, or a
    /// deployed contract's.
    ///
    /// # Errors
    ///
    /// When `holder` is a contract not deployed on this chain.
    pub async fn fund(&self, holder: Holder, token: Token, amount: u128) -> Result<()> {
        let mut state = self.state.lock().await;
        match holder {
            Holder::User(user) => {
                let next = user_balance(&state.accounts, user, token).saturating_add(amount);
                set_user_balance(&mut state.accounts, user, token, next);
            }
            Holder::Contract(address) => {
                let deployed = state
                    .contracts
                    .iter_mut()
                    .find(|d| d.sim.contract_address().0 .0 == address)
                    .ok_or_else(|| Error::UnknownContractId(effects::hex(&address)))?;
                let token = token.to_ledger();
                let next = deployed.sim.balance(token).saturating_add(amount);
                deployed.sim.set_balance(token, next);
            }
        }
        Ok(())
    }

    /// `holder`'s balance of `token`.
    pub async fn balance(&self, holder: Holder, token: Token) -> u128 {
        let state = self.state.lock().await;
        match holder {
            Holder::User(user) => user_balance(&state.accounts, user, token),
            Holder::Contract(address) => state
                .contracts
                .iter()
                .find(|d| d.sim.contract_address().0 .0 == address)
                .map_or(0, |d| d.sim.balance(token.to_ledger())),
        }
    }

    /// Contract `id` as a balance holder.
    ///
    /// # Errors
    ///
    /// When there is no contract `id`.
    pub async fn holder(&self, id: ContractId) -> Result<Holder> {
        let state = self.state.lock().await;
        let deployed = deployment(&state.contracts, id)?;
        Ok(Holder::Contract(deployed.sim.contract_address().0 .0))
    }

    /// The unshielded token contract `id` mints under `domain_sep`.
    ///
    /// # Errors
    ///
    /// When there is no contract `id`.
    pub async fn minted_token(&self, id: ContractId, domain_sep: [u8; 32]) -> Result<Token> {
        let state = self.state.lock().await;
        let deployed = deployment(&state.contracts, id)?;
        let address = *deployed.sim.contract_address();
        Ok(Token::Unshielded(
            address
                .custom_unshielded_token_type(HashOutput(domain_sep))
                .0
                 .0,
        ))
    }

    /// Contract `id`'s ledger field `field`, decoded by its declared type.
    ///
    /// # Errors
    ///
    /// When the contract has no such field or its cell does not decode.
    pub async fn read(&self, id: ContractId, field: &str) -> Result<RuntimeValue> {
        let state = self.state.lock().await;
        let deployed = deployment(&state.contracts, id)?;
        let descriptor = deployed.artifact.ledger_field(field)?;
        crate::ledger::read(deployed.sim.contract_state(), descriptor).map_err(|message| {
            Error::Ledger {
                contract: deployed.artifact.name().to_owned(),
                field: field.to_owned(),
                message,
            }
        })
    }

    /// The path to `leaf` in contract `id`'s Merkle-tree field `field`, as
    /// Compact's `MerkleTreePath`, found by value or at `index`; `None`
    /// when the tree holds no such leaf. A witness proving membership
    /// answers it.
    ///
    /// # Errors
    ///
    /// When the contract has no such field, it is not a Merkle tree, or
    /// the leaf does not encode as its element type.
    pub async fn merkle_path(
        &self,
        id: ContractId,
        field: &str,
        leaf: &RuntimeValue,
        index: Option<u64>,
    ) -> Result<Option<RuntimeValue>> {
        let state = self.state.lock().await;
        let deployed = deployment(&state.contracts, id)?;
        let descriptor = deployed.artifact.ledger_field(field)?;
        crate::ledger::merkle_path(deployed.sim.contract_state(), descriptor, leaf, index).map_err(
            |message| Error::Ledger {
                contract: deployed.artifact.name().to_owned(),
                field: field.to_owned(),
                message,
            },
        )
    }

    /// Every ledger field of contract `id`, keyed by name.
    ///
    /// # Errors
    ///
    /// As [`Self::read`], for the first field that does not decode.
    pub async fn ledger(&self, id: ContractId) -> Result<RuntimeValue> {
        let state = self.state.lock().await;
        let deployed = deployment(&state.contracts, id)?;
        let mut fields = BTreeMap::new();
        for descriptor in deployed.artifact.ledger_fields() {
            let value = crate::ledger::read(deployed.sim.contract_state(), descriptor).map_err(
                |message| Error::Ledger {
                    contract: deployed.artifact.name().to_owned(),
                    field: descriptor.name.clone(),
                    message,
                },
            )?;
            fields.insert(descriptor.name.clone(), value);
        }
        Ok(RuntimeValue::Object(fields))
    }

    /// Contract `id`'s private state, as its witnesses last left it.
    ///
    /// # Errors
    ///
    /// When there is no contract `id`.
    pub async fn private_state(&self, id: ContractId) -> Result<RuntimeValue> {
        let state = self.state.lock().await;
        let deployed = state
            .contracts
            .get(id.0)
            .ok_or_else(|| Error::UnknownContractId(id.to_string()))?;
        Ok(deployed.sim.private_state().clone())
    }

    /// The artifact contract `id` was deployed from.
    ///
    /// # Errors
    ///
    /// When there is no contract `id`.
    pub async fn artifact(&self, id: ContractId) -> Result<Artifact> {
        let state = self.state.lock().await;
        state
            .contracts
            .get(id.0)
            .map(|deployed| deployed.artifact.clone())
            .ok_or_else(|| Error::UnknownContractId(id.to_string()))
    }

    /// Contract `id`'s address, hex-encoded.
    ///
    /// # Errors
    ///
    /// When there is no contract `id`.
    pub async fn address(&self, id: ContractId) -> Result<String> {
        let state = self.state.lock().await;
        let deployed = deployment(&state.contracts, id)?;
        Ok(moonproof_runtime::contract_address_to_hex(
            deployed.sim.contract_address(),
        ))
    }

    /// The chain's block time, in seconds since the Unix epoch.
    pub async fn now(&self) -> u64 {
        self.state.lock().await.now.to_secs()
    }

    /// Move the chain's clock `seconds` forward.
    pub async fn advance(&self, seconds: u64) {
        let mut state = self.state.lock().await;
        state.now = Timestamp::from_secs(state.now.to_secs().saturating_add(seconds));
    }

    /// Set the chain's block timestamp to `timestamp_secs` seconds since the
    /// Unix epoch.
    pub async fn warp(&self, timestamp_secs: u64) {
        let mut state = self.state.lock().await;
        state.now = Timestamp::from_secs(timestamp_secs);
    }

    /// Set `holder`'s exact balance of `token` to `amount` (replacing any
    /// previous balance).
    ///
    /// # Errors
    ///
    /// When `holder` is a contract not deployed on this chain.
    pub async fn deal(&self, holder: Holder, token: Token, amount: u128) -> Result<()> {
        let mut state = self.state.lock().await;
        match holder {
            Holder::User(user) => {
                set_user_balance(&mut state.accounts, user, token, amount);
            }
            Holder::Contract(address) => {
                let idx = deployment_at(&state.contracts, address)
                    .ok_or_else(|| Error::UnknownContractId(effects::hex(&address)))?;
                state.contracts[idx]
                    .sim
                    .set_balance(token.to_ledger(), amount);
            }
        }
        Ok(())
    }

    /// Override the caller account for the **next call only**.
    pub async fn prank(&self, account: Account) {
        let mut state = self.state.lock().await;
        state.one_shot_prank = Some(account);
    }

    /// Override the caller account for all subsequent calls until
    /// [`Self::stop_prank`] is called.
    pub async fn start_prank(&self, account: Account) {
        let mut state = self.state.lock().await;
        state.persistent_prank = Some(account);
    }

    /// Clear any active one-shot or persistent caller prank.
    pub async fn stop_prank(&self) {
        let mut state = self.state.lock().await;
        state.one_shot_prank = None;
        state.persistent_prank = None;
    }

    /// Configure a dynamic witness override on handle `id` returning `value`
    /// while preserving private state unchanged.
    ///
    /// # Errors
    ///
    /// When there is no contract `id`.
    pub async fn set_witness(&self, id: ContractId, name: &str, value: RuntimeValue) -> Result<()> {
        let state = self.state.lock().await;
        let handle = handle_of(&state.contracts, id)?;
        handle.witnesses.set_const(name, value);
        Ok(())
    }

    /// Configure a dynamic witness override on handle `id` returning `value`
    /// and rotating private state to `next_private_state`.
    ///
    /// # Errors
    ///
    /// When there is no contract `id`.
    pub async fn set_witness_with_state(
        &self,
        id: ContractId,
        name: &str,
        value: RuntimeValue,
        next_private_state: RuntimeValue,
    ) -> Result<()> {
        let state = self.state.lock().await;
        let handle = handle_of(&state.contracts, id)?;
        handle
            .witnesses
            .set_const_with_state(name, value, next_private_state);
        Ok(())
    }

    /// Configure a scripted witness sequence on handle `id` yielding `values`
    /// in order across successive invocations.
    ///
    /// # Errors
    ///
    /// When there is no contract `id`.
    pub async fn set_witness_sequence(
        &self,
        id: ContractId,
        name: &str,
        values: Vec<RuntimeValue>,
    ) -> Result<()> {
        let state = self.state.lock().await;
        let handle = handle_of(&state.contracts, id)?;
        handle.witnesses.set_sequence(name, values);
        Ok(())
    }

    /// Configure a dynamic witness callback on handle `id`.
    ///
    /// # Errors
    ///
    /// When there is no contract `id`.
    pub async fn set_witness_handler<F>(&self, id: ContractId, name: &str, handler: F) -> Result<()>
    where
        F: Fn(
                &RuntimeValue,
                &RuntimeValue,
            ) -> std::result::Result<(RuntimeValue, RuntimeValue), String>
            + Send
            + Sync
            + 'static,
    {
        let state = self.state.lock().await;
        let handle = handle_of(&state.contracts, id)?;
        handle.witnesses.set_handler(name, handler);
        Ok(())
    }

    /// Remove any dynamic witness override for `name` on handle `id` so calls
    /// fall back to the host witness provider.
    ///
    /// # Errors
    ///
    /// When there is no contract `id`.
    pub async fn remove_witness(&self, id: ContractId, name: &str) -> Result<()> {
        let state = self.state.lock().await;
        let handle = handle_of(&state.contracts, id)?;
        handle.witnesses.remove(name);
        Ok(())
    }

    /// Remove all dynamic witness overrides on handle `id` (without clearing
    /// the recorded call log).
    ///
    /// # Errors
    ///
    /// When there is no contract `id`.
    pub async fn clear_witnesses(&self, id: ContractId) -> Result<()> {
        let state = self.state.lock().await;
        let handle = handle_of(&state.contracts, id)?;
        handle.witnesses.clear();
        Ok(())
    }

    /// Return all recorded witness invocations on handle `id` (both dynamic
    /// overrides and fallback host calls) in call order.
    ///
    /// # Errors
    ///
    /// When there is no contract `id`.
    pub async fn witness_calls(&self, id: ContractId) -> Result<Vec<WitnessCall>> {
        let state = self.state.lock().await;
        let handle = handle_of(&state.contracts, id)?;
        Ok(handle.witnesses.call_log())
    }

    /// Clear the recorded witness invocation log on handle `id`.
    ///
    /// # Errors
    ///
    /// When there is no contract `id`.
    pub async fn clear_witness_log(&self, id: ContractId) -> Result<()> {
        let state = self.state.lock().await;
        let handle = handle_of(&state.contracts, id)?;
        handle.witnesses.clear_log();
        Ok(())
    }

    /// Capture a snapshot of dynamic witness overrides, sequence cursors, and
    /// call log on handle `id`.
    ///
    /// # Errors
    ///
    /// When there is no contract `id`.
    pub async fn snapshot_witnesses(&self, id: ContractId) -> Result<WitnessSnapshot> {
        let state = self.state.lock().await;
        let handle = handle_of(&state.contracts, id)?;
        Ok(handle.witnesses.snapshot())
    }

    /// Restore dynamic witness overrides, sequence cursors, and call log on
    /// handle `id` from `snapshot`.
    ///
    /// # Errors
    ///
    /// When there is no contract `id`.
    pub async fn revert_witnesses(&self, id: ContractId, snapshot: WitnessSnapshot) -> Result<()> {
        let state = self.state.lock().await;
        let handle = handle_of(&state.contracts, id)?;
        handle.witnesses.revert_to(snapshot);
        Ok(())
    }

    /// Run the static `MP001`–`MP005` privacy auditor over contract `id`'s
    /// artifact.
    ///
    /// # Errors
    ///
    /// When there is no contract `id`.
    pub async fn static_audit(&self, id: ContractId) -> Result<ContractAuditReport> {
        Ok(self.artifact(id).await?.static_audit())
    }

    /// Audit contract `id` and fail with formatted diagnostics when any
    /// warning (`Medium`) or error (`High`) privacy finding is present.
    ///
    /// # Errors
    ///
    /// When there is no contract `id` or the static audit reports findings.
    pub async fn assert_privacy_clean(&self, id: ContractId) -> Result<ContractAuditReport> {
        self.artifact(id).await?.assert_privacy_clean()
    }

    /// Aggregated 5D execution profile rows across all recorded calls on this
    /// chain.
    pub async fn profiler_summary(&self) -> Vec<CircuitProfile> {
        self.state.lock().await.profiler.summary()
    }

    /// Render the 5D execution profile as an aligned Markdown/ASCII table.
    pub async fn profiler_table(&self) -> String {
        self.state.lock().await.profiler.pretty_table()
    }

    /// Render the 5D execution profile as a structured JSON string.
    pub async fn profiler_json(&self) -> String {
        self.state.lock().await.profiler.to_json().to_string()
    }

    /// Clear all recorded profiler samples on this chain.
    pub async fn reset_profiler(&self) {
        self.state.lock().await.profiler.clear();
    }

    /// Inspect every declared ledger field across every deployed contract on
    /// this chain, returning `(contract_name, contract_address_hex, fields)`.
    ///
    /// # Errors
    ///
    /// When a contract's ledger state fails to decode.
    pub async fn inspect_all_ledgers(
        &self,
    ) -> Result<Vec<(String, String, BTreeMap<String, LedgerValue>)>> {
        let state = self.state.lock().await;
        let mut out = Vec::new();
        for (i, deployed) in state.contracts.iter().enumerate() {
            if deployed.on != i {
                continue;
            }
            let name = deployed.artifact.name().to_owned();
            let address =
                moonproof_runtime::contract_address_to_hex(deployed.sim.contract_address());
            let fields = inspect_ledger(deployed.artifact.ir(), deployed.sim.contract_state())
                .map_err(|e| Error::Ledger {
                    contract: name.clone(),
                    field: "<ledger>".to_owned(),
                    message: e.to_string(),
                })?;
            out.push((name, address, fields));
        }
        Ok(out)
    }

    /// Compute structured per-contract [`ContractStateDiff`]s between
    /// `snapshot` and the chain's current state across all deployed contracts.
    ///
    /// # Errors
    ///
    /// When `snapshot` was not taken on this chain or ledger inspection fails.
    pub async fn diff_since(&self, snapshot: Snapshot) -> Result<Vec<ContractStateDiff>> {
        let state = self.state.lock().await;
        let saved = state
            .snapshots
            .get(&snapshot.0)
            .ok_or(Error::UnknownSnapshot(snapshot.0))?;

        let mut before: BTreeMap<String, (String, BTreeMap<String, LedgerValue>)> = BTreeMap::new();
        for (i, sc) in saved.contracts.iter().enumerate() {
            if sc.on != i {
                continue;
            }
            let addr = sc.address.clone();
            let name = sc.artifact.name().to_owned();
            let fields =
                inspect_ledger(sc.artifact.ir(), sc.sim.contract_state()).map_err(|e| {
                    Error::Ledger {
                        contract: name.clone(),
                        field: "<ledger>".to_owned(),
                        message: e.to_string(),
                    }
                })?;
            before.insert(addr, (name, fields));
        }

        let mut after: BTreeMap<String, (String, BTreeMap<String, LedgerValue>)> = BTreeMap::new();
        for (i, deployed) in state.contracts.iter().enumerate() {
            if deployed.on != i {
                continue;
            }
            let addr = moonproof_runtime::contract_address_to_hex(deployed.sim.contract_address());
            let name = deployed.artifact.name().to_owned();
            let fields = inspect_ledger(deployed.artifact.ir(), deployed.sim.contract_state())
                .map_err(|e| Error::Ledger {
                    contract: name.clone(),
                    field: "<ledger>".to_owned(),
                    message: e.to_string(),
                })?;
            after.insert(addr, (name, fields));
        }

        let empty = BTreeMap::new();
        let mut diffs = Vec::new();
        for (addr, (name, after_fields)) in &after {
            let before_fields = before.get(addr).map_or(&empty, |(_, f)| f);
            let diff = diff_ledger(before_fields, after_fields);
            if !diff.is_empty() {
                diffs.push(ContractStateDiff {
                    contract_name: name.clone(),
                    contract_address: addr.clone(),
                    diff,
                });
            }
        }
        for (addr, (name, before_fields)) in &before {
            if !after.contains_key(addr) {
                let diff = diff_ledger(before_fields, &empty);
                if !diff.is_empty() {
                    diffs.push(ContractStateDiff {
                        contract_name: name.clone(),
                        contract_address: addr.clone(),
                        diff,
                    });
                }
            }
        }
        Ok(diffs)
    }

    /// Run `f` against this chain and always revert the chain back to its
    /// pre-call snapshot afterward, returning whatever `f` produced.
    ///
    /// # Errors
    ///
    /// Returns any error produced by `f`, or an error if reverting the
    /// snapshot fails.
    pub async fn with_snapshot<'a, T, F, Fut>(&'a self, f: F) -> Result<T>
    where
        F: FnOnce(&'a Self) -> Fut,
        Fut: std::future::Future<Output = Result<T>> + 'a,
    {
        let snap = self.snapshot().await;
        let result = f(self).await;
        self.revert(snap).await?;
        result
    }

    /// Start building a stateful invariant fuzzing suite over this chain.
    #[must_use]
    pub fn invariants(&self) -> ChainInvariantSuite<'_> {
        ChainInvariantSuite::new(self)
    }

    /// Save the chain's state: every contract's ledger/private/witness state,
    /// accounts, clock, and prank settings.
    pub async fn snapshot(&self) -> Snapshot {
        let mut state = self.state.lock().await;
        let id = state.next_snapshot;
        state.next_snapshot += 1;
        let saved = Saved {
            now: state.now,
            contracts: state
                .contracts
                .iter()
                .map(|d| SavedContract {
                    sim: d.sim.snapshot(),
                    witnesses: d.witnesses.snapshot(),
                    authority: d.authority.clone(),
                    artifact: d.artifact.clone(),
                    address: moonproof_runtime::contract_address_to_hex(d.sim.contract_address()),
                    on: d.on,
                })
                .collect(),
            accounts: state.accounts.clone(),
            one_shot_prank: state.one_shot_prank.clone(),
            persistent_prank: state.persistent_prank.clone(),
        };
        state.snapshots.insert(id, saved);
        Snapshot(id)
    }

    /// Return the chain to `snapshot`: contracts deployed since are gone,
    /// the others, witnesses, clock, and prank state are as they were. The
    /// snapshot stays usable, so one setup can be returned to before every
    /// test.
    ///
    /// # Errors
    ///
    /// When `snapshot` was not taken on this chain.
    pub async fn revert(&self, snapshot: Snapshot) -> Result<()> {
        let mut state = self.state.lock().await;
        let saved = state
            .snapshots
            .get(&snapshot.0)
            .ok_or(Error::UnknownSnapshot(snapshot.0))?;
        let now = saved.now;
        let contracts = saved.contracts.clone();
        let accounts = saved.accounts.clone();
        let one_shot_prank = saved.one_shot_prank.clone();
        let persistent_prank = saved.persistent_prank.clone();
        state.contracts.truncate(contracts.len());
        for (deployed, sc) in state.contracts.iter_mut().zip(contracts) {
            deployed.sim.revert_to(sc.sim);
            deployed.witnesses.revert_to(sc.witnesses);
            deployed.authority = sc.authority;
        }
        state.now = now;
        state.accounts = accounts;
        state.one_shot_prank = one_shot_prank;
        state.persistent_prank = persistent_prank;
        Ok(())
    }
}

/// The contract handle at `id` (may be a deployment or a joined handle).
fn handle_of(contracts: &[Deployed], id: ContractId) -> Result<&Deployed> {
    contracts
        .get(id.0)
        .ok_or_else(|| Error::UnknownContractId(id.to_string()))
}

/// Whether `state` has an operation for `circuit`, as the ledger requires
/// of a call to it.
fn has_operation(state: &ContractState<Db>, circuit: &str) -> bool {
    let entry: EntryPointBuf = circuit.as_bytes().into();
    state.operations.get(&entry).is_some()
}

/// Bring handle `to` up to the contract state handle `from` holds: a join
/// before its call from its deployment, and the deployment after.
fn sync_handle(contracts: &mut [Deployed], to: usize, from: usize) {
    if to != from {
        let current = contracts[from].sim.contract_state().clone();
        contracts[to].sim.set_contract_state(current);
    }
}

/// The index of the deployment at `address`.
fn deployment_at(contracts: &[Deployed], address: [u8; 32]) -> Option<usize> {
    contracts
        .iter()
        .enumerate()
        .position(|(i, d)| d.on == i && d.sim.contract_address().0 .0 == address)
}

/// The deployment handle `id` is on, which holds the contract's state.
fn deployment(contracts: &[Deployed], id: ContractId) -> Result<&Deployed> {
    let handle = contracts
        .get(id.0)
        .ok_or_else(|| Error::UnknownContractId(id.to_string()))?;
    Ok(&contracts[handle.on])
}

/// Whether `state` holds the circuits `artifact` declares: each with the
/// artifact's verifier key, where it has one, as joining on a network
/// checks.
fn matches_artifact(
    artifact: &Artifact,
    state: &moonproof_ledger::onchain_runtime::state::ContractState<moonproof_ledger::Db>,
) -> std::result::Result<(), String> {
    let keys: Vec<_> = artifact
        .verifier_keys()
        .iter()
        .map(|(circuit, key)| {
            (
                moonproof_contracts::types::CircuitId::new(circuit.clone()),
                key.clone(),
            )
        })
        .collect();
    moonproof_contracts::verify_contract_state(&keys, state).map_err(|e| e.to_string())?;
    let missing: Vec<&str> = artifact
        .constructor()
        .register_operations
        .iter()
        .filter(|circuit| {
            let entry: moonproof_ledger::onchain_runtime::state::EntryPointBuf =
                circuit.as_bytes().into();
            state.operations.get(&entry).is_none()
        })
        .map(String::as_str)
        .collect();
    if missing.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "the deployed contract has no circuit {}",
            missing.join(", ")
        ))
    }
}

/// Every deployed contract but the one at `caller`, by address, as a
/// callee a call may reach.
fn callees_of(
    contracts: &[Deployed],
    caller: usize,
) -> HashMap<ContractAddress, (usize, CalleeContract)> {
    contracts
        .iter()
        .enumerate()
        .filter(|(i, d)| *i != caller && d.on == *i)
        .map(|(i, d)| {
            let bound = CalleeContract {
                ir: Arc::clone(d.artifact.ir()),
                state: d.sim.contract_state().clone(),
                verifier_keys: d.artifact.verifier_keys().clone(),
            };
            (*d.sim.contract_address(), (i, bound))
        })
        .collect()
}

/// Settle a call tree's effects into the contracts' and users' balances,
/// leaving them untouched when the ledger would reject the result.
fn settle_tree(
    contracts: &mut [Deployed],
    accounts: &mut Balances,
    calls: &[([u8; 32], &CallEffects)],
    caller: [u8; 32],
) -> std::result::Result<Vec<BalanceChange>, String> {
    let changes = effects::settle(
        calls,
        caller,
        |contract, domain_sep| {
            Token::Unshielded(
                ContractAddress(HashOutput(contract))
                    .custom_unshielded_token_type(HashOutput(domain_sep))
                    .0
                     .0,
            )
        },
        |holder, token| match holder {
            Holder::Contract(address) => contract_balance(contracts, address, token),
            Holder::User(user) => user_balance(accounts, user, token),
        },
    )?;
    for change in &changes {
        match change.holder {
            Holder::Contract(address) => {
                if let Some(deployed) = contracts
                    .iter_mut()
                    .find(|d| d.sim.contract_address().0 .0 == address)
                {
                    let token = change.token.to_ledger();
                    let next = apply(deployed.sim.balance(token), change.delta);
                    deployed.sim.set_balance(token, next);
                }
            }
            Holder::User(user) => {
                let next = apply(user_balance(accounts, user, change.token), change.delta);
                set_user_balance(accounts, user, change.token, next);
            }
        }
    }
    Ok(changes)
}

/// The bytes a call tree puts on chain: each call's transcript ops, the
/// values it read and its effects.
fn public_data(tree: &moonproof_runtime::CallTreeResult) -> std::io::Result<Vec<u8>> {
    use moonproof_ledger::serialize::tagged_serialize;
    let mut out = Vec::new();
    let calls = std::iter::once((
        &tree.root.public_transcript,
        &tree.root.popeq_read_results,
        &tree.root.effects,
    ))
    .chain(
        tree.callees
            .iter()
            .map(|c| (&c.public_transcript, &c.popeq_read_results, &c.effects)),
    );
    for (transcript, reads, effects) in calls {
        for op in transcript {
            tagged_serialize(op, &mut out)?;
        }
        for read in reads {
            tagged_serialize(read, &mut out)?;
        }
        tagged_serialize(effects, &mut out)?;
    }
    Ok(out)
}

fn contract_balance(contracts: &[Deployed], address: [u8; 32], token: Token) -> u128 {
    contracts
        .iter()
        .find(|d| d.sim.contract_address().0 .0 == address)
        .map_or(0, |d| d.sim.balance(token.to_ledger()))
}

fn user_balance(accounts: &Balances, user: [u8; 32], token: Token) -> u128 {
    accounts
        .get(&user)
        .and_then(|tokens| tokens.get(&token))
        .copied()
        .unwrap_or(0)
}

fn set_user_balance(accounts: &mut Balances, user: [u8; 32], token: Token, amount: u128) {
    let tokens = accounts.entry(user).or_default();
    if amount == 0 {
        tokens.remove(&token);
    } else {
        tokens.insert(token, amount);
    }
}

/// `balance` moved by `delta`, which settling has already kept from going
/// negative.
fn apply(balance: u128, delta: i128) -> u128 {
    if delta >= 0 {
        balance.saturating_add(delta.unsigned_abs())
    } else {
        balance.saturating_sub(delta.unsigned_abs())
    }
}

/// The key this chain signs `address`'s maintenance with: fixed per
/// address, so a test runs the same every time.
fn authority_for(address: &ContractAddress) -> std::result::Result<SigningKey, String> {
    let seed: [u8; 32] = Sha256::digest(
        [
            b"moonproof testkit maintenance authority".as_slice(),
            &address.0 .0,
        ]
        .concat(),
    )
    .into();
    signatures::schnorr_signing_key(&seed).map_err(|e| format!("deriving the maintenance key: {e}"))
}

/// A distinct, stable address per contract on a chain.
fn address_for(name: &str, id: ContractId) -> moonproof_contracts::types::ContractAddress {
    let digest: [u8; 32] =
        Sha256::digest(format!("moonproof testkit contract {name} {}", id.0)).into();
    moonproof_contracts::types::ContractAddress(HashOutput(digest))
}
