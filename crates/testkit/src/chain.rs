//! The in-process chain: deployed contracts, one clock, and snapshots.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::PathBuf;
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
use moonproof_simulator::CircuitSimulator;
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

/// The witnesses a contract's circuits call into, supplied by the host
/// (a JavaScript object of functions, a Rust implementation).
pub type Witnesses = Arc<dyn moonproof_runtime::witnesses::Witnesses>;

/// The block time a chain starts at: fixed, so a test that reads the
/// clock sees the same value on every run.
const GENESIS_TIME_SECS: u64 = 1_767_225_600;

#[derive(Clone)]
pub(crate) struct HostWitnesses(pub(crate) Witnesses);

impl std::fmt::Debug for HostWitnesses {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

impl moonproof_runtime::witnesses::Witnesses for HostWitnesses {
    fn invoke(
        &self,
        witness_name: &str,
        args: &RuntimeValue,
        private_state: &RuntimeValue,
    ) -> moonproof_runtime::ir::error::Result<WitnessResult> {
        self.0.invoke(witness_name, args, private_state)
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
    sim: CircuitSimulator<HostWitnesses>,
    /// The deployment this handle is on: its own index for a deploy.
    on: usize,
    /// The key this chain signs the contract's maintenance with, on the
    /// deployment's handle; replacing the authority replaces it.
    authority: Option<SigningKey>,
}

struct Saved {
    now: Timestamp,
    contracts: Vec<(moonproof_simulator::Snapshot, Option<SigningKey>)>,
    accounts: Balances,
}

/// Users' unshielded balances, by user address.
type Balances = BTreeMap<[u8; 32], BTreeMap<Token, u128>>;

/// A batch's view of the chain: every contract and user balance as its
/// calls left them, and which of them those calls changed.
struct Working {
    contracts: Vec<moonproof_simulator::Snapshot>,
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
            state: Mutex::new(State {
                now: Timestamp::from_secs(GENESIS_TIME_SECS),
                contracts: Vec::new(),
                accounts: BTreeMap::new(),
                snapshots: BTreeMap::new(),
                next_snapshot: 1,
                batches: BTreeMap::new(),
                next_batch: 1,
            }),
        }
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
        let executable = IrExecutable::new(
            Arc::clone(artifact.ir()),
            Arc::new(HostWitnesses(witnesses)),
        )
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
            on: id.0,
            authority: Some(authority),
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
        let executable = IrExecutable::new(
            Arc::clone(artifact.ir()),
            Arc::new(HostWitnesses(witnesses)),
        )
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
            on,
            authority: None,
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
        let (ran, diag) = call_tree(
            &mut state,
            id,
            circuit,
            args,
            caller,
            trace_level,
            collect_cov,
        )
        .await;
        self.record(circuit, ran, &diag)
    }

