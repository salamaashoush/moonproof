//! Pure sans-I/O multi-contract deployment planner and state machine.
//!
//! Owns all deterministic deployment orchestration over the single canonical
//! `.moonproof/deployments/<network>.toml` cache/journal format:
//! - Target selection, `depends_on` transitive closure, and topological ordering
//! - Content-addressed deploy plan construction (`runtime_ir_hash`,
//!   `manifest_hash`, `plan_hash`)
//! - Cache and journal reconciliation (`--force`, `--resume`, divergence gating)
//! - Transitive dependency-failure gating (if `A` fails, dependents `B` and `C`
//!   are cleanly skipped instead of submitting doomed transactions)
//! - Dust-accrual retry budgeting and wallet re-sync scheduling
//!
//! Zero network, wallet, or terminal I/O lives here so every state transition
//! is unit-testable in isolation and reusable from CLI commands and scripts.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use anyhow::{anyhow, bail, Context, Result};
use moonproof_config::paths::{contract_output_dir, locate_runtime_ir};
use moonproof_config::schema::ContractSection;
use moonproof_runtime_ir::RuntimeValue;
use serde::Serialize;

use crate::deployments::{
    compute_plan_hash, DeploymentCache, DeploymentEntry, JournalEntry, JournalState,
};

/// Default maximum retry attempts for transient dust-accrual races.
pub const DEFAULT_MAX_DUST_RETRIES: u32 = 5;

/// Snapshot of a single contract's deploy plan. Emitted as JSON by
/// `moonproof deploy --plan` for CI gating and consumed by [`DeployMachine`].
#[derive(Debug, Clone, Serialize)]
pub struct DeployPlan {
    pub name: String,
    pub network: String,
    pub contract_dir: PathBuf,
    pub runtime_ir_path: PathBuf,
    pub runtime_ir_hash: String,
    pub manifest_hash: String,
    pub constructor_args: serde_json::Value,
    pub plan_hash: String,
    pub cached_address: Option<String>,
    pub cache_state: PlanCacheState,
}

/// How a contract's local build inputs compare to `.moonproof/deployments/<network>.toml`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum PlanCacheState {
    /// No prior deployment recorded.
    Fresh,
    /// Cache hit; `runtime_ir` and verifier key hashes match.
    UpToDate,
    /// Cache hit, but local artifacts diverged (`--force` required to redeploy).
    Diverged,
}

/// Outcome of reconciling a contract's current build hashes against the
/// deployment cache and journal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReconcileDecision {
    /// Cached deployment hashes match the current build; skip submission.
    AlreadyDeployed { address: String },
    /// Safe to submit a fresh deployment.
    Proceed,
    /// Cached deployment exists, but local build artifacts changed.
    DivergedCache { address: String },
    /// No cached deployment, but a prior failed journal entry used a
    /// different `plan_hash`.
    DivergedFailedJournal { prior_plan_hash: String },
}

/// Input target for [`DeployMachine`]: a planned contract paired with its
/// declared `depends_on` siblings.
#[derive(Debug, Clone)]
pub struct DeployTargetPlan {
    pub plan: DeployPlan,
    pub depends_on: Vec<String>,
}

/// Behavioural flags governing a [`DeployMachine`] run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeployMachineConfig {
    pub force: bool,
    pub resume: bool,
    pub max_dust_retries: u32,
}

impl Default for DeployMachineConfig {
    fn default() -> Self {
        Self {
            force: false,
            resume: false,
            max_dust_retries: DEFAULT_MAX_DUST_RETRIES,
        }
    }
}

/// Why a contract was skipped without submission.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SkipReason {
    /// Cached deployment hashes match the current build.
    CacheHit,
    /// `--resume` was requested and the journal already marks this contract `completed`.
    ResumeAlreadyCompleted,
}

