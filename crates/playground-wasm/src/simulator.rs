//! In-browser Midnight Compact simulator, privacy auditor, ZKIR profiler,
//! coverage tracker, and execution tracer.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use moonproof_ir::RuntimeValue;
use moonproof_ir::ir::{MoonIr, SourceSpan};
use moonproof_ledger::base_crypto::hash::HashOutput;
use moonproof_ledger::base_crypto::time::Timestamp;
use moonproof_ledger::coin_structure::contract::ContractAddress;
use moonproof_ledger::ledger::structure::INITIAL_PARAMETERS;
use moonproof_ledger::onchain_runtime::state::ContractState;
use moonproof_ledger::storage::db::InMemoryDB;
use moonproof_privacy_audit::{
    AuditRule, StaticAuditOptions, StaticFinding, audit_ir, format_sarif,
};
use moonproof_vm::coverage::{CircuitIrCoverage, IrCoverageCollector, IrCoverageSnapshot};
use moonproof_vm::executable::{CircuitCallContext, ConstructorContext};
use moonproof_vm::ir::witnesses::{ScriptedWitnesses, WitnessResult};
use moonproof_vm::ledger as rt_ledger;
use moonproof_vm::moon_vm::{LedgerFieldSchema, MoonVm};
use moonproof_vm::trace::{ExecutionTrace, TraceEvent, TraceLevel};
use moonproof_vm::types::CoinPublicKey;
use moonproof_vm::walker as rt_walker;
use moonproof_vm::zswap_local::CompactZswapLocalState;
use rand::SeedableRng;
use rand::rngs::StdRng;
use serde::{Deserialize, Serialize};
use serde_json::{Value as JsonValue, json};
use sha2::{Digest, Sha256};

use crate::accounts::{
    DevAccount, account_from_mnemonic, default_dev_accounts, generate_mnemonic, validate_mnemonic,
};
use crate::codegen_bridge::{GeneratedBinding, emit_binding};
use crate::introspect::{
    ContractSurface, default_json_for_type, introspect_ir, json_to_runtime_value,
    json_to_runtime_value_untyped, runtime_value_to_json,
};
use crate::profiler::{ContractProfileReport, profile_contract};

/// A compiled contract registered in the playground workspace.
#[derive(Clone)]
struct CompiledContract {
    name: String,
    cbor: Vec<u8>,
    ir: Arc<MoonIr>,
    surface: ContractSurface,
    zkir_files: BTreeMap<String, Vec<u8>>,
}

/// Live deployed contract instance on the in-browser Midnight simulator.
#[derive(Clone)]
struct DeployedContract {
    address: String,
    address_bytes: [u8; 32],
    contract_name: String,
    deployer: String,
    deployed_at_block: u64,
    deployed_at_secs: u64,
    state: ContractState<InMemoryDB>,
    private_states: BTreeMap<String, RuntimeValue>,
    witness_overrides: BTreeMap<String, JsonValue>,
    coverage_collector: IrCoverageCollector,
    call_count: u64,
}

