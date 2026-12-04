//! Circuit-level simulator — layer 2 of moonproof's offline test
//! pyramid.
//!
//! Mirror of TS contract-test pattern (e.g.
//! `example-bboard/contract/src/test/bboard-simulator.ts`'s
//! `BBoardSimulator`):
//!
//! - Wraps a single contract instance's `(contract_state,
//!   private_state, zswap_local_state, contract_address, coin_pk)`
//!   tuple — the ledger calls this a `CircuitContext`.
//! - Executes circuits in place: `circuit.call(args)` runs the
//!   circuit IR, threads the new state back into the wrapper.
//! - No ledger transactions, no proving, no harness.
//!
//! ## Two simulator layers
//!
//! - **Layer 1**: [`crate::Simulator`] — pure ledger replay. Submit
//!   pre-built `Transaction` objects, drains mempool, applies. Used
//!   for tests of the simulator primitive itself or for the deploy +
//!   ledger-state-snapshot half of an e2e dApp test.
//! - **Layer 2**: [`CircuitSimulator`] — pure circuit replay.
//!   Execute named circuits against a contract instance's state.
//!   Used for unit-testing contract logic without ever building a
//!   ledger transaction.
//!
//! The two layers compose: a complete dApp test deploys via layer 1,
//! then drives circuit calls via layer 2 with the deployed
//! `ContractState`.
//!
//! ## Example
//!
//! ```ignore
//! use moonproof_simulator::CircuitSimulator;
//!
//! let mut sim = CircuitSimulator::deploy(executable, Value::Null).await?;
//! sim.call("increment", Value::Null).await?;
//! let next_round = sim.contract_state();   // walk the on-state-value tree
//! ```

use std::collections::BTreeMap;
use std::sync::Arc;

use web_time::Instant;

use moonproof_ledger::base_crypto::hash::HashOutput;
use moonproof_ledger::base_crypto::time::Timestamp;
use moonproof_ledger::coin_structure::contract::ContractAddress;
use moonproof_ledger::ledger::structure::INITIAL_PARAMETERS;
use moonproof_ledger::onchain_runtime::state::ContractState;
use moonproof_ledger::storage::db::InMemoryDB;
use moonproof_runtime_ir::RuntimeValue as Value;

use moonproof_contracts::types::CoinPublicKey;
use moonproof_contracts::utils::zswap_utils::CompactZswapLocalState;
use moonproof_runtime::executable::{CircuitCallContext, ConstructorContext, ExecuteCircuitResult};
use moonproof_runtime::{
    ExecutionTrace, IrCoverageCollector, IrCoverageSnapshot, IrExecutable, TraceLevel, Witnesses,
};

use crate::error::{Result, SimulatorError};
use crate::ledger_inspect::{inspect_ledger, read_ledger_field, LedgerValue};
use crate::profiler::SimProfiler;
#[cfg(all(feature = "zkir-check", not(feature = "ledger8")))]
use crate::verify::ZkirVerifier;
use crate::verify::{assert_privacy_clean, audit_contract, AuditReport, ZkirCheckReport};

/// Layer-2 simulator: drives a single contract's circuits against
/// in-memory state. Offline — no ledger, no proving.
///
/// `Witnesses` impls run synchronously inside circuit execution; pass
/// a real witness adapter or a [`moonproof_runtime::NoWitnesses`]
/// (for witness-free contracts) at construction time via the
/// supplied [`IrExecutable`].
pub struct CircuitSimulator<W: Witnesses + 'static> {
    executable: Arc<IrExecutable<W>>,
    contract_state: ContractState<InMemoryDB>,
    private_state: Value,
    zswap_local_state: CompactZswapLocalState,
    contract_address: ContractAddress,
    coin_public_key: CoinPublicKey,
    one_shot_prank: Option<CoinPublicKey>,
    block_time: Timestamp,
    coverage: crate::cheats::Coverage,
    profiler: SimProfiler,
    zkir_check_enabled: bool,
    #[cfg(all(feature = "zkir-check", not(feature = "ledger8")))]
    zkir_verifier: Option<Arc<ZkirVerifier>>,
    last_zkir_report: Option<ZkirCheckReport>,
    trace_level: TraceLevel,
    last_trace: Option<ExecutionTrace>,
    ir_coverage_enabled: bool,
    last_ir_coverage: Option<IrCoverageSnapshot>,
}

