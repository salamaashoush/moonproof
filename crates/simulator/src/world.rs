//! Multi-contract offline simulation world (`SimWorld`).
//!
//! Coordinates multiple deployed contracts inside one deterministic in-memory
//! environment with automatic cross-contract resolution, atomic multi-contract
//! commits and rollbacks, Foundry-style cheatcodes (`warp`, `skip`, `prank`,
//! `start_prank`, `stop_prank`, `deal`, `snapshot`, `revert_to`,
//! `expect_revert`), dynamic witness reconfiguration, name-based ledger
//! inspection, structured state diffs, live ZKIR v3.2 verification across
//! caller and callee frames, static `MP001`–`MP005` privacy auditing, 5D
//! execution profiling, and circuit coverage tracking.

use std::collections::{BTreeMap, HashMap};
use std::future::Future;
use std::pin::pin;
use std::sync::Arc;
use std::task::{Context, Poll, Waker};
use std::time::Duration;

use web_time::Instant;

use moonproof_contracts::types::CoinPublicKey;
use moonproof_contracts::utils::zswap_utils::CompactZswapLocalState;
use moonproof_ledger::base_crypto::hash::HashOutput;
use moonproof_ledger::base_crypto::time::Timestamp;
use moonproof_ledger::coin_structure::coin::TokenType;
use moonproof_ledger::coin_structure::contract::ContractAddress;
use moonproof_ledger::ledger::structure::INITIAL_PARAMETERS;
use moonproof_ledger::onchain_runtime::state::ContractState;
use moonproof_ledger::storage::db::InMemoryDB;
use moonproof_runtime::executable::{CircuitCallContext, ConstructorContext, ExecuteCircuitResult};
use moonproof_runtime::{
    CallTreeOutcome, CalleeCall, CalleeContract, CrossContractSession, IrExecutable,
};
use moonproof_runtime_ir::{MoonIr, RuntimeValue};
use rand::SeedableRng as _;
use sha2::{Digest, Sha256};

use crate::cheats::{Coverage, ExpectedRevert};
use crate::diff::{diff_ledger, StateDiff};
use crate::error::{Result, SimulatorError};
use crate::ledger_inspect::{
    decode_aligned_value_by_descriptor, inspect_ledger, read_ledger_field, LedgerValue,
};
use crate::profiler::SimProfiler;
#[cfg(all(feature = "zkir-check", not(feature = "ledger8")))]
use crate::verify::ZkirVerifier;
use crate::verify::{assert_privacy_clean, audit_contract, AuditReport, ZkirCheckReport};
use crate::witness::{DynamicWitnesses, WitnessSnapshot};

struct DeployedContract {
    name: String,
    ir: Arc<MoonIr>,
    witnesses: DynamicWitnesses,
    executable: Arc<IrExecutable<DynamicWitnesses>>,
    contract_state: ContractState<InMemoryDB>,
    private_state: RuntimeValue,
    zswap_local_state: CompactZswapLocalState,
    #[cfg(all(feature = "zkir-check", not(feature = "ledger8")))]
    zkir_verifier: Option<Arc<ZkirVerifier>>,
}

#[derive(Clone)]
struct ContractSnapshot {
    name: String,
    ir: Arc<MoonIr>,
    witnesses: DynamicWitnesses,
    witness_snapshot: WitnessSnapshot,
    executable: Arc<IrExecutable<DynamicWitnesses>>,
    contract_state: ContractState<InMemoryDB>,
    private_state: RuntimeValue,
    zswap_local_state: CompactZswapLocalState,
    #[cfg(all(feature = "zkir-check", not(feature = "ledger8")))]
    zkir_verifier: Option<Arc<ZkirVerifier>>,
}

/// Captured atomic snapshot of an entire [`SimWorld`].
///
/// Captures every deployed contract's ledger state, private state, `ZSwap` local
/// state, dynamic witness state (including sequence cursors and call logs),
/// the world clock, and caller prank settings.
#[derive(Clone)]
pub struct WorldSnapshot {
    contracts: BTreeMap<ContractAddress, ContractSnapshot>,
    by_name: BTreeMap<String, ContractAddress>,
    clock: Timestamp,
    default_caller: CoinPublicKey,
    one_shot_prank: Option<CoinPublicKey>,
    persistent_prank: Option<CoinPublicKey>,
    next_deploy_nonce: u64,
}