/// Snapshot of the full simulator state for instant time-travel / revert.
#[derive(Clone)]
struct SimulatorSnapshot {
    id: u64,
    label: String,
    block_height: u64,
    block_time_secs: u64,
    accounts: Vec<DevAccount>,
    deployed: BTreeMap<String, DeployedContract>,
    next_deploy_nonce: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeployedSummary {
    pub address: String,
    pub contract_name: String,
    pub deployer: String,
    pub deployed_at_block: u64,
    pub deployed_at_secs: u64,
    pub call_count: u64,
    pub surface: ContractSurface,
    pub ledger: JsonValue,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DynamicLeakFinding {
    pub rule: String,
    pub severity: String,
    pub witness: String,
    pub sink: String,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CallOutcome {
    pub ok: bool,
    pub simulated: bool,
    pub address: String,
    pub contract_name: String,
    pub circuit: String,
    pub sender: String,
    pub block_height: u64,
    pub block_time_secs: u64,
    pub duration_ms: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<JsonValue>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub ledger_before: JsonValue,
    pub ledger_after: JsonValue,
    pub private_state_after: JsonValue,
    pub trace_text: String,
    pub trace: Vec<TraceStep>,
    pub dynamic_leaks: Vec<DynamicLeakFinding>,
    pub coverage: CoverageSummary,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub circuit_profile: Option<crate::profiler::CircuitProfile>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CoverageSummary {
    pub circuits_hit: usize,
    pub circuits_total: usize,
    pub branches_hit: usize,
    pub branches_total: usize,
    pub asserts_passed: usize,
    pub asserts_reverted: usize,
    pub asserts_total: usize,
    pub ledger_ops_hit: usize,
    pub ledger_ops_total: usize,
    pub emits_hit: usize,
    pub emits_total: usize,
    /// Each circuit's own counts, exported and internal, in the contract's order.
    pub circuits: Vec<CircuitCoverage>,
    pub lcov: String,
}

/// One circuit's coverage, and where it is written.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CircuitCoverage {
    pub circuit: String,
    pub exported: bool,
    pub calls: u64,
    pub branches_hit: usize,
    pub branches_total: usize,
    /// Asserts that ran, passing or reverting.
    pub asserts_hit: usize,
    pub asserts_total: usize,
    pub ledger_ops_hit: usize,
    pub ledger_ops_total: usize,
    pub emits_hit: usize,
    pub emits_total: usize,
    /// Its declaration in the Compact source, when the lift placed it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub span: Option<SourceSpan>,
    /// Its `return`, when the lift placed it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub return_span: Option<SourceSpan>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NetworkStateInfo {
    pub network: String,
    pub ledger_era: String,
    pub block_height: u64,
    pub block_time_secs: u64,
    pub account_count: usize,
    pub compiled_contracts: Vec<String>,
    pub deployed_count: usize,
    pub snapshots: Vec<SnapshotSummary>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SnapshotSummary {
    pub id: u64,
    pub label: String,
    pub block_height: u64,
    pub block_time_secs: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuditResultBundle {
    pub contract: String,
    pub circuits_analyzed: usize,
    pub witnesses_found: Vec<String>,
    /// What the project's audit reports, then what its `[audit] allow`
    /// lets through, marked `allowed`.
    pub findings: Vec<AuditedFinding>,
    /// SARIF 2.1.0 of `findings`, one result each in the same order, the
    /// allowed ones suppressed.
    pub sarif: JsonValue,
}

/// A finding as the playground shows it: the audit's own, with its sink in
/// the audit's words and whether the allowlist lets it through.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuditedFinding {
    #[serde(flatten)]
    pub finding: StaticFinding,
    /// "exported circuit return", "ledger `round` (Counter.increment)".
    pub sink_text: String,
    pub allowed: bool,
}

/// A rule the audit checks, as the playground lists it.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuditRuleInfo {
    pub id: String,
    pub slug: String,
    /// The slug as words: "Direct witness disclosure".
    pub title: String,
    pub description: String,
    pub severity: String,
}

/// Every rule the audit checks, in its order.
#[must_use]
pub fn audit_rules() -> Vec<AuditRuleInfo> {
    AuditRule::ALL
        .iter()
        .map(|rule| {
            let words = rule.slug().replace('-', " ");
            let mut title = words[..1].to_uppercase();
            title.push_str(&words[1..]);
            AuditRuleInfo {
                id: rule.id().to_owned(),
                slug: rule.slug().to_owned(),
                title,
                description: rule.short_description().to_owned(),
                severity: rule.default_severity().as_str().to_owned(),
            }
        })
        .collect()
}

/// Core stateful in-browser Midnight playground engine.
pub struct PlaygroundEngine {
    accounts: Vec<DevAccount>,
    compiled: BTreeMap<String, CompiledContract>,
    deployed: BTreeMap<String, DeployedContract>,
    block_height: u64,
    block_time_secs: u64,
    next_deploy_nonce: u64,
    snapshots: Vec<SimulatorSnapshot>,
    next_snapshot_id: u64,
}

impl Default for PlaygroundEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl PlaygroundEngine {
    #[must_use]
    pub fn new() -> Self {
        Self {
            accounts: default_dev_accounts(),
            compiled: BTreeMap::new(),
            deployed: BTreeMap::new(),
            block_height: 1,
            block_time_secs: 1_760_000_000,
            next_deploy_nonce: 1,
            snapshots: Vec::new(),
            next_snapshot_id: 1,
        }
    }

    /// Reset deployed contracts, snapshots, and block state while keeping
    /// registered compiled artifacts intact.
    pub fn reset_network(&mut self) {
        self.accounts = default_dev_accounts();
        self.deployed.clear();
        self.block_height = 1;
        self.block_time_secs = 1_760_000_000;
        self.next_deploy_nonce = 1;
        self.snapshots.clear();
        self.next_snapshot_id = 1;
    }

    /// Clear everything including compiled contract artifacts (when switching workspaces).
    pub fn clear_all(&mut self) {
        self.compiled.clear();
        self.reset_network();
    }

    #[must_use]
    pub fn network_info(&self) -> NetworkStateInfo {
        NetworkStateInfo {
            network: "local-simulator".to_owned(),
            ledger_era: moonproof_ledger::GENERATION.to_owned(),
            block_height: self.block_height,
            block_time_secs: self.block_time_secs,
            account_count: self.accounts.len(),
            compiled_contracts: self.compiled.keys().cloned().collect(),
            deployed_count: self.deployed.len(),
            snapshots: self
                .snapshots
                .iter()
                .map(|s| SnapshotSummary {
                    id: s.id,
                    label: s.label.clone(),
                    block_height: s.block_height,
                    block_time_secs: s.block_time_secs,
                })
                .collect(),
        }
    }

    #[must_use]
    pub fn accounts(&self) -> &[DevAccount] {
        &self.accounts
    }

    pub fn fund_account(
        &mut self,
        name: &str,
        night: u64,
        dust: u64,
    ) -> Result<DevAccount, String> {
        let acct = self
            .accounts
            .iter_mut()
            .find(|a| a.name == name)
            .ok_or_else(|| format!("unknown account `{name}`"))?;
        acct.night_balance = acct.night_balance.saturating_add(night);
        acct.dust_balance = acct.dust_balance.saturating_add(dust);
        Ok(acct.clone())
    }

    pub fn transfer_night(
        &mut self,
        from: &str,
        to: &str,
        amount: u64,
    ) -> Result<JsonValue, String> {
        let from_idx = self
            .accounts
            .iter()
            .position(|a| a.name == from)
            .ok_or_else(|| format!("unknown sender account `{from}`"))?;
        let to_idx = self
            .accounts
            .iter()
            .position(|a| a.name == to)
            .ok_or_else(|| format!("unknown recipient account `{to}`"))?;
        if self.accounts[from_idx].night_balance < amount {
            return Err(format!(
                "insufficient NIGHT balance on `{from}` (have {}, need {amount})",
                self.accounts[from_idx].night_balance
            ));
        }
        self.accounts[from_idx].night_balance -= amount;
        self.accounts[to_idx].night_balance =
            self.accounts[to_idx].night_balance.saturating_add(amount);
        self.block_height += 1;
        Ok(json!({
            "from": from,
            "to": to,
            "amount": amount,
            "blockHeight": self.block_height,
        }))
    }

    pub fn create_wallet_account(
        &mut self,
        name: &str,
        mnemonic_opt: Option<&str>,
    ) -> Result<DevAccount, String> {
        let clean = name.trim();
        if clean.is_empty() {
            return Err("account name must not be empty".to_owned());
        }
        if self.accounts.iter().any(|a| a.name == clean) {
            return Err(format!("account `{clean}` already exists"));
        }
        let phrase = match mnemonic_opt {
            Some(p) if !p.trim().is_empty() => p.trim().to_owned(),
            _ => generate_mnemonic(12)?,
        };
        let acct = account_from_mnemonic(clean, &phrase)?;
        self.accounts.push(acct.clone());
        Ok(acct)
    }

    #[must_use]
    pub fn validate_mnemonic(phrase: &str) -> bool {
        validate_mnemonic(phrase)
    }

    pub fn generate_mnemonic(words: usize) -> Result<String, String> {
        generate_mnemonic(words)
    }

    /// Advance the simulator block clock by `delta_secs` seconds.
    pub fn warp(&mut self, delta_secs: u64) -> NetworkStateInfo {
        self.block_time_secs = self.block_time_secs.saturating_add(delta_secs);
        self.block_height += 1;
        self.network_info()
    }

    /// Advance the simulator block height by `blocks`.
    pub fn mine_blocks(&mut self, blocks: u64) -> NetworkStateInfo {
        let count = blocks.max(1);
        self.block_height = self.block_height.saturating_add(count);
        self.block_time_secs = self.block_time_secs.saturating_add(count.saturating_mul(6));
        self.network_info()
    }

    /// Capture a named snapshot of all simulator state.
    pub fn snapshot(&mut self, label: Option<&str>) -> SnapshotSummary {
        let id = self.next_snapshot_id;
        self.next_snapshot_id += 1;
        let lbl = label
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map_or_else(|| format!("Snapshot #{id}"), str::to_owned);
        self.snapshots.push(SimulatorSnapshot {
            id,
            label: lbl.clone(),
            block_height: self.block_height,
            block_time_secs: self.block_time_secs,
            accounts: self.accounts.clone(),
            deployed: self.deployed.clone(),
            next_deploy_nonce: self.next_deploy_nonce,
        });
        SnapshotSummary {
            id,
            label: lbl,
            block_height: self.block_height,
            block_time_secs: self.block_time_secs,
        }
    }

    /// Revert simulator state to snapshot `id`.
    pub fn revert_snapshot(&mut self, id: u64) -> Result<NetworkStateInfo, String> {
        let pos = self
            .snapshots
            .iter()
            .position(|s| s.id == id)
            .ok_or_else(|| format!("snapshot #{id} not found"))?;
        let snap = self.snapshots[pos].clone();
        self.block_height = snap.block_height;
        self.block_time_secs = snap.block_time_secs;
        self.accounts = snap.accounts;
        self.deployed = snap.deployed;
        self.next_deploy_nonce = snap.next_deploy_nonce;
        Ok(self.network_info())
    }

    /// Register a compiled `contract.mpir` contract + optional `.zkir`/`.bzkir` files.
    pub fn register_cbor(
        &mut self,
        name: &str,
        cbor: Vec<u8>,
        zkir_files: BTreeMap<String, Vec<u8>>,
    ) -> Result<ContractSurface, String> {
        let ir = moonproof_ir::from_cbor_slice(&cbor)
            .map_err(|e| format!("decode contract.mpir for `{name}`: {e}"))?;
        let surface = introspect_ir(name, &ir);
        self.compiled.insert(
            name.to_owned(),
            CompiledContract {
                name: name.to_owned(),
                cbor,
                ir: Arc::new(ir),
                surface: surface.clone(),
                zkir_files,
            },
        );
        Ok(surface)
    }

    /// Lift compactc outputs (`contract/index.js`, `contract-info.json` and
    /// `typed-ir.sexp`, which `moonproof build` keeps) in browser WASM and
    /// register the contract.
    pub fn register_lifted(
        &mut self,
        name: &str,
        index_js: &str,
        contract_info_json: &str,
        typed_ir: &str,
        source_map: Option<&str>,
        zkir_files: BTreeMap<String, Vec<u8>>,
    ) -> Result<ContractSurface, String> {
        let ir = moonproof_compact_lift::lift_from_sources(
            index_js,
            contract_info_json,
            typed_ir,
            source_map,
        )
        .map_err(|e| format!("lift stock compactc artifact for `{name}`: {e}"))?;
        let cbor = moonproof_ir::to_cbor_vec(&ir);
        let surface = introspect_ir(name, &ir);
        self.compiled.insert(
            name.to_owned(),
            CompiledContract {
                name: name.to_owned(),
                cbor,
                ir: Arc::new(ir),
                surface: surface.clone(),
                zkir_files,
            },
        );
        Ok(surface)
    }

    #[must_use]
    pub fn list_compiled(&self) -> Vec<ContractSurface> {
        self.compiled.values().map(|c| c.surface.clone()).collect()
    }

    pub fn contract_surface(&self, name: &str) -> Result<ContractSurface, String> {
        self.compiled
            .get(name)
            .map(|c| c.surface.clone())
            .ok_or_else(|| format!("contract `{name}` is not registered"))
    }

    /// Run real inter-procedural `MP001`–`MP005` static privacy auditing on a
    /// registered contract's `MoonIr`, honouring the project's `[audit] allow`.
    pub fn audit_contract(
        &self,
        name: &str,
        allow: Vec<String>,
    ) -> Result<AuditResultBundle, String> {
        let c = self
            .compiled
            .get(name)
            .ok_or_else(|| format!("contract `{name}` is not registered"))?;
        let report = audit_ir(
            &c.name,
            &c.ir,
            &StaticAuditOptions {
                allow,
                ..StaticAuditOptions::default()
            },
        );
        // The audit drops what the allowlist matches; auditing again without
        // it names those findings by the audit's own matching.
        let allowed: Vec<StaticFinding> = audit_ir(&c.name, &c.ir, &StaticAuditOptions::default())
            .findings
            .into_iter()
            .filter(|finding| !report.findings.contains(finding))
            .collect();
        let reported = report.findings.len();
        let mut every = report;
        every.findings.extend(allowed);
        let mut sarif = format_sarif(std::slice::from_ref(&every));
        if let Some(results) = sarif
            .pointer_mut("/runs/0/results")
            .and_then(JsonValue::as_array_mut)
        {
            for result in results.iter_mut().skip(reported) {
                result["suppressions"] = json!([{ "kind": "external" }]);
            }
        }
        Ok(AuditResultBundle {
            contract: every.contract,
            circuits_analyzed: every.circuits_analyzed,
            witnesses_found: every.witnesses_found,
            findings: every
                .findings
                .into_iter()
                .enumerate()
                .map(|(at, finding)| AuditedFinding {
                    sink_text: finding.sink.describe(),
                    finding,
                    allowed: at >= reported,
                })
                .collect(),
            sarif,
        })
    }

    /// Run real Halo2 ZKIR circuit profiling (`k`, `rows`, 85% cliff, opcodes, 5D budget).
    pub fn profile_contract(&self, name: &str) -> Result<ContractProfileReport, String> {
        let c = self
            .compiled
            .get(name)
            .ok_or_else(|| format!("contract `{name}` is not registered"))?;
        profile_contract(&c.name, &c.zkir_files)
    }

    /// Generate typed SDK code for any of the 9 supported host languages.
    pub fn codegen_contract(&self, name: &str, lang: &str) -> Result<GeneratedBinding, String> {
        let c = self
            .compiled
            .get(name)
            .ok_or_else(|| format!("contract `{name}` is not registered"))?;
        emit_binding(&c.name, &c.cbor, lang)
    }

    /// Deploy a registered contract onto the in-browser simulator.
    pub fn deploy_contract(
        &mut self,
        contract_name: &str,
        sender_name: &str,
        constructor_args: &[JsonValue],
        initial_private_state: &JsonValue,
        witness_overrides: BTreeMap<String, JsonValue>,
    ) -> Result<DeployedSummary, String> {
        let compiled = self
            .compiled
            .get(contract_name)
            .ok_or_else(|| format!("contract `{contract_name}` is not registered"))?
            .clone();
        let sender = self
            .accounts
            .iter()
            .find(|a| a.name == sender_name)
            .ok_or_else(|| format!("unknown account `{sender_name}`"))?
            .clone();

        let witnesses = Arc::new(build_witness_map(&compiled.ir, &witness_overrides));
        let exec =
            MoonVm::new(compiled.ir.clone(), witnesses).with_contract_name(compiled.name.clone());

        let ctor_runtime_args = encode_constructor_args(&compiled.ir, constructor_args)?;
        let priv_state = json_to_runtime_value_untyped(initial_private_state)?;
        let coin_pk = CoinPublicKey(sender.coin_public_key_bytes());
        let mut rng = StdRng::seed_from_u64(0x4D4F_4F4E_0000_0001 ^ self.next_deploy_nonce);
        let signing_key = moonproof_ledger::signatures::sample_signing_key(&mut rng);

        let ctx = ConstructorContext {
            initial_private_state: priv_state,
            initial_zswap_local_state: CompactZswapLocalState::empty(coin_pk),
            coin_public_key: coin_pk,
            signing_key,
            time: Some(Timestamp::from_secs(self.block_time_secs)),
        };

        let init = poll_ready(exec.initialize(ctx, ctor_runtime_args))
            .map_err(|e| format!("deploy `{contract_name}` constructor failed: {e}"))?;

        let nonce = self.next_deploy_nonce;
        self.next_deploy_nonce += 1;
        let addr_bytes = derive_contract_address(contract_name, sender_name, nonce);
        let address = hex::encode(addr_bytes);
        self.block_height += 1;

        let mut private_states = BTreeMap::new();
        private_states.insert(sender.name.clone(), init.initial_private_state);

        let coverage_collector = IrCoverageCollector::new(exec.coverage_map());
        let ledger_json = read_all_ledger_fields(&init.initial_contract_state, &exec);

        let instance = DeployedContract {
            address: address.clone(),
            address_bytes: addr_bytes,
            contract_name: contract_name.to_owned(),
            deployer: sender.name.clone(),
            deployed_at_block: self.block_height,
            deployed_at_secs: self.block_time_secs,
            state: init.initial_contract_state,
            private_states,
            witness_overrides,
            coverage_collector,
            call_count: 0,
        };
        let summary = DeployedSummary {
            address: instance.address.clone(),
            contract_name: instance.contract_name.clone(),
            deployer: instance.deployer.clone(),
            deployed_at_block: instance.deployed_at_block,
            deployed_at_secs: instance.deployed_at_secs,
            call_count: 0,
            surface: compiled.surface,
            ledger: ledger_json,
        };
        self.deployed.insert(address, instance);
        Ok(summary)
    }

    #[must_use]
    pub fn list_deployed(&self) -> Vec<DeployedSummary> {
        self.deployed
            .values()
            .filter_map(|inst| {
                let compiled = self.compiled.get(&inst.contract_name)?;
                let exec = MoonVm::new(
                    compiled.ir.clone(),
                    Arc::new(build_witness_map(&compiled.ir, &inst.witness_overrides)),
                );
                let ledger = read_all_ledger_fields(&inst.state, &exec);
                Some(DeployedSummary {
                    address: inst.address.clone(),
                    contract_name: inst.contract_name.clone(),
                    deployer: inst.deployer.clone(),
                    deployed_at_block: inst.deployed_at_block,
                    deployed_at_secs: inst.deployed_at_secs,
                    call_count: inst.call_count,
                    surface: compiled.surface.clone(),
                    ledger,
                })
            })
            .collect()
    }

    pub fn read_ledger(&self, address: &str) -> Result<JsonValue, String> {
        let inst = self
            .deployed
            .get(address)
            .ok_or_else(|| format!("no deployed contract at `{address}`"))?;
        let compiled = self
            .compiled
            .get(&inst.contract_name)
            .ok_or_else(|| format!("missing compiled IR for `{}`", inst.contract_name))?;
        let exec = MoonVm::new(
            compiled.ir.clone(),
            Arc::new(build_witness_map(&compiled.ir, &inst.witness_overrides)),
        );
        Ok(read_all_ledger_fields(&inst.state, &exec))
    }

    pub fn read_private_state(&self, address: &str, account: &str) -> Result<JsonValue, String> {
        let inst = self
            .deployed
            .get(address)
            .ok_or_else(|| format!("no deployed contract at `{address}`"))?;
        Ok(inst
            .private_states
            .get(account)
            .map_or(JsonValue::Null, runtime_value_to_json))
    }

    pub fn set_private_state(
        &mut self,
        address: &str,
        account: &str,
        value: &JsonValue,
    ) -> Result<JsonValue, String> {
        let inst = self
            .deployed
            .get_mut(address)
            .ok_or_else(|| format!("no deployed contract at `{address}`"))?;
        let rv = json_to_runtime_value_untyped(value)?;
        inst.private_states.insert(account.to_owned(), rv.clone());
        Ok(runtime_value_to_json(&rv))
    }

    pub fn set_witness_overrides(
        &mut self,
        address: &str,
        overrides: BTreeMap<String, JsonValue>,
    ) -> Result<(), String> {
        let inst = self
            .deployed
            .get_mut(address)
            .ok_or_else(|| format!("no deployed contract at `{address}`"))?;
        inst.witness_overrides = overrides;
        Ok(())
    }

    pub fn coverage_report(&self, address: &str) -> Result<CoverageSummary, String> {
        let inst = self
            .deployed
            .get(address)
            .ok_or_else(|| format!("no deployed contract at `{address}`"))?;
        let compiled = self
            .compiled
            .get(&inst.contract_name)
            .ok_or_else(|| format!("contract `{}` is not registered", inst.contract_name))?;
        Ok(summarize_coverage(
            &compiled.name,
            &compiled.ir,
            &inst.coverage_collector.snapshot(),
        ))
    }

    /// Execute (or simulate without committing) a circuit on a deployed contract.
    #[expect(
        clippy::too_many_arguments,
        clippy::too_many_lines,
        reason = "single end-to-end circuit execution + trace + leak + coverage step"
    )]
    pub fn call_circuit(
        &mut self,
        address: &str,
        circuit_name: &str,
        sender_name: &str,
        args: &[JsonValue],
        witness_overrides: Option<BTreeMap<String, JsonValue>>,
        private_state_override: Option<&JsonValue>,
        simulate: bool,
    ) -> Result<CallOutcome, String> {
        let inst_snapshot = self
            .deployed
            .get(address)
            .ok_or_else(|| format!("no deployed contract at `{address}`"))?
            .clone();
        let compiled = self
            .compiled
            .get(&inst_snapshot.contract_name)
            .ok_or_else(|| format!("missing compiled IR for `{}`", inst_snapshot.contract_name))?
            .clone();
        let sender = self
            .accounts
            .iter()
            .find(|a| a.name == sender_name)
            .ok_or_else(|| format!("unknown account `{sender_name}`"))?
            .clone();

        let mut merged_witnesses = inst_snapshot.witness_overrides.clone();
        if let Some(ov) = witness_overrides {
            for (k, v) in ov {
                merged_witnesses.insert(k, v);
            }
        }

        let witnesses = Arc::new(build_witness_map(&compiled.ir, &merged_witnesses));
        let exec =
            MoonVm::new(compiled.ir.clone(), witnesses).with_contract_name(compiled.name.clone());

        let ledger_before = read_all_ledger_fields(&inst_snapshot.state, &exec);
        let encoded_args = encode_circuit_args(&compiled.ir, circuit_name, args)?;

        let current_priv = if let Some(ov) = private_state_override {
            json_to_runtime_value_untyped(ov)?
        } else {
            inst_snapshot
                .private_states
                .get(&sender.name)
                .cloned()
                .unwrap_or(RuntimeValue::Null)
        };

        let ctx = CircuitCallContext {
            contract_address: ContractAddress(HashOutput(inst_snapshot.address_bytes)),
            contract_state: inst_snapshot.state.clone(),
            private_state: current_priv.clone(),
            ledger_parameters: INITIAL_PARAMETERS.clone(),
            coin_public_key: CoinPublicKey(sender.coin_public_key_bytes()),
            tblock: Timestamp::from_secs(self.block_time_secs),
        };

        let mut trace = ExecutionTrace::new();
        let mut cov_collector = inst_snapshot.coverage_collector.clone();

        let call_res = poll_ready(exec.execute_circuit_instrumented(
            circuit_name,
            ctx,
            encoded_args,
            TraceLevel::Full,
            Some(&mut trace),
            Some(&mut cov_collector),
        ));

        let circuit_profile = compiled
            .zkir_files
            .get(circuit_name)
            .and_then(|bytes| crate::profiler::profile_circuit_bytes(circuit_name, bytes).ok());

        let trace_text = trace.render();
        let trace_steps = trace_steps(&trace);

        match call_res {
            Ok(outcome) => {
                let result_json = runtime_value_to_json(&outcome.result);
                let ledger_after = read_all_ledger_fields(&outcome.next_contract_state, &exec);
                let priv_after = runtime_value_to_json(&outcome.next_private_state);
                let dynamic_leaks =
                    detect_dynamic_leaks(&trace, &result_json, &ledger_before, &ledger_after);

                let block_height = if simulate {
                    self.block_height
                } else {
                    self.block_height += 1;
                    self.block_height
                };

                if !simulate && let Some(live) = self.deployed.get_mut(address) {
                    live.state = outcome.next_contract_state;
                    live.private_states
                        .insert(sender.name.clone(), outcome.next_private_state);
                    live.witness_overrides = merged_witnesses;
                    live.coverage_collector = cov_collector.clone();
                    live.call_count += 1;
                }

                let coverage =
                    summarize_coverage(&compiled.name, &compiled.ir, &cov_collector.snapshot());

                Ok(CallOutcome {
                    ok: true,
                    simulated: simulate,
                    address: address.to_owned(),
                    contract_name: compiled.name,
                    circuit: circuit_name.to_owned(),
                    sender: sender.name,
                    block_height,
                    block_time_secs: self.block_time_secs,
                    duration_ms: 1,
                    result: Some(result_json),
                    error: None,
                    ledger_before,
                    ledger_after,
                    private_state_after: priv_after,
                    trace_text,
                    trace: trace_steps,
                    dynamic_leaks,
                    coverage,
                    circuit_profile,
                })
            }
            Err(err) => {
                // Record revert coverage even when a circuit assertion fails.
                if !simulate && let Some(live) = self.deployed.get_mut(address) {
                    live.coverage_collector = cov_collector.clone();
                }
                let coverage =
                    summarize_coverage(&compiled.name, &compiled.ir, &cov_collector.snapshot());
                Ok(CallOutcome {
                    ok: false,
                    simulated: simulate,
                    address: address.to_owned(),
                    contract_name: compiled.name,
                    circuit: circuit_name.to_owned(),
                    sender: sender.name,
                    block_height: self.block_height,
                    block_time_secs: self.block_time_secs,
                    duration_ms: 1,
                    result: None,
                    error: Some(err.to_string()),
                    ledger_before: ledger_before.clone(),
                    ledger_after: ledger_before,
                    private_state_after: runtime_value_to_json(&current_priv),
                    trace_text,
                    trace: trace_steps,
                    dynamic_leaks: Vec::new(),
                    coverage,
                    circuit_profile,
                })
            }
        }
    }
}

fn build_witness_map(ir: &MoonIr, overrides: &BTreeMap<String, JsonValue>) -> ScriptedWitnesses {
    let mut witness_types: HashMap<String, moonproof_ir::ir::TypeDescriptor> = HashMap::new();
    for w in &ir.witnesses {
        witness_types.insert(w.name.clone(), w.result_type.clone());
    }
    let mut map = ScriptedWitnesses::new();
    for w in &ir.witnesses {
        let val_json = overrides
            .get(&w.name)
            .cloned()
            .unwrap_or_else(|| default_json_for_type(&w.result_type));
        let rv =
            json_to_runtime_value(&val_json, Some(&w.result_type)).unwrap_or(RuntimeValue::Null);
        let name = w.name.clone();
        map = map.with(name, move |_args, priv_state| {
            Ok(WitnessResult {
                next_private_state: priv_state.clone(),
                observed: rv.clone(),
            })
        });
    }
    map = map.with_fallback(move |wname, _args, priv_state| {
        let ty = witness_types.get(wname);
        let fallback = ty.map_or(JsonValue::Null, default_json_for_type);
        let rv = json_to_runtime_value(&fallback, ty).unwrap_or(RuntimeValue::Null);
        Ok(WitnessResult {
            next_private_state: priv_state.clone(),
            observed: rv,
        })
    });
    map
}

fn encode_constructor_args(ir: &MoonIr, args: &[JsonValue]) -> Result<RuntimeValue, String> {
    let ctor = &ir.constructor;
    let mut out = Vec::with_capacity(ctor.arguments.len());
    for (idx, param) in ctor.arguments.iter().enumerate() {
        let v = args
            .get(idx)
            .cloned()
            .unwrap_or_else(|| default_json_for_type(&param.arg_type));
        out.push(json_to_runtime_value(&v, Some(&param.arg_type))?);
    }
    if out.len() == 1 {
        Ok(out.remove(0))
    } else {
        Ok(RuntimeValue::Array(out))
    }
}

fn encode_circuit_args(
    ir: &MoonIr,
    circuit_name: &str,
    args: &[JsonValue],
) -> Result<RuntimeValue, String> {
    let circuit = ir
        .circuits
        .iter()
        .find(|c| c.name == circuit_name)
        .ok_or_else(|| format!("circuit `{circuit_name}` not found"))?;
    let mut out = Vec::with_capacity(circuit.arguments.len());
    for (idx, param) in circuit.arguments.iter().enumerate() {
        let v = args
            .get(idx)
            .cloned()
            .unwrap_or_else(|| default_json_for_type(&param.arg_type));
        out.push(json_to_runtime_value(&v, Some(&param.arg_type))?);
    }
    if out.len() == 1 {
        Ok(out.remove(0))
    } else {
        Ok(RuntimeValue::Array(out))
    }
}

fn derive_contract_address(contract_name: &str, sender: &str, nonce: u64) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(b"moonproof:playground:deploy:v1:");
    hasher.update(contract_name.as_bytes());
    hasher.update(b":");
    hasher.update(sender.as_bytes());
    hasher.update(b":");
    hasher.update(nonce.to_le_bytes());
    let digest = hasher.finalize();
    let mut out = [0u8; 32];
    out.copy_from_slice(&digest);
    out
}