/// Next step the I/O driver should execute.
#[derive(Debug, Clone)]
pub enum DeployAction {
    /// Skip this contract (already deployed or completed under `--resume`).
    Skip {
        name: String,
        address: Option<String>,
        reason: SkipReason,
    },
    /// Skip this contract because a dependency failed or was itself blocked.
    SkipBlockedByDependency {
        name: String,
        failed_dependency: String,
    },
    /// Submit (or incrementally deploy) this contract.
    Deploy {
        name: String,
        plan: DeployPlan,
        attempt: u32,
        needs_wallet_resync: bool,
    },
    /// Wait for dust accrual backoff before retrying `name`.
    RetryAfterDustBackoff {
        name: String,
        attempt: u32,
        max_retries: u32,
    },
    /// All targets have reached a terminal state.
    Done(DeploySummary),
}

/// Final summary across all contracts in a [`DeployMachine`] run.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DeploySummary {
    pub deployed: Vec<String>,
    pub skipped: Vec<String>,
    /// `(contract_name, failed_dependency_name)`
    pub blocked: Vec<(String, String)>,
    /// `(contract_name, error_message)`
    pub failed: Vec<(String, String)>,
}

impl DeploySummary {
    /// Returns `true` when no contract failed or was blocked by a failed dependency.
    #[must_use]
    pub fn is_ok(&self) -> bool {
        self.failed.is_empty() && self.blocked.is_empty()
    }

    /// Convert the summary into `Ok(())` when every target succeeded or was
    /// skipped cleanly, or a descriptive error listing failed/blocked contracts.
    ///
    /// # Errors
    ///
    /// Returns an error if any contract failed or was blocked by a failed dependency.
    pub fn into_result(self) -> Result<()> {
        if self.is_ok() {
            return Ok(());
        }
        let mut parts = Vec::new();
        if !self.failed.is_empty() {
            let names: Vec<&str> = self.failed.iter().map(|(n, _)| n.as_str()).collect();
            parts.push(format!(
                "{} contract(s) failed: {}",
                self.failed.len(),
                names.join(", ")
            ));
        }
        if !self.blocked.is_empty() {
            let names: Vec<String> = self
                .blocked
                .iter()
                .map(|(n, dep)| format!("{n} (blocked by `{dep}`)"))
                .collect();
            parts.push(format!(
                "{} contract(s) skipped due to failed dependencies: {}",
                self.blocked.len(),
                names.join(", ")
            ));
        }
        bail!("{}", parts.join("; "))
    }
}

#[derive(Debug, Clone)]
struct PendingRetry {
    index: usize,
    attempt: u32,
    backoff_emitted: bool,
}

/// Pure sans-I/O deployment orchestrator.
#[derive(Debug, Clone)]
pub struct DeployMachine {
    targets: Vec<DeployTargetPlan>,
    cache: DeploymentCache,
    config: DeployMachineConfig,
    cursor: usize,
    pending_retry: Option<PendingRetry>,
    needs_wallet_resync: bool,
    failed_or_blocked: BTreeSet<String>,
    summary: DeploySummary,
}

impl DeployMachine {
    /// Construct a new deploy machine over topologically ordered `targets`.
    #[must_use]
    pub fn new(
        targets: Vec<DeployTargetPlan>,
        cache: DeploymentCache,
        config: DeployMachineConfig,
    ) -> Self {
        Self {
            targets,
            cache,
            config,
            cursor: 0,
            pending_retry: None,
            needs_wallet_resync: false,
            failed_or_blocked: BTreeSet::new(),
            summary: DeploySummary::default(),
        }
    }

    /// Borrow the current in-memory deployment cache/journal view.
    #[must_use]
    pub const fn cache(&self) -> &DeploymentCache {
        &self.cache
    }

    /// Returns `true` when every target is already `completed` in the journal
    /// (useful for short-circuiting `--resume` before unlocking a wallet).
    #[must_use]
    pub fn all_completed_for_resume(&self) -> bool {
        self.config.resume
            && self.targets.iter().all(|t| {
                self.cache
                    .journal
                    .get(&t.plan.name)
                    .is_some_and(|j| j.state == JournalState::Completed)
            })
    }