impl std::fmt::Debug for WorldSnapshot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WorldSnapshot")
            .field("contracts", &self.by_name.keys().collect::<Vec<_>>())
            .field("clock", &self.clock)
            .field("one_shot_prank", &self.one_shot_prank.is_some())
            .field("persistent_prank", &self.persistent_prank.is_some())
            .finish_non_exhaustive()
    }
}

impl WorldSnapshot {
    /// Block timestamp at the moment the snapshot was captured.
    #[must_use]
    pub fn current_time(&self) -> Timestamp {
        self.clock
    }

    /// Number of contracts deployed at the moment the snapshot was captured.
    #[must_use]
    pub fn contract_count(&self) -> usize {
        self.contracts.len()
    }
}

/// Completed result of a [`SimWorld::call`] or [`SimWorld::call_named`]
/// invocation across a single contract or multi-contract call tree.
#[derive(Debug, Clone)]
pub struct WorldCallResult {
    /// Execution result of the root circuit invoked by the caller.
    pub root: ExecuteCircuitResult,
    /// Every cross-contract callee invocation in return order, paired with the
    /// callee's address and circuit name.
    pub callees: Vec<(ContractAddress, String, ExecuteCircuitResult)>,
    /// Live ZKIR v3.2 verification reports collected for the root and callee
    /// frames when `zkir_check` is enabled.
    pub zkir_reports: Vec<ZkirCheckReport>,
}

/// Multi-contract offline simulator with cross-contract call resolution,
/// atomic rollback, Foundry cheatcodes, live ZKIR v3.2 verification, privacy
/// auditing, and 5D execution profiling.
pub struct SimWorld {
    contracts: BTreeMap<ContractAddress, DeployedContract>,
    by_name: BTreeMap<String, ContractAddress>,
    clock: Timestamp,
    default_caller: CoinPublicKey,
    one_shot_prank: Option<CoinPublicKey>,
    persistent_prank: Option<CoinPublicKey>,
    zkir_check_enabled: bool,
    profiler: SimProfiler,
    coverage: Coverage,
    next_deploy_nonce: u64,
}

impl Default for SimWorld {
    fn default() -> Self {
        Self::new()
    }
}

impl std::fmt::Debug for SimWorld {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SimWorld")
            .field("contracts", &self.by_name.keys().collect::<Vec<_>>())
            .field("clock", &self.clock)
            .field("zkir_check_enabled", &self.zkir_check_enabled)
            .field("total_calls", &self.profiler.total_calls())
            .finish_non_exhaustive()
    }
}

impl SimWorld {
    /// Create a fresh, empty simulation world at timestamp `0`.
    #[must_use]
    pub fn new() -> Self {
        Self {
            contracts: BTreeMap::new(),
            by_name: BTreeMap::new(),
            clock: Timestamp::from_secs(0),
            default_caller: CoinPublicKey([0u8; 32]),
            one_shot_prank: None,
            persistent_prank: None,
            zkir_check_enabled: false,
            profiler: SimProfiler::new(),
            coverage: Coverage::default(),
            next_deploy_nonce: 0,
        }
    }

    /// Enable or disable live ZKIR v3.2 transcript verification on every call
    /// (builder form).
    #[must_use]
    pub fn with_zkir_check(mut self, enabled: bool) -> Self {
        self.zkir_check_enabled = enabled;
        self
    }

    /// Enable or disable live ZKIR v3.2 transcript verification on subsequent
    /// calls.
    pub fn set_zkir_check(&mut self, enabled: bool) {
        self.zkir_check_enabled = enabled;
    }

    /// Deploy a contract under an automatically generated unique name with
    /// empty [`DynamicWitnesses`].
    pub fn deploy(&mut self, ir: Arc<MoonIr>, ctor_args: RuntimeValue) -> Result<ContractAddress> {
        let name = format!("contract_{}", self.next_deploy_nonce);
        self.deploy_with_witnesses(name, ir, ctor_args, DynamicWitnesses::new())
    }

    /// Deploy a named contract with empty [`DynamicWitnesses`].
    pub fn deploy_named(
        &mut self,
        name: impl Into<String>,
        ir: Arc<MoonIr>,
        ctor_args: RuntimeValue,
    ) -> Result<ContractAddress> {
        self.deploy_with_witnesses(name, ir, ctor_args, DynamicWitnesses::new())
    }