/// Read every ledger field in `state` using the executable's parsed schemas.
fn read_all_ledger_fields<W: moonproof_vm::ir::witnesses::Witnesses>(
    state: &ContractState<InMemoryDB>,
    exec: &MoonVm<W>,
) -> JsonValue {
    let mut map = serde_json::Map::new();
    for (idx, field) in exec.ir().ledger.iter().enumerate() {
        let decoded = read_single_ledger_field(state, exec, idx);
        map.insert(field.name.clone(), decoded);
    }
    JsonValue::Object(map)
}

fn read_single_ledger_field<W: moonproof_vm::ir::witnesses::Witnesses>(
    state: &ContractState<InMemoryDB>,
    exec: &MoonVm<W>,
    idx: usize,
) -> JsonValue {
    let Some(schema) = exec.ledger_schema(idx) else {
        return JsonValue::Null;
    };
    let Ok(slot) = rt_ledger::field_at(state, idx) else {
        return JsonValue::Null;
    };
    match schema {
        LedgerFieldSchema::Counter => rt_ledger::counter_atoms(&slot)
            .ok()
            .and_then(|buf| rt_walker::walk_counter(&buf).ok())
            .map_or(json!(0), |v| runtime_value_to_json(&v)),
        LedgerFieldSchema::Cell { of: ty } => rt_ledger::cell_atoms(&slot)
            .ok()
            .and_then(|buf| rt_walker::walk_cell(ty, &buf).ok())
            .map_or(JsonValue::Null, |v| runtime_value_to_json(&v)),
        LedgerFieldSchema::Map { key, value } => rt_ledger::map_entries(&slot)
            .ok()
            .and_then(|entries| rt_walker::walk_map(key, value, &entries).ok())
            .map_or_else(|| json!({}), |v| runtime_value_to_json(&v)),
        LedgerFieldSchema::Set { of: ty } => rt_ledger::set_entries(&slot)
            .ok()
            .and_then(|entries| rt_walker::walk_set(ty, &entries).ok())
            .map_or_else(|| json!([]), |v| runtime_value_to_json(&v)),
        LedgerFieldSchema::List { of: ty } => rt_ledger::list_entries(&slot)
            .ok()
            .and_then(|entries| rt_walker::walk_list(ty, &entries).ok())
            .map_or_else(|| json!([]), |v| runtime_value_to_json(&v)),
        LedgerFieldSchema::MerkleTree { .. } => rt_ledger::merkle_tree_snapshot(&slot)
            .ok()
            .map(|snap| rt_walker::walk_merkle_tree(&snap))
            .map_or_else(|| json!({}), |v| runtime_value_to_json(&v)),
        LedgerFieldSchema::HistoricMerkleTree { .. } => {
            rt_ledger::historic_merkle_tree_snapshot(&slot)
                .ok()
                .map(|snap| rt_walker::walk_historic_merkle_tree(&snap))
                .map_or_else(|| json!({}), |v| runtime_value_to_json(&v))
        }
    }
}