    /// Validate all targets against the cache and journal before touching the
    /// keystore or network.
    ///
    /// # Errors
    ///
    /// Returns an error if `!force` and any non-resumed contract has a
    /// diverged cached artifact hash or a diverged failed journal `plan_hash`.
    pub fn preflight(&self) -> Result<()> {
        if self.config.force {
            return Ok(());
        }
        for target in &self.targets {
            if self.config.resume
                && self
                    .cache
                    .journal
                    .get(&target.plan.name)
                    .is_some_and(|j| j.state == JournalState::Completed)
            {
                continue;
            }
            match reconcile_contract(
                &self.cache,
                &target.plan.name,
                &target.plan.runtime_ir_hash,
                &target.plan.manifest_hash,
                &target.plan.plan_hash,
            ) {
                ReconcileDecision::AlreadyDeployed { .. } | ReconcileDecision::Proceed => {}
                ReconcileDecision::DivergedCache { address } => {
                    bail!(
                        "{}: deployed at {address} but local inputs diverged \
                         (runtime_ir or keys hash changed); \
                         re-run with `--force` to redeploy under the new hashes",
                        target.plan.name
                    );
                }
                ReconcileDecision::DivergedFailedJournal { prior_plan_hash } => {
                    let short = &prior_plan_hash[..8.min(prior_plan_hash.len())];
                    bail!(
                        "{}: prior attempt failed under a different plan_hash ({short}); \
                         re-run with `--force` to discard the old journal entry and submit fresh",
                        target.plan.name
                    );
                }
            }
        }
        Ok(())
    }

    /// Advance the state machine and return the next action for the I/O driver.
    pub fn next_action(&mut self) -> DeployAction {
        if let Some(retry) = &mut self.pending_retry {
            let target = &self.targets[retry.index];
            if !retry.backoff_emitted {
                retry.backoff_emitted = true;
                return DeployAction::RetryAfterDustBackoff {
                    name: target.plan.name.clone(),
                    attempt: retry.attempt,
                    max_retries: self.config.max_dust_retries,
                };
            }
            let attempt = retry.attempt;
            let plan = target.plan.clone();
            return DeployAction::Deploy {
                name: plan.name.clone(),
                plan,
                attempt,
                needs_wallet_resync: false,
            };
        }

        if self.cursor >= self.targets.len() {
            return DeployAction::Done(self.summary.clone());
        }

        let idx = self.cursor;
        let target = &self.targets[idx];
        let name = target.plan.name.clone();

        if self.config.resume
            && self
                .cache
                .journal
                .get(&name)
                .is_some_and(|j| j.state == JournalState::Completed)
        {
            self.cursor += 1;
            self.summary.skipped.push(name.clone());
            let address = self.cache.contracts.get(&name).map(|e| e.address.clone());
            return DeployAction::Skip {
                name,
                address,
                reason: SkipReason::ResumeAlreadyCompleted,
            };
        }

        if let Some(failed_dep) = target
            .depends_on
            .iter()
            .find(|dep| self.failed_or_blocked.contains(dep.as_str()))
            .cloned()
        {
            self.cursor += 1;
            self.failed_or_blocked.insert(name.clone());
            self.summary
                .blocked
                .push((name.clone(), failed_dep.clone()));
            return DeployAction::SkipBlockedByDependency {
                name,
                failed_dependency: failed_dep,
            };
        }

        if !self.config.force {
            if let ReconcileDecision::AlreadyDeployed { address } = reconcile_contract(
                &self.cache,
                &name,
                &target.plan.runtime_ir_hash,
                &target.plan.manifest_hash,
                &target.plan.plan_hash,
            ) {
                self.cursor += 1;
                self.summary.skipped.push(name.clone());
                return DeployAction::Skip {
                    name,
                    address: Some(address),
                    reason: SkipReason::CacheHit,
                };
            }
        }

        let needs_wallet_resync = self.needs_wallet_resync;
        self.needs_wallet_resync = false;
        let plan = target.plan.clone();
        DeployAction::Deploy {
            name,
            plan,
            attempt: 0,
            needs_wallet_resync,
        }
    }