    /// Deploy a named contract wired to the provided [`DynamicWitnesses`]
    /// provider.
    pub fn deploy_with_witnesses(
        &mut self,
        name: impl Into<String>,
        ir: Arc<MoonIr>,
        ctor_args: RuntimeValue,
        witnesses: DynamicWitnesses,
    ) -> Result<ContractAddress> {
        let name = name.into();
        if self.by_name.contains_key(&name) {
            return Err(SimulatorError::InvalidState(format!(
                "contract named '{name}' is already deployed in this world"
            )));
        }

        let caller_pk = self.effective_caller();
        let signing_key = moonproof_ledger::signatures::schnorr_signing_key(&[0x42u8; 32])
            .map_err(|e| SimulatorError::Genesis(format!("signing key: {e:?}")))?;
        let executable = Arc::new(
            IrExecutable::new(Arc::clone(&ir), Arc::new(witnesses.clone()))
                .with_contract_name(name.clone()),
        );
        let init = block_on_ready(executable.initialize(
            ConstructorContext {
                initial_private_state: RuntimeValue::Null,
                initial_zswap_local_state: CompactZswapLocalState::empty(caller_pk),
                coin_public_key: caller_pk,
                signing_key,
                time: Some(self.clock),
            },
            ctor_args,
        ))
        .map_err(|e| SimulatorError::Apply(format!("constructor for '{name}': {e}")))?;

        let nonce = self.next_deploy_nonce;
        self.next_deploy_nonce = self.next_deploy_nonce.wrapping_add(1);
        let address = derive_contract_address(nonce, &name);

        self.by_name.insert(name.clone(), address);
        self.contracts.insert(
            address,
            DeployedContract {
                name,
                ir,
                witnesses,
                executable,
                contract_state: init.initial_contract_state,
                private_state: init.initial_private_state,
                zswap_local_state: init.initial_zswap_local_state,
                #[cfg(all(feature = "zkir-check", not(feature = "ledger8")))]
                zkir_verifier: None,
            },
        );

        Ok(address)
    }

    /// Look up the [`ContractAddress`] of a contract deployed under `name`.
    #[must_use]
    pub fn address_of(&self, name: &str) -> Option<ContractAddress> {
        self.by_name.get(name).copied()
    }

    /// Return all deployed contract addresses in deterministic order.
    #[must_use]
    pub fn contract_addresses(&self) -> Vec<ContractAddress> {
        self.contracts.keys().copied().collect()
    }

    /// Borrow the raw [`ContractState`] of the contract at `addr`.
    pub fn contract_state(&self, addr: &ContractAddress) -> Result<&ContractState<InMemoryDB>> {
        Ok(&self.contract(addr)?.contract_state)
    }

    /// Borrow the [`MoonIr`] of the contract at `addr`.
    pub fn contract_ir(&self, addr: &ContractAddress) -> Result<&Arc<MoonIr>> {
        Ok(&self.contract(addr)?.ir)
    }

    // --- Calls --------------------------------------------------------------