/// Detect dynamic runtime witness leaks where a non-trivial observed witness
/// value appears verbatim in the circuit return value or mutated ledger state.
fn detect_dynamic_leaks(
    trace: &ExecutionTrace,
    result_json: &JsonValue,
    ledger_before: &JsonValue,
    ledger_after: &JsonValue,
) -> Vec<DynamicLeakFinding> {
    let mut findings = Vec::new();
    let result_str = result_json.to_string();
    let before_str = ledger_before.to_string();
    let after_str = ledger_after.to_string();

    for (_contract, _circuit, witness_name, val) in trace.witness_observations() {
        let Some(needle) = nontrivial_secret_token(val) else {
            continue;
        };
        if result_str.contains(&needle) {
            findings.push(DynamicLeakFinding {
                rule: "MP001-DYNAMIC".to_owned(),
                severity: "high".to_owned(),
                witness: witness_name.to_owned(),
                sink: "circuit return".to_owned(),
                message: format!(
                    "Observed witness `{witness_name}` value ({needle}) appeared verbatim in the public circuit return value."
                ),
            });
        }
        if after_str.contains(&needle) && !before_str.contains(&needle) {
            findings.push(DynamicLeakFinding {
                rule: "MP001-DYNAMIC".to_owned(),
                severity: "high".to_owned(),
                witness: witness_name.to_owned(),
                sink: "ledger state".to_owned(),
                message: format!(
                    "Observed witness `{witness_name}` value ({needle}) was written verbatim into public ledger state."
                ),
            });
        }
    }
    findings
}