    /// Build an `in-flight` journal entry for an intermediate deploy step.
    #[must_use]
    pub fn make_step_journal(
        &self,
        name: &str,
        step: &str,
        started_at: &str,
        retry_count: u32,
        last_error: Option<String>,
    ) -> JournalEntry {
        let plan_hash = self
            .targets
            .iter()
            .find(|t| t.plan.name == name)
            .map_or_else(String::new, |t| t.plan.plan_hash.clone());
        JournalEntry {
            state: JournalState::InFlight,
            plan_hash,
            started_at: started_at.to_owned(),
            finished_at: None,
            retry_count,
            last_step: Some(step.to_owned()),
            last_error,
        }
    }

    /// Record a successful contract deployment, updating the in-memory cache
    /// and advancing to the next contract. Returns `(DeploymentEntry, JournalEntry)`
    /// for atomic persistence.
    #[allow(clippy::too_many_arguments)]
    pub fn record_deployed(
        &mut self,
        name: &str,
        address: &str,
        tx_hash: &str,
        step: &str,
        started_at: &str,
        finished_at: &str,
        retry_count: u32,
    ) -> (DeploymentEntry, JournalEntry) {
        let target = self
            .targets
            .iter()
            .find(|t| t.plan.name == name)
            .expect("record_deployed called for known target");
        let deployment = DeploymentEntry {
            address: address.to_owned(),
            tx_hash: tx_hash.to_owned(),
            runtime_ir_hash: target.plan.runtime_ir_hash.clone(),
            manifest_hash: target.plan.manifest_hash.clone(),
        };
        let journal = JournalEntry {
            state: JournalState::Completed,
            plan_hash: target.plan.plan_hash.clone(),
            started_at: started_at.to_owned(),
            finished_at: Some(finished_at.to_owned()),
            retry_count,
            last_step: Some(step.to_owned()),
            last_error: None,
        };
        self.cache
            .contracts
            .insert(name.to_owned(), deployment.clone());
        self.cache.journal.insert(name.to_owned(), journal.clone());
        self.pending_retry = None;
        self.cursor += 1;
        self.needs_wallet_resync = true;
        self.summary.deployed.push(name.to_owned());
        (deployment, journal)
    }

    /// Record a deployment failure. When `is_dust_race` is `true` and retry
    /// budget remains, queues a dust-backoff retry and returns `(true, InFlight)`
    /// so the next [`Self::next_action`] emits [`DeployAction::RetryAfterDustBackoff`].
    /// Otherwise marks the contract failed (blocking any downstream dependents)
    /// and returns `(false, Failed)`.
    #[allow(clippy::too_many_arguments)]
    pub fn record_failed(
        &mut self,
        name: &str,
        step: &str,
        error: &str,
        started_at: &str,
        finished_at: &str,
        is_dust_race: bool,
    ) -> (bool, JournalEntry) {
        let current_attempt = self.pending_retry.as_ref().map_or(0, |r| r.attempt);
        let plan_hash = self
            .targets
            .iter()
            .find(|t| t.plan.name == name)
            .map_or_else(String::new, |t| t.plan.plan_hash.clone());

        if is_dust_race && current_attempt < self.config.max_dust_retries {
            let next_attempt = current_attempt + 1;
            self.pending_retry = Some(PendingRetry {
                index: self.cursor,
                attempt: next_attempt,
                backoff_emitted: false,
            });
            let journal = JournalEntry {
                state: JournalState::InFlight,
                plan_hash,
                started_at: started_at.to_owned(),
                finished_at: None,
                retry_count: next_attempt,
                last_step: Some("dust-accrual-retry".to_owned()),
                last_error: Some(error.to_owned()),
            };
            self.cache.journal.insert(name.to_owned(), journal.clone());
            return (true, journal);
        }

        let terminal_step = if is_dust_race && current_attempt >= self.config.max_dust_retries {
            "dust-accrual-retry-exhausted"
        } else {
            step
        };
        let journal = JournalEntry {
            state: JournalState::Failed,
            plan_hash,
            started_at: started_at.to_owned(),
            finished_at: Some(finished_at.to_owned()),
            retry_count: current_attempt,
            last_step: Some(terminal_step.to_owned()),
            last_error: Some(error.to_owned()),
        };
        self.cache.journal.insert(name.to_owned(), journal.clone());
        self.pending_retry = None;
        self.cursor += 1;
        self.failed_or_blocked.insert(name.to_owned());
        self.summary
            .failed
            .push((name.to_owned(), error.to_owned()));
        (false, journal)
    }
}