    /// Invoke `circuit` on the contract at `addr`, automatically resolving any
    /// cross-contract calls across all contracts deployed in this world.
    ///
    /// Mutated states across the caller and every callee are committed
    /// atomically only after both execution and (when enabled) live ZKIR v3.2
    /// verification succeed. On any revert or verification failure, every
    /// contract's ledger state, private state, `ZSwap` state, and witness state
    /// remain completely untouched.
    #[allow(clippy::needless_pass_by_value)]
    pub fn call(
        &mut self,
        addr: &ContractAddress,
        circuit: &str,
        args: RuntimeValue,
    ) -> Result<WorldCallResult> {
        let caller_pk = self.take_call_caller();

        let (root_name, root_exec, root_ctx, root_witness_snap) = {
            let root = self.contract(addr)?;
            let ctx = CircuitCallContext {
                contract_address: *addr,
                contract_state: root.contract_state.clone(),
                private_state: root.private_state.clone(),
                ledger_parameters: INITIAL_PARAMETERS.clone(),
                coin_public_key: caller_pk,
                tblock: self.clock,
            };
            (
                root.name.clone(),
                Arc::clone(&root.executable),
                ctx,
                root.witnesses.snapshot(),
            )
        };

        let started = Instant::now();
        let outcome = self.run_call_tree(&root_exec, circuit, &root_ctx, &args);
        let elapsed = started.elapsed();

        let tree = match outcome {
            Ok(tree) => tree,
            Err(err) => {
                self.rollback_failed_call(addr, &root_name, circuit, root_witness_snap, elapsed);
                return Err(err);
            }
        };

        let callees: Vec<(ContractAddress, String, ExecuteCircuitResult)> = tree
            .callees
            .iter()
            .map(|c| {
                (
                    c.contract_address,
                    c.circuit_id.clone(),
                    self.callee_call_to_result(c),
                )
            })
            .collect();

        // Verify live ZKIR v3.2 transcripts before committing any state.
        let verified = match self.verify_call_tree(addr, circuit, &tree.root, &callees) {
            Ok(v) => v,
            Err(err) => {
                self.rollback_failed_call(addr, &root_name, circuit, root_witness_snap, elapsed);
                return Err(err);
            }
        };

        // Atomically commit every mutated callee state, then the root state.
        for (callee_addr, _, callee_exec) in &callees {
            if let Some(callee) = self.contracts.get_mut(callee_addr) {
                callee.contract_state = callee_exec.next_contract_state.clone();
                callee.zswap_local_state = callee_exec.next_zswap_local_state.clone();
            }
        }
        if let Some(root) = self.contracts.get_mut(addr) {
            root.contract_state = tree.root.next_contract_state.clone();
            root.private_state = tree.root.next_private_state.clone();
            root.zswap_local_state = tree.root.next_zswap_local_state.clone();
        }

        self.record_call_tree_metrics(
            &root_name, circuit, elapsed, &tree.root, &callees, &verified,
        );

        Ok(WorldCallResult {
            root: tree.root,
            callees,
            zkir_reports: verified.reports,
        })
    }

    /// Invoke `circuit` on the contract deployed under `name`.
    pub fn call_named(
        &mut self,
        name: &str,
        circuit: &str,
        args: RuntimeValue,
    ) -> Result<WorldCallResult> {
        let addr = self.address_of(name).ok_or_else(|| {
            SimulatorError::InvalidState(format!("no contract named '{name}' deployed in world"))
        })?;
        self.call(&addr, circuit, args)
    }

    /// Invoke `circuit` on `addr` and compute per-contract [`StateDiff`]s for
    /// every contract whose ledger state changed.
    pub fn call_with_diff(
        &mut self,
        addr: &ContractAddress,
        circuit: &str,
        args: RuntimeValue,
    ) -> Result<(WorldCallResult, BTreeMap<ContractAddress, StateDiff>)> {
        let before = self.inspect_all_ledgers()?;
        let res = self.call(addr, circuit, args)?;
        let after = self.inspect_all_ledgers()?;
        let diffs = diff_world_ledgers(&before, &after);
        Ok((res, diffs))
    }

    // --- Foundry cheatcodes -------------------------------------------------

    /// Set the world block timestamp used for subsequent calls and deploys.
    pub fn warp(&mut self, ts: Timestamp) {
        self.clock = ts;
    }

    /// Advance the world block timestamp forward by `secs` seconds.
    pub fn skip(&mut self, secs: u64) {
        self.clock = Timestamp::from_secs(self.clock.to_secs().saturating_add(secs));
    }

    /// Current world block timestamp.
    #[must_use]
    pub fn current_time(&self) -> Timestamp {
        self.clock
    }

    /// Override the caller's [`CoinPublicKey`] for the **next call only**.
    pub fn prank(&mut self, pk: CoinPublicKey) {
        self.one_shot_prank = Some(pk);
    }

    /// Override the caller's [`CoinPublicKey`] persistently until
    /// [`Self::stop_prank`] is called.
    pub fn start_prank(&mut self, pk: CoinPublicKey) {
        self.persistent_prank = Some(pk);
    }

    /// Clear any active one-shot or persistent caller prank.
    pub fn stop_prank(&mut self) {
        self.one_shot_prank = None;
        self.persistent_prank = None;
    }

    /// Set the token balance of `token` on the contract at `addr`.
    pub fn deal(&mut self, addr: &ContractAddress, token: TokenType, amount: u128) -> Result<()> {
        let contract = self.contract_mut(addr)?;
        contract.contract_state.balance = if amount == 0 {
            contract.contract_state.balance.remove(&token)
        } else {
            contract.contract_state.balance.insert(token, amount)
        };
        Ok(())
    }