fn nontrivial_secret_token(val: &RuntimeValue) -> Option<String> {
    match val {
        RuntimeValue::Bytes(b) if b.len() >= 8 && b.iter().any(|&x| x != 0) => {
            Some(format!("0x{}", hex::encode(b)))
        }
        RuntimeValue::String(s) if s.len() >= 6 => Some(s.clone()),
        RuntimeValue::Int(i) if i.unsigned_abs() >= 10_000 => Some(i.to_string()),
        _ => None,
    }
}

/// One step of a call's trace: a circuit entered with what it did inside,
/// a witness answered, a ledger operation, an event, a return or a revert.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TraceStep {
    pub kind: TraceStepKind,
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<JsonValue>,
    #[serde(skip_serializing_if = "std::ops::Not::not", default)]
    pub failed: bool,
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub children: Vec<TraceStep>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TraceStepKind {
    Call,
    Return,
    Witness,
    Ledger,
    Emit,
    Revert,
}

impl TraceStep {
    fn new(kind: TraceStepKind, text: String) -> Self {
        Self {
            kind,
            text,
            detail: None,
            value: None,
            failed: false,
            children: Vec::new(),
        }
    }

    fn with_value(mut self, value: &RuntimeValue) -> Self {
        self.value = Some(runtime_value_to_json(value));
        self
    }
}