    /// Start a batch: calls made in it with [`Self::call_in`] see each
    /// other's effects at once and land in the chain together when it is
    /// committed, or not at all.
    pub async fn begin_batch(&self) -> Batch {
        let mut state = self.state.lock().await;
        let id = state.next_batch;
        state.next_batch += 1;
        let working = Working {
            contracts: state.contracts.iter().map(|d| d.sim.snapshot()).collect(),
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
        let live: Vec<moonproof_simulator::Snapshot> =
            state.contracts.iter().map(|d| d.sim.snapshot()).collect();
        let live_accounts = std::mem::replace(&mut state.accounts, working.accounts.clone());
        working
            .contracts
            .extend(live[working.contracts.len()..].iter().cloned());
        for (deployed, snapshot) in state.contracts.iter_mut().zip(&working.contracts) {
            deployed.sim.revert_to(snapshot.clone());
        }
        let trace_level = self.effective_trace_level();
        let collect_cov = self.coverage.is_some();
        let (ran, diag) = call_tree(
            &mut state,
            id,
            circuit,
            args,
            caller,
            trace_level,
            collect_cov,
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
            working.contracts = state.contracts.iter().map(|d| d.sim.snapshot()).collect();
            working.accounts = state.accounts.clone();
        }
        for (deployed, snapshot) in state.contracts.iter_mut().zip(live) {
            deployed.sim.revert_to(snapshot);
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
            if let (Some(deployed), Some(snapshot)) =
                (state.contracts.get_mut(i), working.contracts.get(i))
            {
                deployed.sim.revert_to(snapshot.clone());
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

#[allow(clippy::too_many_lines)]
async fn call_tree(
    state: &mut State,
    id: ContractId,
    circuit: &str,
    args: RuntimeValue,
    caller: &Account,
    trace_level: TraceLevel,
    collect_ir_coverage: bool,
) -> (Result<(CallOutcome, CallNames)>, CallDiagnostics) {
    let State {
        now,
        contracts,
        accounts,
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
    let callees = callees_of(contracts, on);
    let before: Vec<moonproof_simulator::Snapshot> =
        contracts.iter().map(|d| d.sim.snapshot()).collect();
    let restore = |contracts: &mut Vec<Deployed>| {
        for (deployed, snapshot) in contracts.iter_mut().zip(&before) {
            deployed.sim.revert_to(snapshot.clone());
        }
    };

    sync_handle(contracts, id.0, on);
    let deployed = &mut contracts[id.0];
    deployed.sim.prank(caller.coin_public_key());
    deployed.sim.warp(*now);
    deployed.sim.set_trace_level(trace_level);
    deployed.sim.set_ir_coverage(collect_ir_coverage);
    let tree = match deployed
        .sim
        .call_tree(circuit, args, &|address| {
            callees.get(address).map(|(_, c)| c.clone())
        })
        .await
    {
        Ok(tree) => tree,
        Err(e) => {
            let err_trace = deployed.sim.last_trace().cloned();
            let ir_coverage = deployed
                .sim
                .take_last_ir_coverage()
                .map(|snap| (name.clone(), snap));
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
    let ir_coverage = deployed
        .sim
        .take_last_ir_coverage()
        .map(|snap| (name.clone(), snap));
    let root_address = *deployed.sim.contract_address();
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
            return (
                Err(fail(format!("serializing the transcript: {e}"))),
                CallDiagnostics {
                    err_trace: None,
                    ir_coverage,
                },
            )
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
    let balance_changes = match settle_tree(contracts, accounts, &all, caller.user_address()) {
        Ok(changes) => changes,
        Err(message) => {
            restore(contracts);
            return (
                Err(fail(message)),
                CallDiagnostics {
                    err_trace: tree.root.trace,
                    ir_coverage,
                },
            );
        }
    };
    let names = build_call_names(name, &tree.callees, &callees, contracts);
    let outcome = outcome_of(tree, effects, callee_effects, balance_changes, public_data);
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

    /// Save the chain's state: every contract's, and the clock.
    pub async fn snapshot(&self) -> Snapshot {
        let mut state = self.state.lock().await;
        let id = state.next_snapshot;
        state.next_snapshot += 1;
        let saved = Saved {
            now: state.now,
            contracts: state
                .contracts
                .iter()
                .map(|d| (d.sim.snapshot(), d.authority.clone()))
                .collect(),
            accounts: state.accounts.clone(),
        };
        state.snapshots.insert(id, saved);
        Snapshot(id)
    }

    /// Return the chain to `snapshot`: contracts deployed since are gone,
    /// the others and the clock are as they were. The snapshot stays
    /// usable, so one setup can be returned to before every test.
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
        state.contracts.truncate(contracts.len());
        for (deployed, (snap, authority)) in state.contracts.iter_mut().zip(contracts) {
            deployed.sim.revert_to(snap);
            deployed.authority = authority;
        }
        state.now = now;
        state.accounts = accounts;
        Ok(())
    }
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