    /// Read the balance of `token` held by the contract at `addr`.
    pub fn balance(&self, addr: &ContractAddress, token: TokenType) -> Result<u128> {
        let contract = self.contract(addr)?;
        Ok(contract
            .contract_state
            .balance
            .get(&token)
            .map_or(0, |b| *b))
    }

    /// Configure a constant witness return value on the contract at `addr`.
    pub fn set_witness(
        &self,
        addr: &ContractAddress,
        name: impl Into<String>,
        val: RuntimeValue,
    ) -> Result<()> {
        self.contract(addr)?.witnesses.set_const(name, val);
        Ok(())
    }

    /// Borrow the [`DynamicWitnesses`] handle for the contract at `addr`.
    pub fn witnesses(&self, addr: &ContractAddress) -> Result<&DynamicWitnesses> {
        Ok(&self.contract(addr)?.witnesses)
    }

    /// Capture an atomic snapshot of all contracts, witnesses, clock, and
    /// prank state in this world.
    #[must_use]
    pub fn snapshot(&self) -> WorldSnapshot {
        let contracts = self
            .contracts
            .iter()
            .map(|(addr, c)| {
                (
                    *addr,
                    ContractSnapshot {
                        name: c.name.clone(),
                        ir: Arc::clone(&c.ir),
                        witnesses: c.witnesses.clone(),
                        witness_snapshot: c.witnesses.snapshot(),
                        executable: Arc::clone(&c.executable),
                        contract_state: c.contract_state.clone(),
                        private_state: c.private_state.clone(),
                        zswap_local_state: c.zswap_local_state.clone(),
                        #[cfg(all(feature = "zkir-check", not(feature = "ledger8")))]
                        zkir_verifier: c.zkir_verifier.clone(),
                    },
                )
            })
            .collect();

        WorldSnapshot {
            contracts,
            by_name: self.by_name.clone(),
            clock: self.clock,
            default_caller: self.default_caller,
            one_shot_prank: self.one_shot_prank,
            persistent_prank: self.persistent_prank,
            next_deploy_nonce: self.next_deploy_nonce,
        }
    }

    /// Atomically restore every contract, witness provider, clock, and prank
    /// setting to the state captured in `snap`.
    pub fn revert_to(&mut self, snap: WorldSnapshot) {
        let mut restored = BTreeMap::new();
        for (addr, cs) in snap.contracts {
            cs.witnesses.revert_to(cs.witness_snapshot);
            restored.insert(
                addr,
                DeployedContract {
                    name: cs.name,
                    ir: cs.ir,
                    witnesses: cs.witnesses,
                    executable: cs.executable,
                    contract_state: cs.contract_state,
                    private_state: cs.private_state,
                    zswap_local_state: cs.zswap_local_state,
                    #[cfg(all(feature = "zkir-check", not(feature = "ledger8")))]
                    zkir_verifier: cs.zkir_verifier,
                },
            );
        }
        self.contracts = restored;
        self.by_name = snap.by_name;
        self.clock = snap.clock;
        self.default_caller = snap.default_caller;
        self.one_shot_prank = snap.one_shot_prank;
        self.persistent_prank = snap.persistent_prank;
        self.next_deploy_nonce = snap.next_deploy_nonce;
    }

    /// Assert that invoking `circuit` on `addr` fails matching `expected`,
    /// restoring the entire world snapshot afterward so zero state across any
    /// contract is mutated.
    #[allow(clippy::needless_pass_by_value)]
    pub fn expect_revert(
        &mut self,
        addr: &ContractAddress,
        circuit: &str,
        args: RuntimeValue,
        expected: ExpectedRevert,
    ) -> Result<SimulatorError> {
        let snap = self.snapshot();
        let outcome = self.call(addr, circuit, args);
        self.revert_to(snap);
        match outcome {
            Ok(_) => Err(SimulatorError::Apply(format!(
                "expect_revert: circuit {circuit} succeeded but a revert was expected"
            ))),
            Err(err) => {
                if expected.matches(&err) {
                    Ok(err)
                } else {
                    Err(SimulatorError::Apply(format!(
                        "expect_revert: circuit {circuit} reverted but message did not match {expected:?}: {err}"
                    )))
                }
            }
        }
    }