/// A circuit being run: its step, and whether the callee's own enter event
/// has been folded into the cross-contract call that opened it.
struct Frame {
    step: TraceStep,
    entered: bool,
}

fn close(frames: &mut Vec<Frame>, roots: &mut Vec<TraceStep>) {
    if let Some(frame) = frames.pop() {
        match frames.last_mut() {
            Some(parent) => parent.step.children.push(frame.step),
            None => roots.push(frame.step),
        }
    }
}

/// The trace as nested steps. A circuit's events follow its enter event at
/// its depth until its exit; a cross-contract call is the callee's frame, so
/// the callee's enter event that follows it opens nothing more.
fn trace_steps(trace: &ExecutionTrace) -> Vec<TraceStep> {
    let mut roots = Vec::new();
    let mut frames: Vec<Frame> = Vec::new();
    for event in &trace.events {
        let step = match event {
            TraceEvent::CircuitEnter {
                contract,
                circuit,
                args,
                ..
            } => {
                match frames.last_mut() {
                    Some(frame) if !frame.entered => frame.entered = true,
                    _ => frames.push(Frame {
                        step: TraceStep::new(TraceStepKind::Call, format!("{contract}.{circuit}"))
                            .with_value(args),
                        entered: true,
                    }),
                }
                continue;
            }
            TraceEvent::CrossContractCall {
                callee,
                circuit,
                args,
                ..
            } => {
                frames.push(Frame {
                    step: TraceStep::new(TraceStepKind::Call, format!("{callee}.{circuit}"))
                        .with_value(args),
                    entered: false,
                });
                continue;
            }
            TraceEvent::CircuitExit { result, .. } => {
                if let Some(frame) = frames.last_mut() {
                    frame.step.children.push(
                        TraceStep::new(TraceStepKind::Return, "return".to_owned())
                            .with_value(result),
                    );
                }
                close(&mut frames, &mut roots);
                continue;
            }
            TraceEvent::WitnessCall {
                witness, observed, ..
            } => TraceStep::new(TraceStepKind::Witness, witness.clone()).with_value(observed),
            TraceEvent::LedgerOp {
                adt,
                operation,
                vm_op_count,
                result,
                ..
            } => {
                let mut step = TraceStep::new(TraceStepKind::Ledger, format!("{adt}.{operation}"));
                step.detail = Some(format!("{vm_op_count} vm ops"));
                match result {
                    Some(value) => step.with_value(value),
                    None => step,
                }
            }
            TraceEvent::EmitEvent { version, tag, .. } => {
                TraceStep::new(TraceStepKind::Emit, format!("event v{version}, tag {tag}"))
            }
            TraceEvent::AssertFailed { message, .. } => {
                for frame in &mut frames {
                    frame.step.failed = true;
                }
                let mut step =
                    TraceStep::new(TraceStepKind::Revert, format!("assert failed: {message}"));
                step.failed = true;
                step
            }
        };
        match frames.last_mut() {
            Some(frame) => frame.step.children.push(step),
            None => roots.push(step),
        }
    }
    while !frames.is_empty() {
        close(&mut frames, &mut roots);
    }
    roots
}