/// Reconcile a contract's current build hashes against the recorded cache and
/// journal entries.
#[must_use]
pub fn reconcile_contract(
    cache: &DeploymentCache,
    name: &str,
    runtime_ir_hash: &str,
    manifest_hash: &str,
    plan_hash: &str,
) -> ReconcileDecision {
    if let Some(existing) = cache.contracts.get(name) {
        if existing.runtime_ir_hash == runtime_ir_hash && existing.manifest_hash == manifest_hash {
            return ReconcileDecision::AlreadyDeployed {
                address: existing.address.clone(),
            };
        }
        return ReconcileDecision::DivergedCache {
            address: existing.address.clone(),
        };
    }
    if let Some(j) = cache.journal.get(name) {
        if j.state == JournalState::Failed && j.plan_hash != plan_hash {
            return ReconcileDecision::DivergedFailedJournal {
                prior_plan_hash: j.plan_hash.clone(),
            };
        }
    }
    ReconcileDecision::Proceed
}

/// Resolve which contracts to deploy and order them so dependencies land
/// before their dependents. When `requested` is empty, deploys every declared
/// contract; otherwise expands `requested` with the transitive closure of
/// `depends_on`.
///
/// # Errors
///
/// Returns an error on unknown contract names, unknown `depends_on` references,
/// or dependency cycles.
pub fn resolve_targets(
    all: &BTreeMap<String, ContractSection>,
    requested: &[String],
) -> Result<Vec<(String, ContractSection)>> {
    for n in requested {
        if !all.contains_key(n) {
            bail!("contract `{n}` is not declared in [contracts.*] of moonproof.toml");
        }
    }

    for (name, s) in all {
        for dep in &s.depends_on {
            if !all.contains_key(dep) {
                bail!(
                    "contract `{name}` depends_on unknown contract `{dep}` (no \
                     [contracts.{dep}] section in moonproof.toml)",
                );
            }
        }
    }

    let wanted: BTreeSet<String> = if requested.is_empty() {
        all.keys().cloned().collect()
    } else {
        let mut out = BTreeSet::new();
        let mut stack: Vec<String> = requested.to_vec();
        while let Some(n) = stack.pop() {
            if !out.insert(n.clone()) {
                continue;
            }
            if let Some(s) = all.get(&n) {
                for dep in &s.depends_on {
                    stack.push(dep.clone());
                }
            }
        }
        out
    };

    let mut sub = moonproof_config::schema::Config::default();
    for name in &wanted {
        sub.contracts.insert(name.clone(), all[name].clone());
    }
    let order = moonproof_config::contracts_graph::topological_order(&sub)
        .map_err(|e| anyhow!("contract dependency graph error: {e}"))?;

    Ok(order
        .into_iter()
        .map(|n| (n.clone(), all[&n].clone()))
        .collect())
}

/// Build a single contract's [`DeployPlan`] by hashing its local compiled
/// `runtime-ir.cbor`, `keys/` directory, and raw symbolic constructor args.
///
/// # Errors
///
/// Returns an error if the contract output dir, `runtime-ir.cbor`, or `keys/`
/// cannot be read or hashed.
pub fn build_deploy_plan(
    project_root: &Path,
    network: &str,
    name: &str,
    section: &ContractSection,
    cache: &DeploymentCache,
) -> Result<DeployPlan> {
    let contract_dir = contract_output_dir(project_root, name, section);
    if !contract_dir.exists() {
        bail!(
            "contract output dir not found at {} — run `moonproof build` first",
            contract_dir.display()
        );
    }
    let ir_path = locate_runtime_ir(&contract_dir);
    let runtime_ir_hash = moonproof_utils::sha256_file_hex(&ir_path)
        .with_context(|| format!("reading {}", ir_path.display()))?;
    let manifest_hash = moonproof_utils::sha256_dir(&contract_dir.join("keys"))
        .with_context(|| format!("hashing {}", contract_dir.join("keys").display()))?;
    let constructor_args = raw_constructor_args_json(section)?;
    let plan_hash = compute_plan_hash(network, &runtime_ir_hash, &manifest_hash, &constructor_args);
    let (cached_address, cache_state) = match cache.contracts.get(name) {
        Some(e) if e.runtime_ir_hash == runtime_ir_hash && e.manifest_hash == manifest_hash => {
            (Some(e.address.clone()), PlanCacheState::UpToDate)
        }
        Some(e) => (Some(e.address.clone()), PlanCacheState::Diverged),
        None => (None, PlanCacheState::Fresh),
    };
    Ok(DeployPlan {
        name: name.to_owned(),
        network: network.to_owned(),
        contract_dir,
        runtime_ir_path: ir_path,
        runtime_ir_hash,
        manifest_hash,
        constructor_args,
        plan_hash,
        cached_address,
        cache_state,
    })
}