    /// Named convenience wrapper over [`Self::expect_revert`].
    pub fn expect_revert_named(
        &mut self,
        name: &str,
        circuit: &str,
        args: RuntimeValue,
        expected: ExpectedRevert,
    ) -> Result<SimulatorError> {
        let addr = self.address_of(name).ok_or_else(|| {
            SimulatorError::InvalidState(format!("no contract named '{name}' deployed in world"))
        })?;
        self.expect_revert(&addr, circuit, args, expected)
    }

    // --- Inspection & Auditing ----------------------------------------------

    /// Read a single named ledger field from the contract at `addr`.
    pub fn read_ledger(&self, addr: &ContractAddress, field: &str) -> Result<LedgerValue> {
        let contract = self.contract(addr)?;
        read_ledger_field(&contract.ir, &contract.contract_state, field)
    }

    /// Decode every declared ledger field of the contract at `addr`.
    pub fn inspect_ledger(&self, addr: &ContractAddress) -> Result<BTreeMap<String, LedgerValue>> {
        let contract = self.contract(addr)?;
        inspect_ledger(&contract.ir, &contract.contract_state)
    }

    /// Run the static `MP001`–`MP005` privacy auditor over the contract at
    /// `addr`.
    pub fn audit(&self, addr: &ContractAddress) -> Result<AuditReport> {
        let contract = self.contract(addr)?;
        Ok(audit_contract(&contract.name, &contract.ir))
    }

    /// Audit the contract at `addr` and error if any warning (`Medium`) or
    /// error (`High`) privacy finding is present.
    pub fn assert_privacy_clean(&self, addr: &ContractAddress) -> Result<AuditReport> {
        let contract = self.contract(addr)?;
        assert_privacy_clean(&contract.name, &contract.ir)
    }

    /// Borrow the 5D execution profiler accumulating stats for every call in
    /// this world.
    #[must_use]
    pub fn profiler(&self) -> &SimProfiler {
        &self.profiler
    }

    /// Mutably borrow the 5D execution profiler (for example, to clear
    /// recorded samples between phases).
    pub fn profiler_mut(&mut self) -> &mut SimProfiler {
        &mut self.profiler
    }

    /// Borrow the circuit coverage tracker for this world.
    #[must_use]
    pub fn coverage(&self) -> &Coverage {
        &self.coverage
    }

    /// Mutably borrow the circuit coverage tracker for this world.
    pub fn coverage_mut(&mut self) -> &mut Coverage {
        &mut self.coverage
    }

    // --- Internal helpers ---------------------------------------------------

    pub(crate) fn inspect_all_ledgers(
        &self,
    ) -> Result<BTreeMap<ContractAddress, BTreeMap<String, LedgerValue>>> {
        let mut all = BTreeMap::new();
        for (addr, contract) in &self.contracts {
            all.insert(
                *addr,
                inspect_ledger(&contract.ir, &contract.contract_state)?,
            );
        }
        Ok(all)
    }

    fn effective_caller(&self) -> CoinPublicKey {
        self.one_shot_prank
            .or(self.persistent_prank)
            .unwrap_or(self.default_caller)
    }

    fn take_call_caller(&mut self) -> CoinPublicKey {
        self.one_shot_prank
            .take()
            .or(self.persistent_prank)
            .unwrap_or(self.default_caller)
    }

    fn contract(&self, addr: &ContractAddress) -> Result<&DeployedContract> {
        self.contracts.get(addr).ok_or_else(|| {
            SimulatorError::InvalidState(format!(
                "no contract deployed at {}",
                moonproof_runtime::contract_address_to_hex(addr)
            ))
        })
    }

    fn contract_mut(&mut self, addr: &ContractAddress) -> Result<&mut DeployedContract> {
        self.contracts.get_mut(addr).ok_or_else(|| {
            SimulatorError::InvalidState(format!(
                "no contract deployed at {}",
                moonproof_runtime::contract_address_to_hex(addr)
            ))
        })
    }

    fn callee_call_to_result(&self, call: &CalleeCall) -> ExecuteCircuitResult {
        let decoded_result = self
            .contracts
            .get(&call.contract_address)
            .and_then(|c| {
                c.ir.circuits
                    .iter()
                    .find(|circ| circ.exported && circ.name == call.circuit_id)
            })
            .map_or(RuntimeValue::Null, |circ| {
                decode_aligned_value_by_descriptor(&call.output, &circ.result_type)
            });

        ExecuteCircuitResult {
            effects: call.effects.clone(),
            next_contract_state: call.next_contract_state.clone(),
            next_private_state: RuntimeValue::Null,
            next_zswap_local_state: call.zswap_local_state.clone(),
            emitted_events: Vec::new(),
            input: call.input.clone(),
            output: call.output.clone(),
            result: decoded_result,
            public_transcript: call.public_transcript.clone(),
            private_transcript_outputs: call.private_transcript_outputs.clone(),
            popeq_read_results: call.popeq_read_results.clone(),
            trace: None,
        }
    }