fn summarize_coverage(
    contract_name: &str,
    ir: &MoonIr,
    snap: &IrCoverageSnapshot,
) -> CoverageSummary {
    let t = snap.totals();
    let circuits: Vec<CircuitCoverage> = snap
        .circuits
        .iter()
        .map(|c| circuit_coverage(ir, c))
        .collect();
    let lcov = render_lcov(contract_name, ir, &circuits);
    CoverageSummary {
        circuits_hit: t.exported_circuits_hit + t.internal_circuits_hit,
        circuits_total: t.exported_circuits_total + t.internal_circuits_total,
        branches_hit: t.branch_arms_hit,
        branches_total: t.branch_arms_total,
        asserts_passed: t.asserts_passed,
        asserts_reverted: t.asserts_reverted,
        asserts_total: t.asserts_total,
        ledger_ops_hit: t.ledger_ops_hit,
        ledger_ops_total: t.ledger_ops_total,
        emits_hit: t.emits_hit,
        emits_total: t.emits_total,
        circuits,
        lcov,
    }
}

fn circuit_coverage(ir: &MoonIr, c: &CircuitIrCoverage) -> CircuitCoverage {
    let t = IrCoverageSnapshot {
        circuits: vec![c.clone()],
    }
    .totals();
    let debug = ir.debug_info.as_ref();
    CircuitCoverage {
        circuit: c.name.clone(),
        exported: c.exported,
        calls: c.calls,
        branches_hit: t.branch_arms_hit,
        branches_total: t.branch_arms_total,
        asserts_hit: c
            .asserts
            .iter()
            .filter(|a| a.pass_hits + a.fail_hits > 0)
            .count(),
        asserts_total: t.asserts_total,
        ledger_ops_hit: t.ledger_ops_hit,
        ledger_ops_total: t.ledger_ops_total,
        emits_hit: t.emits_hit,
        emits_total: t.emits_total,
        span: debug.and_then(|d| d.circuit_spans.get(&c.name)).cloned(),
        return_span: debug.and_then(|d| d.return_spans.get(&c.name)).cloned(),
    }
}