impl<W: Witnesses + 'static> std::fmt::Debug for CircuitSimulator<W> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CircuitSimulator")
            .field("contract_address", &self.contract_address)
            .field("block_time", &self.block_time)
            .finish_non_exhaustive()
    }
}

impl<W: Witnesses + 'static> CircuitSimulator<W> {
    /// Run the contract's constructor against `ctor_args` and wrap
    /// the resulting state. The contract address is a deterministic
    /// dummy — pass via [`Self::with_address`] if a specific value
    /// matters.
    pub async fn deploy(executable: Arc<IrExecutable<W>>, ctor_args: Value) -> Result<Self> {
        Self::deploy_as(
            executable,
            ctor_args,
            CoinPublicKey([0u8; 32]),
            Value::Null,
            Timestamp::from_secs(0),
        )
        .await
    }

    /// [`Self::deploy`], with the constructor run as `coin_public_key`
    /// (what its `ownPublicKey()` returns) at `block_time`, starting from
    /// `initial_private_state`. The simulator's clock starts there too.
    pub async fn deploy_as(
        executable: Arc<IrExecutable<W>>,
        ctor_args: Value,
        coin_public_key: CoinPublicKey,
        initial_private_state: Value,
        block_time: Timestamp,
    ) -> Result<Self> {
        let signing_key = moonproof_ledger::signatures::schnorr_signing_key(&[0x42u8; 32])
            .map_err(|e| SimulatorError::Genesis(format!("signing key: {e:?}")))?;
        let init = executable
            .initialize(
                ConstructorContext {
                    initial_private_state,
                    initial_zswap_local_state: CompactZswapLocalState::empty(coin_public_key),
                    coin_public_key,
                    signing_key,
                    time: Some(block_time),
                },
                ctor_args,
            )
            .await
            .map_err(|e| SimulatorError::Apply(format!("constructor: {e:?}")))?;
        Ok(Self {
            executable,
            contract_state: init.initial_contract_state,
            private_state: init.initial_private_state,
            zswap_local_state: init.initial_zswap_local_state,
            contract_address: ContractAddress(HashOutput([0xa0u8; 32])),
            coin_public_key,
            one_shot_prank: None,
            block_time,
            coverage: crate::cheats::Coverage::default(),
            profiler: SimProfiler::new(),
            zkir_check_enabled: false,
            #[cfg(all(feature = "zkir-check", not(feature = "ledger8")))]
            zkir_verifier: None,
            last_zkir_report: None,
            trace_level: TraceLevel::Off,
            last_trace: None,
            ir_coverage_enabled: false,
            last_ir_coverage: None,
        })
    }

    /// Wrap a hand-crafted starting state. Use when the test has
    /// already produced a `ContractState` (e.g. from a layer-1
    /// deploy via [`crate::Simulator::apply_unverified_tx`]).
    pub fn from_state(
        executable: Arc<IrExecutable<W>>,
        contract_state: ContractState<InMemoryDB>,
        contract_address: ContractAddress,
        private_state: Value,
        coin_public_key: CoinPublicKey,
    ) -> Self {
        Self {
            executable,
            contract_state,
            private_state,
            zswap_local_state: CompactZswapLocalState::empty(coin_public_key),
            contract_address,
            coin_public_key,
            one_shot_prank: None,
            block_time: Timestamp::from_secs(0),
            coverage: crate::cheats::Coverage::default(),
            profiler: SimProfiler::new(),
            zkir_check_enabled: false,
            #[cfg(all(feature = "zkir-check", not(feature = "ledger8")))]
            zkir_verifier: None,
            last_zkir_report: None,
            trace_level: TraceLevel::Off,
            last_trace: None,
            ir_coverage_enabled: false,
            last_ir_coverage: None,
        }
    }

    /// Enable or disable live ZKIR v3.2 verification after every circuit call
    /// (builder form).
    #[must_use]
    pub fn with_zkir_check(mut self, enabled: bool) -> Self {
        self.zkir_check_enabled = enabled;
        self
    }

    /// Enable or disable live ZKIR v3.2 verification for subsequent calls.
    pub fn set_zkir_check(&mut self, enabled: bool) {
        self.zkir_check_enabled = enabled;
    }

    /// Borrow the live ZKIR v3.2 verification report from the most recent
    /// successful verified call, if any.
    #[must_use]
    pub fn last_zkir_report(&self) -> Option<&ZkirCheckReport> {
        self.last_zkir_report.as_ref()
    }

    /// Enable or disable deep IR execution coverage collection for subsequent
    /// calls.
    #[must_use]
    pub fn with_ir_coverage(mut self, enabled: bool) -> Self {
        self.ir_coverage_enabled = enabled;
        self
    }

    /// Update whether deep IR execution coverage is collected on subsequent
    /// calls.
    pub fn set_ir_coverage(&mut self, enabled: bool) {
        self.ir_coverage_enabled = enabled;
    }

    /// Borrow the IR coverage snapshot captured by the most recent
    /// [`Self::call`] or [`Self::call_tree`] invocation, including partial
    /// coverage captured up to an assertion revert.
    #[must_use]
    pub fn last_ir_coverage(&self) -> Option<&IrCoverageSnapshot> {
        self.last_ir_coverage.as_ref()
    }

    /// Take and clear the IR coverage snapshot from the most recent call.
    pub fn take_last_ir_coverage(&mut self) -> Option<IrCoverageSnapshot> {
        self.last_ir_coverage.take()
    }

    /// Enable or disable execution tracing for subsequent calls.
    #[must_use]
    pub fn with_trace_level(mut self, level: TraceLevel) -> Self {
        self.trace_level = level;
        self
    }

    /// Update the execution trace verbosity for subsequent calls.
    pub fn set_trace_level(&mut self, level: TraceLevel) {
        self.trace_level = level;
    }

    /// Execution trace captured by the most recent [`Self::call`] or
    /// [`Self::call_tree`] invocation, including partial traces captured up
    /// to an assertion revert.
    #[must_use]
    pub fn last_trace(&self) -> Option<&ExecutionTrace> {
        self.last_trace.as_ref()
    }

    /// Set the contract address used in subsequent circuit calls.
    #[must_use]
    pub fn with_address(mut self, address: ContractAddress) -> Self {
        self.contract_address = address;
        self
    }

    /// Set the block timestamp used in subsequent circuit calls.
    /// Affects circuits that read `tblock`.
    #[must_use]
    pub fn with_block_time(mut self, ts: Timestamp) -> Self {
        self.block_time = ts;
        self
    }

    /// Set the caller's coin public key. Affects circuits that emit
    /// shielded outputs to the caller.
    #[must_use]
    pub fn with_coin_public_key(mut self, pk: CoinPublicKey) -> Self {
        self.coin_public_key = pk;
        self
    }

    // --- Read accessors ------------------------------------------------

    #[must_use]
    pub fn contract_state(&self) -> &ContractState<InMemoryDB> {
        &self.contract_state
    }

    #[must_use]
    pub fn private_state(&self) -> &Value {
        &self.private_state
    }

    /// The key its circuits are called as, until the next `prank`.
    #[must_use]
    pub fn coin_public_key(&self) -> CoinPublicKey {
        self.coin_public_key
    }

    #[must_use]
    pub fn zswap_local_state(&self) -> &CompactZswapLocalState {
        &self.zswap_local_state
    }

    /// The contract's balance of `token`.
    #[must_use]
    pub fn balance(&self, token: moonproof_ledger::coin_structure::coin::TokenType) -> u128 {
        self.contract_state.balance.get(&token).map_or(0, |b| *b)
    }

    /// Set the contract's balance of `token`, as its state holds it: what
    /// `kernel.balance` reads in the next call.
    pub fn set_balance(
        &mut self,
        token: moonproof_ledger::coin_structure::coin::TokenType,
        amount: u128,
    ) {
        self.contract_state.balance = if amount == 0 {
            self.contract_state.balance.remove(&token)
        } else {
            self.contract_state.balance.insert(token, amount)
        };
    }

    #[must_use]
    pub fn contract_address(&self) -> &ContractAddress {
        &self.contract_address
    }

    /// Read a single named ledger field from the contract's current state.
    pub fn read_ledger(&self, field: &str) -> Result<LedgerValue> {
        read_ledger_field(self.executable.ir(), &self.contract_state, field)
    }

    /// Decode every declared ledger field from the contract's current state.
    pub fn inspect_ledger(&self) -> Result<BTreeMap<String, LedgerValue>> {
        inspect_ledger(self.executable.ir(), &self.contract_state)
    }

    /// Run the static `MP001`–`MP005` privacy auditor over this contract's IR.
    #[must_use]
    pub fn audit(&self) -> AuditReport {
        audit_contract(&self.contract_label(), self.executable.ir())
    }

    /// Audit this contract's IR and fail if any warning (`Medium`) or error
    /// (`High`) privacy finding is present.
    pub fn assert_privacy_clean(&self) -> Result<AuditReport> {
        assert_privacy_clean(&self.contract_label(), self.executable.ir())
    }

    /// Borrow the 5D execution profiler accumulating metrics for every call.
    #[must_use]
    pub fn profiler(&self) -> &SimProfiler {
        &self.profiler
    }

    /// Mutably borrow the 5D execution profiler.
    pub fn profiler_mut(&mut self) -> &mut SimProfiler {
        &mut self.profiler
    }

    fn contract_label(&self) -> String {
        moonproof_runtime::contract_address_to_hex(&self.contract_address)
    }

    #[cfg(all(feature = "zkir-check", not(feature = "ledger8")))]
    fn maybe_verify_zkir(
        &mut self,
        circuit_name: &str,
        res: &ExecuteCircuitResult,
    ) -> Result<Option<ZkirCheckReport>> {
        if !self.zkir_check_enabled {
            return Ok(None);
        }
        let is_provable = self
            .executable
            .ir()
            .circuits
            .iter()
            .any(|c| c.exported && c.proof && c.name == circuit_name);
        if !is_provable {
            return Ok(None);
        }
        let verifier = if let Some(v) = &self.zkir_verifier {
            Arc::clone(v)
        } else {
            let compiled = Arc::new(ZkirVerifier::compile(self.executable.ir())?);
            self.zkir_verifier = Some(Arc::clone(&compiled));
            compiled
        };
        let report = verifier.verify_call(circuit_name, res)?;
        Ok(Some(report))
    }

    #[cfg(not(all(feature = "zkir-check", not(feature = "ledger8"))))]
    #[allow(clippy::unnecessary_wraps)]
    fn maybe_verify_zkir(
        &mut self,
        _circuit_name: &str,
        _res: &ExecuteCircuitResult,
    ) -> Result<Option<ZkirCheckReport>> {
        Ok(None)
    }

    // --- Circuit invocation --------------------------------------------

    /// Execute `circuit_name` with `args`. On success, threads the
    /// new contract / private / zswap-local state into the simulator
    /// and returns the full execution result for assertion
    /// purposes (output value, transcripts, etc.).
    pub async fn call(&mut self, circuit_name: &str, args: Value) -> Result<ExecuteCircuitResult> {
        let caller_pk = self.one_shot_prank.take().unwrap_or(self.coin_public_key);
        let ctx = CircuitCallContext {
            contract_address: self.contract_address,
            contract_state: self.contract_state.clone(),
            private_state: self.private_state.clone(),
            ledger_parameters: INITIAL_PARAMETERS,
            coin_public_key: caller_pk,
            tblock: self.block_time,
        };
        let mut trace = self.trace_level.is_enabled().then(ExecutionTrace::new);
        let mut ir_cov = self
            .ir_coverage_enabled
            .then(|| IrCoverageCollector::new(self.executable.coverage_map()));
        let started = Instant::now();
        let outcome = self
            .executable
            .execute_circuit_instrumented(
                circuit_name,
                ctx,
                args,
                self.trace_level,
                trace.as_mut(),
                ir_cov.as_mut(),
            )
            .await;
        let elapsed = started.elapsed();
        let label = self.contract_label();
        self.last_trace.clone_from(&trace);
        self.last_ir_coverage = ir_cov.map(|c| c.snapshot());
        let mut result = match outcome {
            Ok(res) => res,
            Err(e) => {
                self.last_zkir_report = None;
                self.coverage.record(circuit_name, false);
                self.profiler.record_failure(&label, circuit_name, elapsed);
                return Err(circuit_error(circuit_name, e));
            }
        };
        let zkir_report = match self.maybe_verify_zkir(circuit_name, &result) {
            Ok(report) => report,
            Err(err) => {
                self.last_zkir_report = None;
                self.coverage.record(circuit_name, false);
                self.profiler.record_failure(&label, circuit_name, elapsed);
                return Err(err);
            }
        };
        self.coverage.record(circuit_name, true);
        self.profiler.record_result(
            &label,
            circuit_name,
            elapsed,
            &result,
            zkir_report.as_ref().map(|r| r.instruction_count),
            zkir_report.as_ref().map(|r| r.halo2_k),
        );
        self.last_zkir_report = zkir_report;
        result.trace = trace;
        self.contract_state = result.next_contract_state.clone();
        self.private_state = result.next_private_state.clone();
        self.zswap_local_state = result.next_zswap_local_state.clone();
        Ok(result)
    }

    /// [`Self::call`] for a circuit that calls other contracts: each
    /// callee the run reaches is bound from `resolve`, by address, and
    /// the run repeated until every call is bound. The caller's new state
    /// is threaded in as by `call`; each callee's is in the result's
    /// `callees`, for the host holding those contracts to write back.
    pub async fn call_tree(
        &mut self,
        circuit_name: &str,
        args: Value,
        resolve: &(dyn Fn(&ContractAddress) -> Option<moonproof_runtime::CalleeContract> + Sync),
    ) -> Result<moonproof_runtime::CallTreeResult> {
        use rand::SeedableRng as _;
        let caller_pk = self.one_shot_prank.take().unwrap_or(self.coin_public_key);
        let ctx = CircuitCallContext {
            contract_address: self.contract_address,
            contract_state: self.contract_state.clone(),
            private_state: self.private_state.clone(),
            ledger_parameters: INITIAL_PARAMETERS,
            coin_public_key: caller_pk,
            tblock: self.block_time,
        };
        // The commitment randomness of each claimed call: seeded by the
        // clock, so a test replays the same transcript.
        let mut rng = rand::rngs::StdRng::seed_from_u64(self.block_time.to_secs());
        let mut session = moonproof_runtime::CrossContractSession::new();
        let mut trace = self.trace_level.is_enabled().then(ExecutionTrace::new);
        let mut ir_cov = self
            .ir_coverage_enabled
            .then(|| IrCoverageCollector::new(self.executable.coverage_map()));
        let started = Instant::now();
        let outcome = loop {
            match self
                .executable
                .execute_call_tree_instrumented(
                    &mut rng,
                    circuit_name,
                    ctx.clone(),
                    args.clone(),
                    &mut session,
                    self.trace_level,
                    trace.as_mut(),
                    ir_cov.as_mut(),
                )
                .await
            {
                Ok(moonproof_runtime::CallTreeOutcome::Executed(mut tree)) => {
                    tree.root.trace.clone_from(&trace);
                    break Ok(*tree);
                }
                Ok(moonproof_runtime::CallTreeOutcome::CalleeRequired(address)) => {
                    let hex = moonproof_runtime::contract_address_to_hex(&address);
                    if session.callee(&address).is_some() {
                        break Err(SimulatorError::Apply(format!(
                            "circuit {circuit_name}: the callee {hex} was bound and asked for again"
                        )));
                    }
                    match resolve(&address) {
                        Some(callee) => session.bind_callee(address, callee),
                        None => {
                            break Err(SimulatorError::Apply(format!(
                                "circuit {circuit_name}: no contract is deployed at {hex}"
                            )))
                        }
                    }
                }
                Err(e) => break Err(circuit_error(circuit_name, e)),
            }
        };
        let elapsed = started.elapsed();
        let label = self.contract_label();
        self.last_trace = trace;
        self.last_ir_coverage = ir_cov.map(|c| c.snapshot());
        let tree = match outcome {
            Ok(tree) => tree,
            Err(err) => {
                self.last_zkir_report = None;
                self.coverage.record(circuit_name, false);
                self.profiler.record_failure(&label, circuit_name, elapsed);
                return Err(err);
            }
        };
        let zkir_report = match self.maybe_verify_zkir(circuit_name, &tree.root) {
            Ok(report) => report,
            Err(err) => {
                self.last_zkir_report = None;
                self.coverage.record(circuit_name, false);
                self.profiler.record_failure(&label, circuit_name, elapsed);
                return Err(err);
            }
        };
        self.coverage.record(circuit_name, true);
        self.profiler.record_result(
            &label,
            circuit_name,
            elapsed,
            &tree.root,
            zkir_report.as_ref().map(|r| r.instruction_count),
            zkir_report.as_ref().map(|r| r.halo2_k),
        );
        self.last_zkir_report = zkir_report;
        self.contract_state = tree.root.next_contract_state.clone();
        self.private_state = tree.root.next_private_state.clone();
        self.zswap_local_state = tree.root.next_zswap_local_state.clone();
        Ok(tree)
    }

    /// Replace the contract's state, as a callee's call left it.
    pub fn set_contract_state(&mut self, state: ContractState<InMemoryDB>) {
        self.contract_state = state;
    }

    /// Borrow the in-progress [`crate::cheats::Coverage`] tracker.
    /// Records every circuit invocation since construction (or the
    /// last [`crate::cheats::Coverage::clear`] call).
    #[must_use]
    pub fn coverage(&self) -> &crate::cheats::Coverage {
        &self.coverage
    }

    /// Mutable borrow of the coverage tracker — for `clear()` /
    /// manual `record()` from a host that wraps `call`.
    pub fn coverage_mut(&mut self) -> &mut crate::cheats::Coverage {
        &mut self.coverage
    }

    // --- Cheatcodes ----------------------------------------------------
    //
    // Cheatcodes mutate the simulator into shapes that exercise paths
    // production callers can't easily reach: forced clock advance,
    // caller spoofing, snapshot/restore for branching scenarios,
    // expect-revert for negative tests. See [`crate::cheats`] for the
    // shared types and the layer-1 surface.

    /// Cheatcode: set the block clock used for subsequent circuit
    /// calls. Mutating equivalent of [`Self::with_block_time`] —
    /// useful inside a test loop where the simulator is already
    /// borrowed mutably and the builder consume-self pattern can't be
    /// used.
    pub fn warp(&mut self, ts: Timestamp) {
        self.block_time = ts;
    }

    /// Cheatcode: advance the block clock forward by `secs` seconds.
    pub fn skip(&mut self, secs: u64) {
        self.block_time = Timestamp::from_secs(self.block_time.to_secs().saturating_add(secs));
    }

    /// Cheatcode: override the caller's coin public key for
    /// subsequent circuit calls. Mutating equivalent of
    /// [`Self::with_coin_public_key`].
    pub fn prank(&mut self, pk: CoinPublicKey) {
        self.coin_public_key = pk;
    }

    /// Cheatcode: override the caller's coin public key for the **next**
    /// circuit call only, reverting to the previous key immediately after.
    pub fn prank_once(&mut self, pk: CoinPublicKey) {
        self.one_shot_prank = Some(pk);
    }

    /// Cheatcode: capture the full simulator state. Pair with
    /// [`Self::revert_to`] to bracket a destructive subsequence.
    /// Cheap clone — the state is `Arc`-shared internally.
    #[must_use]
    pub fn snapshot(&self) -> crate::cheats::Snapshot {
        crate::cheats::Snapshot {
            contract_state: self.contract_state.clone(),
            private_state: self.private_state.clone(),
            zswap_local_state: self.zswap_local_state.clone(),
            contract_address: self.contract_address,
            coin_public_key: self.coin_public_key,
            one_shot_prank: self.one_shot_prank,
            block_time: self.block_time,
        }
    }

    /// Cheatcode: restore a captured snapshot. The snapshot is moved
    /// in — to revert to the same point twice, take two snapshots.
    pub fn revert_to(&mut self, snap: crate::cheats::Snapshot) {
        self.contract_state = snap.contract_state;
        self.private_state = snap.private_state;
        self.zswap_local_state = snap.zswap_local_state;
        self.contract_address = snap.contract_address;
        self.coin_public_key = snap.coin_public_key;
        self.one_shot_prank = snap.one_shot_prank;
        self.block_time = snap.block_time;
    }

    /// Cheatcode: assert a circuit call fails, optionally with a
    /// substring in the error message. State stays at the pre-call
    /// snapshot — `expect_revert` rolls back automatically before
    /// returning so a successful negative test composes with later
    /// positive tests.
    ///
    /// Returns `Ok(error)` when the inner call errored matching
    /// `matcher`, `Err(SimulatorError::Apply)` when it succeeded
    /// (test fails) or errored without matching the predicate.
    pub async fn expect_revert(
        &mut self,
        matcher: crate::cheats::ExpectedRevert,
        circuit_name: &str,
        args: Value,
    ) -> Result<SimulatorError> {
        let snap = self.snapshot();
        let outcome = self.call(circuit_name, args).await;
        // Always rewind — the call body partially mutated state
        // before the error fires in some IR paths, so independently
        // restoring is the only safe contract.
        self.revert_to(snap);
        match outcome {
            Ok(_) => Err(SimulatorError::Apply(format!(
                "expect_revert: circuit {circuit_name} succeeded but a revert was expected"
            ))),
            Err(e) => {
                if matcher.matches(&e) {
                    Ok(e)
                } else {
                    Err(SimulatorError::Apply(format!(
                        "expect_revert: circuit {circuit_name} reverted but message did not match {matcher:?}: {e}"
                    )))
                }
            }
        }
    }

    /// Cheatcode: run `scenario` `cfg.runs` times, each iteration
    /// seeded deterministically from `cfg.base_seed`. Returns a
    /// [`crate::cheats::FuzzReport`] aggregating every iteration's
    /// outcome.
    ///
    /// Each iteration starts from the simulator state captured at
    /// the call site (a snapshot is taken once up front), runs the
    /// scenario closure with a fresh seeded RNG, then reverts the
    /// simulator before the next iteration. Errors do not stop the
    /// fuzz — every run executes so the report can show the full
    /// failure shape.
    ///
    /// Reproducing a failing iteration: read `outcome.seed` from the
    /// report, then rebuild the simulator + invoke the same scenario
    /// closure with `StdRng::seed_from_u64(seed)`.
    pub async fn fuzz<F>(
        &mut self,
        cfg: crate::cheats::FuzzConfig,
        mut scenario: F,
    ) -> crate::cheats::FuzzReport
    where
        F: for<'a> FnMut(
            &'a mut CircuitSimulator<W>,
            &'a mut rand::rngs::StdRng,
        )
            -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<()>> + 'a>>,
    {
        use rand::SeedableRng;
        let baseline = self.snapshot();
        let mut report = crate::cheats::FuzzReport {
            runs: cfg.runs,
            outcomes: Vec::with_capacity(cfg.runs),
        };
        for iteration in 0..cfg.runs {
            let seed = cfg.base_seed.wrapping_add(iteration as u64);
            let mut rng = rand::rngs::StdRng::seed_from_u64(seed);
            self.revert_to(baseline.clone());
            let outcome = scenario(self, &mut rng).await;
            report.outcomes.push(crate::cheats::FuzzOutcome {
                seed,
                iteration,
                error: outcome.err().map(|e| format!("{e}")),
            });
        }
        // Leave simulator at the baseline so callers can chain more
        // calls afterward without surprise mutations.
        self.revert_to(baseline);
        report
    }
}

/// A circuit's failure: a revert when its `assert` did not hold.
fn circuit_error(circuit: &str, error: moonproof_runtime::ContractRuntimeError) -> SimulatorError {
    match error {
        moonproof_runtime::ContractRuntimeError::AssertionFailed(reason) => {
            SimulatorError::Reverted {
                circuit: circuit.to_owned(),
                reason,
            }
        }
        other => SimulatorError::Apply(format!("circuit {circuit}: {other}")),
    }
}