    fn run_call_tree(
        &self,
        root_exec: &IrExecutable<DynamicWitnesses>,
        circuit: &str,
        root_ctx: &CircuitCallContext,
        args: &RuntimeValue,
    ) -> Result<moonproof_runtime::CallTreeResult> {
        let rng_seed = self
            .clock
            .to_secs()
            .wrapping_mul(0x9E37_79B9_7F4A_7C15)
            .wrapping_add(self.profiler.total_calls() as u64);
        let mut rng = rand::rngs::StdRng::seed_from_u64(rng_seed);
        let mut session = CrossContractSession::new();
        loop {
            match block_on_ready(root_exec.execute_call_tree(
                &mut rng,
                circuit,
                root_ctx.clone(),
                args.clone(),
                &mut session,
            )) {
                Ok(CallTreeOutcome::Executed(tree)) => return Ok(*tree),
                Ok(CallTreeOutcome::CalleeRequired(callee_addr)) => {
                    let hex = moonproof_runtime::contract_address_to_hex(&callee_addr);
                    if session.callee(&callee_addr).is_some() {
                        return Err(SimulatorError::Apply(format!(
                            "circuit {circuit}: callee {hex} was already bound and requested again"
                        )));
                    }
                    let Some(callee) = self.contracts.get(&callee_addr) else {
                        return Err(SimulatorError::Apply(format!(
                            "circuit {circuit}: no contract deployed at {hex}"
                        )));
                    };
                    session.bind_callee(
                        callee_addr,
                        CalleeContract {
                            ir: Arc::clone(&callee.ir),
                            state: callee.contract_state.clone(),
                            verifier_keys: HashMap::new(),
                        },
                    );
                }
                Err(err) => return Err(circuit_error(circuit, err)),
            }
        }
    }

    fn rollback_failed_call(
        &mut self,
        addr: &ContractAddress,
        root_name: &str,
        circuit: &str,
        witness_snap: WitnessSnapshot,
        elapsed: Duration,
    ) {
        if let Some(root) = self.contracts.get(addr) {
            root.witnesses.revert_to(witness_snap);
        }
        self.coverage
            .record(format!("{root_name}::{circuit}"), false);
        self.profiler.record_failure(root_name, circuit, elapsed);
    }

    fn record_call_tree_metrics(
        &mut self,
        root_name: &str,
        circuit: &str,
        elapsed: Duration,
        root_res: &ExecuteCircuitResult,
        callees: &[(ContractAddress, String, ExecuteCircuitResult)],
        verified: &VerifiedCallTree,
    ) {
        self.coverage
            .record(format!("{root_name}::{circuit}"), true);
        self.profiler.record_result(
            root_name,
            circuit,
            elapsed,
            root_res,
            verified.root_stats.map(|(instrs, _)| instrs),
            verified.root_stats.map(|(_, k)| k),
        );

        for (idx, (callee_addr, callee_circuit, callee_exec)) in callees.iter().enumerate() {
            let callee_name = self.contracts.get(callee_addr).map_or_else(
                || moonproof_runtime::contract_address_to_hex(callee_addr),
                |c| c.name.clone(),
            );
            let stats = verified.callee_stats.get(idx).copied().flatten();
            self.coverage
                .record(format!("{callee_name}::{callee_circuit}"), true);
            self.profiler.record_result(
                &callee_name,
                callee_circuit,
                Duration::ZERO,
                callee_exec,
                stats.map(|(instrs, _)| instrs),
                stats.map(|(_, k)| k),
            );
        }
    }

    #[cfg(all(feature = "zkir-check", not(feature = "ledger8")))]
    fn get_or_compile_verifier(&mut self, addr: &ContractAddress) -> Result<Arc<ZkirVerifier>> {
        let contract = self.contract_mut(addr)?;
        if let Some(verifier) = &contract.zkir_verifier {
            return Ok(Arc::clone(verifier));
        }
        let compiled = Arc::new(ZkirVerifier::compile(&contract.ir)?);
        contract.zkir_verifier = Some(Arc::clone(&compiled));
        Ok(compiled)
    }