/// LCOV of the circuits the lift placed: a function per circuit at its
/// declaration, and its declaration and `return` lines hit as often as it ran.
fn render_lcov(contract_name: &str, ir: &MoonIr, circuits: &[CircuitCoverage]) -> String {
    use std::fmt::Write as _;
    let source = ir
        .debug_info
        .as_ref()
        .and_then(|d| d.sources.first().cloned())
        .unwrap_or_else(|| format!("{contract_name}.compact"));
    let placed: Vec<(&CircuitCoverage, &SourceSpan)> = circuits
        .iter()
        .filter_map(|c| c.span.as_ref().map(|span| (c, span)))
        .collect();
    let mut out = String::new();
    let _ = writeln!(out, "TN:{contract_name}");
    let _ = writeln!(out, "SF:{source}");
    for (c, span) in &placed {
        let _ = writeln!(out, "FN:{},{}", span.start_line, c.circuit);
    }
    for (c, _) in &placed {
        let _ = writeln!(out, "FNDA:{},{}", c.calls, c.circuit);
    }
    let _ = writeln!(out, "FNF:{}", placed.len());
    let _ = writeln!(
        out,
        "FNH:{}",
        placed.iter().filter(|(c, _)| c.calls > 0).count()
    );
    let mut lines: BTreeMap<u32, u64> = BTreeMap::new();
    for (c, span) in &placed {
        for line in
            std::iter::once(span.start_line).chain(c.return_span.as_ref().map(|r| r.start_line))
        {
            *lines.entry(line).or_default() += c.calls;
        }
    }
    for (line, hits) in &lines {
        let _ = writeln!(out, "DA:{line},{hits}");
    }
    let _ = writeln!(out, "LF:{}", lines.len());
    let _ = writeln!(out, "LH:{}", lines.values().filter(|h| **h > 0).count());
    let _ = writeln!(out, "end_of_record");
    out
}

/// Poll an already-ready future (`MoonVm::initialize` and
/// `execute_circuit_instrumented` complete synchronously without yielding).
fn poll_ready<F: std::future::Future>(fut: F) -> F::Output {
    use std::task::{Context, Poll, Waker};
    let waker = Waker::noop();
    let mut cx = Context::from_waker(waker);
    let mut fut = std::pin::pin!(fut);
    match fut.as_mut().poll(&mut cx) {
        Poll::Ready(out) => out,
        Poll::Pending => panic!("moonproof MoonVm future yielded unexpectedly"),
    }
}