/// Raw, un-resolved constructor args as JSON for deterministic `plan_hash`
/// computation (keeps `@wallet` and similar sentinels symbolic).
///
/// # Errors
///
/// Returns an error if any TOML constructor arg fails conversion.
pub fn raw_constructor_args_json(section: &ContractSection) -> Result<serde_json::Value> {
    if section.constructor_args.is_empty() {
        return Ok(serde_json::Value::Null);
    }
    let mut map = serde_json::Map::new();
    for (k, v) in &section.constructor_args {
        map.insert(k.clone(), toml_to_json(v)?);
    }
    Ok(serde_json::Value::Object(map))
}

/// Convert a `toml::Value` into a `serde_json::Value`.
///
/// # Errors
///
/// Currently infallible; returns `Result` for symmetry with conversion pipelines.
pub fn toml_to_json(v: &toml::Value) -> Result<serde_json::Value> {
    use serde_json::Value as J;
    Ok(match v {
        toml::Value::String(s) => J::String(s.clone()),
        toml::Value::Integer(i) => J::Number((*i).into()),
        toml::Value::Float(f) => serde_json::Number::from_f64(*f).map_or(J::Null, J::Number),
        toml::Value::Boolean(b) => J::Bool(*b),
        toml::Value::Datetime(d) => J::String(d.to_string()),
        toml::Value::Array(arr) => J::Array(arr.iter().map(toml_to_json).collect::<Result<_>>()?),
        toml::Value::Table(t) => {
            let mut m = serde_json::Map::with_capacity(t.len());
            for (k, v) in t {
                m.insert(k.clone(), toml_to_json(v)?);
            }
            J::Object(m)
        }
    })
}