    #[cfg(all(feature = "zkir-check", not(feature = "ledger8")))]
    fn verify_call_tree(
        &mut self,
        root_addr: &ContractAddress,
        root_circuit: &str,
        root_res: &ExecuteCircuitResult,
        callees: &[(ContractAddress, String, ExecuteCircuitResult)],
    ) -> Result<VerifiedCallTree> {
        if !self.zkir_check_enabled {
            return Ok(VerifiedCallTree {
                reports: Vec::new(),
                root_stats: None,
                callee_stats: vec![None; callees.len()],
            });
        }

        let mut reports = Vec::with_capacity(1 + callees.len());

        let root_provable = self
            .contract(root_addr)?
            .ir
            .circuits
            .iter()
            .any(|c| c.exported && c.proof && c.name == root_circuit);
        let root_stats = if root_provable {
            let verifier = self.get_or_compile_verifier(root_addr)?;
            let report = verifier.verify_call(root_circuit, root_res)?;
            let stats = (report.instruction_count, report.halo2_k);
            reports.push(report);
            Some(stats)
        } else {
            None
        };

        let mut callee_stats = Vec::with_capacity(callees.len());
        for (callee_addr, callee_circuit, callee_exec) in callees {
            let callee_provable = self
                .contract(callee_addr)?
                .ir
                .circuits
                .iter()
                .any(|c| c.exported && c.proof && c.name == *callee_circuit);
            if callee_provable {
                let verifier = self.get_or_compile_verifier(callee_addr)?;
                let report = verifier.verify_call(callee_circuit, callee_exec)?;
                let stats = (report.instruction_count, report.halo2_k);
                reports.push(report);
                callee_stats.push(Some(stats));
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
        &mut self,
        _root_addr: &ContractAddress,
        _root_circuit: &str,
        _root_res: &ExecuteCircuitResult,
        callees: &[(ContractAddress, String, ExecuteCircuitResult)],
    ) -> Result<VerifiedCallTree> {
        Ok(VerifiedCallTree {
            reports: Vec::new(),
            root_stats: None,
            callee_stats: vec![None; callees.len()],
        })
    }
}

struct VerifiedCallTree {
    reports: Vec<ZkirCheckReport>,
    root_stats: Option<(usize, u32)>,
    callee_stats: Vec<Option<(usize, u32)>>,
}

pub(crate) fn diff_world_ledgers(
    before: &BTreeMap<ContractAddress, BTreeMap<String, LedgerValue>>,
    after: &BTreeMap<ContractAddress, BTreeMap<String, LedgerValue>>,
) -> BTreeMap<ContractAddress, StateDiff> {
    let mut diffs = BTreeMap::new();
    let empty = BTreeMap::new();
    for (addr, after_fields) in after {
        let before_fields = before.get(addr).unwrap_or(&empty);
        let diff = diff_ledger(before_fields, after_fields);
        if !diff.is_empty() {
            diffs.insert(*addr, diff);
        }
    }
    for (addr, before_fields) in before {
        if !after.contains_key(addr) {
            let diff = diff_ledger(before_fields, &empty);
            if !diff.is_empty() {
                diffs.insert(*addr, diff);
            }
        }
    }
    diffs
}

fn derive_contract_address(nonce: u64, name: &str) -> ContractAddress {
    let mut hasher = Sha256::new();
    hasher.update(b"moonproof-sim-world-v1:");
    hasher.update(nonce.to_le_bytes());
    hasher.update(b":");
    hasher.update(name.as_bytes());
    let digest: [u8; 32] = hasher.finalize().into();
    ContractAddress(HashOutput(digest))
}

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

/// Poll an already-synchronous [`IrExecutable`] future to completion without
/// requiring a Tokio runtime.
fn block_on_ready<F: Future>(fut: F) -> F::Output {
    let waker = Waker::noop();
    let mut cx = Context::from_waker(waker);
    let mut fut = pin!(fut);
    match fut.as_mut().poll(&mut cx) {
        Poll::Ready(out) => out,
        Poll::Pending => {
            unreachable!("IrExecutable futures are synchronous and resolve on first poll")
        }
    }
}