/// Direct `toml::Value` → [`RuntimeValue`] conversion for typed constructor
/// argument encoding.
///
/// # Errors
///
/// Currently infallible; returns `Result` for symmetry with encoding pipelines.
pub fn toml_to_runtime(v: &toml::Value) -> Result<RuntimeValue> {
    Ok(match v {
        toml::Value::String(s) => RuntimeValue::String(s.clone()),
        toml::Value::Integer(i) => RuntimeValue::Int(i128::from(*i)),
        toml::Value::Float(f) => RuntimeValue::String(format!("{f}")),
        toml::Value::Boolean(b) => RuntimeValue::Bool(*b),
        toml::Value::Datetime(d) => RuntimeValue::String(d.to_string()),
        toml::Value::Array(arr) => {
            RuntimeValue::Array(arr.iter().map(toml_to_runtime).collect::<Result<_>>()?)
        }
        toml::Value::Table(t) => {
            let mut m = BTreeMap::new();
            for (k, v) in t {
                m.insert(k.clone(), toml_to_runtime(v)?);
            }
            RuntimeValue::Object(m)
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fake_plan(name: &str, ir_hash: &str, mf_hash: &str) -> DeployPlan {
        let plan_hash = compute_plan_hash("localdev", ir_hash, mf_hash, &serde_json::Value::Null);
        DeployPlan {
            name: name.to_owned(),
            network: "localdev".to_owned(),
            contract_dir: PathBuf::from(format!("managed/{name}")),
            runtime_ir_path: PathBuf::from(format!("managed/{name}/compiler/runtime-ir.cbor")),
            runtime_ir_hash: ir_hash.to_owned(),
            manifest_hash: mf_hash.to_owned(),
            constructor_args: serde_json::Value::Null,
            plan_hash,
            cached_address: None,
            cache_state: PlanCacheState::Fresh,
        }
    }

    fn target(name: &str, deps: &[&str]) -> DeployTargetPlan {
        DeployTargetPlan {
            plan: fake_plan(name, &format!("{name}-ir"), &format!("{name}-mf")),
            depends_on: deps.iter().map(|s| (*s).to_owned()).collect(),
        }
    }

    #[test]
    fn failed_dependency_blocks_transitive_dependents() {
        let targets = vec![
            target("token", &[]),
            target("market", &["token"]),
            target("router", &["market"]),
            target("standalone", &[]),
        ];
        let mut machine = DeployMachine::new(
            targets,
            DeploymentCache::default(),
            DeployMachineConfig::default(),
        );
        machine.preflight().unwrap();

        match machine.next_action() {
            DeployAction::Deploy {
                name,
                needs_wallet_resync,
                ..
            } => {
                assert_eq!(name, "token");
                assert!(!needs_wallet_resync);
            }
            other => panic!("expected Deploy token, got {other:?}"),
        }
        let (retry, j) = machine.record_failed(
            "token",
            "submit-deploy",
            "node rejected tx",
            "t0",
            "t1",
            false,
        );
        assert!(!retry);
        assert_eq!(j.state, JournalState::Failed);

        match machine.next_action() {
            DeployAction::SkipBlockedByDependency {
                name,
                failed_dependency,
            } => {
                assert_eq!(name, "market");
                assert_eq!(failed_dependency, "token");
            }
            other => panic!("expected market blocked by token, got {other:?}"),
        }

        match machine.next_action() {
            DeployAction::SkipBlockedByDependency {
                name,
                failed_dependency,
            } => {
                assert_eq!(name, "router");
                assert_eq!(failed_dependency, "market");
            }
            other => panic!("expected router blocked by market, got {other:?}"),
        }

        // Unrelated contract still proceeds normally.
        match machine.next_action() {
            DeployAction::Deploy { name, .. } => assert_eq!(name, "standalone"),
            other => panic!("expected Deploy standalone, got {other:?}"),
        }
        machine.record_deployed("standalone", "0x1", "0x2", "submit-deploy", "t2", "t3", 0);

        match machine.next_action() {
            DeployAction::Done(summary) => {
                assert_eq!(summary.deployed, vec!["standalone"]);
                assert_eq!(summary.failed.len(), 1);
                assert_eq!(summary.blocked.len(), 2);
                assert!(!summary.is_ok());
                let err = summary.into_result().unwrap_err().to_string();
                assert!(err.contains("token"));
                assert!(err.contains("market"));
                assert!(err.contains("router"));
            }
            other => panic!("expected Done, got {other:?}"),
        }
    }

    #[test]
    fn dust_retry_backoff_and_exhaustion() {
        let mut machine = DeployMachine::new(
            vec![target("vault", &[])],
            DeploymentCache::default(),
            DeployMachineConfig {
                max_dust_retries: 2,
                ..Default::default()
            },
        );

        assert!(matches!(
            machine.next_action(),
            DeployAction::Deploy { attempt: 0, .. }
        ));
        let (retry, j1) = machine.record_failed(
            "vault",
            "submit-deploy",
            "insufficient dust",
            "t0",
            "t1",
            true,
        );
        assert!(retry);
        assert_eq!(j1.state, JournalState::InFlight);
        assert_eq!(j1.retry_count, 1);

        assert!(matches!(
            machine.next_action(),
            DeployAction::RetryAfterDustBackoff {
                attempt: 1,
                max_retries: 2,
                ..
            }
        ));
        assert!(matches!(
            machine.next_action(),
            DeployAction::Deploy { attempt: 1, .. }
        ));

        let (retry2, _) =
            machine.record_failed("vault", "submit-deploy", "dust race", "t0", "t2", true);
        assert!(retry2);
        assert!(matches!(
            machine.next_action(),
            DeployAction::RetryAfterDustBackoff { attempt: 2, .. }
        ));
        assert!(matches!(
            machine.next_action(),
            DeployAction::Deploy { attempt: 2, .. }
        ));

        let (retry3, j3) =
            machine.record_failed("vault", "submit-deploy", "dust race", "t0", "t3", true);
        assert!(!retry3);
        assert_eq!(j3.state, JournalState::Failed);
        assert_eq!(
            j3.last_step.as_deref(),
            Some("dust-accrual-retry-exhausted")
        );
        assert!(matches!(machine.next_action(), DeployAction::Done(_)));
    }

    #[test]
    fn wallet_resync_requested_only_after_submission() {
        let t_a = target("a", &[]);
        let t_b = target("b", &[]);
        let t_c = target("c", &[]);
        let mut cache = DeploymentCache::default();
        cache.contracts.insert(
            "a".into(),
            DeploymentEntry {
                address: "0xaaa".into(),
                tx_hash: "0xtxa".into(),
                runtime_ir_hash: t_a.plan.runtime_ir_hash.clone(),
                manifest_hash: t_a.plan.manifest_hash.clone(),
            },
        );

        let mut machine =
            DeployMachine::new(vec![t_a, t_b, t_c], cache, DeployMachineConfig::default());
        // `a` is a cache hit -> no submission -> `b` needs no resync.
        assert!(matches!(
            machine.next_action(),
            DeployAction::Skip {
                reason: SkipReason::CacheHit,
                ..
            }
        ));
        assert!(matches!(
            machine.next_action(),
            DeployAction::Deploy {
                ref name,
                needs_wallet_resync: false,
                ..
            } if name == "b"
        ));
        machine.record_deployed("b", "0xbbb", "0xtxb", "submit-deploy", "t0", "t1", 0);
        // `b` submitted -> `c` MUST request a wallet resync.
        assert!(matches!(
            machine.next_action(),
            DeployAction::Deploy {
                ref name,
                needs_wallet_resync: true,
                ..
            } if name == "c"
        ));
    }

    #[test]
    fn resume_skips_completed_and_preflight_blocks_diverged_without_force() {
        let t_done = target("done", &[]);
        let t_drift = target("drift", &[]);
        let mut cache = DeploymentCache::default();
        cache.journal.insert(
            "done".into(),
            JournalEntry {
                state: JournalState::Completed,
                plan_hash: t_done.plan.plan_hash.clone(),
                started_at: "t0".into(),
                finished_at: Some("t1".into()),
                retry_count: 0,
                last_step: Some("submit-deploy".into()),
                last_error: None,
            },
        );
        cache.contracts.insert(
            "drift".into(),
            DeploymentEntry {
                address: "0xold".into(),
                tx_hash: "0xoldtx".into(),
                runtime_ir_hash: "stale-ir".into(),
                manifest_hash: "stale-mf".into(),
            },
        );

        let strict = DeployMachine::new(
            vec![t_done.clone(), t_drift.clone()],
            cache.clone(),
            DeployMachineConfig {
                resume: true,
                force: false,
                ..Default::default()
            },
        );
        let err = strict.preflight().unwrap_err().to_string();
        assert!(err.contains("drift") && err.contains("--force"));

        let forced = DeployMachine::new(
            vec![t_done, t_drift],
            cache,
            DeployMachineConfig {
                resume: true,
                force: true,
                ..Default::default()
            },
        );
        forced.preflight().unwrap();
    }

    #[test]
    fn resolve_targets_orders_and_expands_dependencies() {
        let mut all = BTreeMap::new();
        all.insert(
            "router".into(),
            ContractSection {
                depends_on: vec!["market".into()],
                ..Default::default()
            },
        );
        all.insert(
            "market".into(),
            ContractSection {
                depends_on: vec!["token".into()],
                ..Default::default()
            },
        );
        all.insert("token".into(), ContractSection::default());

        let order = resolve_targets(&all, &["router".into()]).unwrap();
        let names: Vec<&str> = order.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(names, vec!["token", "market", "router"]);
    }
}
