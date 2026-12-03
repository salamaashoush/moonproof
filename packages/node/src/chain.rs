//! The contract chain as Node and Bun see it, over `moonproof-testkit`'s
//! [`ContractChain`]: the same `Chain`, `Contract` and `Artifact` the
//! console has, values shown as every binding shows them.
//!
//! - `simulator()` answers a chain running contracts in process;
//!   `connect(network?, wallet?)` one on a configured network, the same
//!   one each time for the same network and wallet.
//! - A `Contract` has a method per circuit answering its value, each
//!   circuit's receipt under `tx`, and a reader per ledger field under
//!   `ledger`.
//!
//! Witnesses are JS functions `(privateState, ...args) => ({ observed,
//! next })`, called synchronously from the call executing on the tokio
//! runtime through a threadsafe function.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use moonproof_runtime::ir::witnesses::{WitnessResult, Witnesses as RtWitnesses};
use moonproof_runtime::{IrDriverError, IrResult};
use moonproof_runtime_ir::RuntimeValue as IrValue;
use moonproof_runtime_ir::ir::{Storage, TypeDescriptor};
use moonproof_runtime_ir::present::{self, Presented};
use moonproof_testkit::{
    Account, Artifact, Batch, CallOutcome, ChainInvariantSession, ContractChain, ContractId,
    Holder, Project, Snapshot, Token, WitnessSnapshot,
};
use napi::bindgen_prelude::*;
use napi::sys;
use napi::threadsafe_function::{ThreadsafeCallContext, ThreadsafeFunction};
use napi_derive::napi;

use crate::foundry::{
    CircuitProfile, ContractStateDiff, InspectedContractLedger, InvariantActionSpec,
    InvariantConfig, InvariantSession, StaticAuditReport, WitnessCallRecord, ZkirCheckReport,
};
use crate::presented::{Shown, presented_to_napi};
use crate::runtime_value::RuntimeValue;

/// The project the process runs in, found from the working directory once.
/// A test run (`MOONPROOF_TEST`) leaves the deployment cache alone and,
/// with `MOONPROOF_COVERAGE_DIR`, counts circuit calls; anything else
/// records its network deploys.
pub(crate) fn project() -> Result<Arc<Project>> {
    static PROJECT: OnceLock<std::result::Result<Arc<Project>, String>> = OnceLock::new();
    PROJECT
        .get_or_init(|| {
            let mut project = Project::from_working_directory().map_err(|e| e.to_string())?;
            if std::env::var_os("MOONPROOF_TEST").is_none() {
                project = project.recording_deployments();
            }
            if let Some(coverage) = coverage() {
                project = project.with_coverage(coverage);
            }
            Ok(Arc::new(project))
        })
        .clone()
        .map_err(Error::from_reason)
}

/// The process's circuit coverage, when a run asks for it.
fn coverage() -> Option<Arc<moonproof_testkit::Coverage>> {
    static COVERAGE: OnceLock<Option<Arc<moonproof_testkit::Coverage>>> = OnceLock::new();
    COVERAGE
        .get_or_init(|| std::env::var_os("MOONPROOF_COVERAGE_DIR").map(|_| Arc::default()))
        .clone()
}

/// Write the process's circuit coverage into `MOONPROOF_COVERAGE_DIR`, for
/// the run to merge; nothing when the run does not count coverage.
#[napi]
pub fn write_coverage() -> Result<()> {
    let (Some(coverage), Some(dir)) = (coverage(), std::env::var_os("MOONPROOF_COVERAGE_DIR"))
    else {
        return Ok(());
    };
    coverage
        .write_to(std::path::Path::new(&dir))
        .map_err(reason)
}

fn reason(error: impl std::fmt::Display) -> Error {
    Error::from_reason(error.to_string())
}

/// A JS value handed back as is.
#[derive(Clone, Copy)]
pub struct RawValue(sys::napi_value);

impl TypeName for RawValue {
    fn type_name() -> &'static str {
        "unknown"
    }

    fn value_type() -> ValueType {
        ValueType::Unknown
    }
}

impl ToNapiValue for RawValue {
    unsafe fn to_napi_value(_env: sys::napi_env, val: Self) -> Result<sys::napi_value> {
        Ok(val.0)
    }
}

impl FromNapiValue for RawValue {
    unsafe fn from_napi_value(_env: sys::napi_env, napi_val: sys::napi_value) -> Result<Self> {
        Ok(Self(napi_val))
    }
}

/// `simulator()`: a new in-process chain for the working directory's
/// project.
#[napi]
pub fn simulator() -> Result<Chain> {
    let project = project()?;
    Ok(Chain::over(Arc::new(project.simulator()), project))
}

/// `connect(network?, wallet?)`: the configured network, signing with the
/// wallet; each resolved from the argument, then `MOONPROOF_NETWORK` /
/// `MOONPROOF_WALLET`, then the configuration.
#[napi]
pub async fn connect(network: Option<String>, wallet: Option<String>) -> Result<Chain> {
    let project = project()?;
    // The session's seed, when a script sets one, makes the chain's
    // transactions reproducible.
    let session = crate::session::session();
    let rng: moonproof_testkit::RngSource = Arc::new(move || session.next_rng());
    let chain = project
        .connect(network.as_deref(), wallet.as_deref(), Some(rng))
        .await
        .map_err(reason)?;
    Ok(Chain::over(chain, project))
}

/// `load(path)`: the compiled contract at `path`: a `.compact` source
/// (compiled on demand), its output directory, or its `runtime-ir.cbor`.
#[napi]
pub fn load(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "napi passes exported arguments by value"
    )]
    path: String,
) -> Result<ContractArtifact> {
    let artifact = Artifact::load(std::path::Path::new(&path)).map_err(reason)?;
    Ok(ContractArtifact { artifact })
}

/// A compiled contract: deploy or join it on any chain.
#[napi(js_name = "Artifact")]
pub struct ContractArtifact {
    artifact: Artifact,
}

#[napi]
impl ContractArtifact {
    #[napi(getter)]
    pub fn name(&self) -> String {
        self.artifact.name().to_owned()
    }

    #[napi(getter)]
    pub fn circuits(&self) -> Vec<String> {
        self.artifact
            .circuits()
            .iter()
            .filter(|c| c.exported)
            .map(|c| c.name.clone())
            .collect()
    }

    #[napi(getter)]
    pub fn ledger(&self) -> Vec<String> {
        self.artifact
            .ledger_fields()
            .iter()
            .map(|f| f.name.clone())
            .collect()
    }

    /// The witnesses its circuits call.
    #[napi(getter)]
    pub fn witnesses(&self) -> Vec<String> {
        self.artifact
            .witnesses()
            .iter()
            .map(|w| w.name.clone())
            .collect()
    }

    /// The directory its IR and keys were loaded from.
    #[napi(getter)]
    pub fn contract_dir(&self) -> String {
        self.artifact.dir().display().to_string()
    }

    /// Load a compiled contract directly from its `contract.mpir` CBOR bytes.
    #[napi(factory)]
    pub fn from_bytes(
        #[expect(
            clippy::needless_pass_by_value,
            reason = "napi passes exported arguments by value"
        )]
        name: String,
        #[expect(
            clippy::needless_pass_by_value,
            reason = "napi passes exported arguments by value"
        )]
        runtime_ir: Uint8Array,
    ) -> Result<Self> {
        let artifact =
            Artifact::from_bytes(&name, runtime_ir.as_ref(), HashMap::new()).map_err(reason)?;
        Ok(Self { artifact })
    }

    /// Run the static `MP001`–`MP005` privacy auditor over this artifact's
    /// runtime IR.
    #[napi]
    pub fn static_audit(&self) -> StaticAuditReport {
        StaticAuditReport::from(&self.artifact.static_audit())
    }

    /// Run the static `MP001`–`MP005` privacy auditor over this artifact and
    /// fail with formatted diagnostics if any warning (`Medium`) or error
    /// (`High`) finding is present.
    #[napi]
    pub fn assert_privacy_clean(&self) -> Result<StaticAuditReport> {
        let report = self.artifact.assert_privacy_clean().map_err(reason)?;
        Ok(StaticAuditReport::from(&report))
    }
}

#[derive(Default)]
struct WitnessSnapshotStore {
    next_id: u32,
    snapshots: HashMap<(ContractId, u32), WitnessSnapshot>,
}

/// A chain contracts deploy on: the simulator or a network.
#[napi]
pub struct Chain {
    inner: Arc<dyn ContractChain>,
    project: Arc<Project>,
    /// The batch `batch()` has open, which this chain's calls join.
    open: Arc<Mutex<Option<u64>>>,
    /// Opaque witness snapshots captured by `contract.snapshotWitnesses()`.
    witness_snapshots: Arc<Mutex<WitnessSnapshotStore>>,
}

impl Chain {
    fn over(chain: Arc<dyn ContractChain>, project: Arc<Project>) -> Self {
        Self {
            inner: chain,
            project,
            open: Arc::new(Mutex::new(None)),
            witness_snapshots: Arc::new(Mutex::new(WitnessSnapshotStore::default())),
        }
    }

    fn account_of(&self, account: &Object) -> Result<Account> {
        let name: String = account
            .get("name")?
            .ok_or_else(|| Error::from_reason("an account has a `name`"))?;
        self.project.account_on(&*self.inner, &name).map_err(reason)
    }

    fn artifact_of(&self, env: &Env, contract: RawValue) -> Result<Artifact> {
        let value = unsafe { Unknown::from_napi_value(env.raw(), contract.0)? };
        if ContractArtifact::instance_of(env, &value)? {
            let loaded = unsafe {
                ClassInstance::<ContractArtifact>::from_napi_value(env.raw(), contract.0)?
            };
            return Ok(loaded.artifact.clone());
        }
        let name = unsafe { String::from_napi_value(env.raw(), contract.0) }.map_err(|_| {
            Error::from_reason("a contract is a project contract's name or a loaded Artifact")
        })?;
        self.project.artifact(&name).map_err(reason)
    }
}

/// A deploy's or a join's options: `as`, `args`, `witnesses`,
/// `privateState`.
fn options(env: &Env, options: Option<Object>, artifact: &Artifact) -> Result<Options> {
    let Some(options) = options else {
        return Ok(Options::default());
    };
    let account: Option<Object> = options.get("as")?;
    let account = match account {
        Some(account) => Some(
            account
                .get::<String>("name")?
                .ok_or_else(|| Error::from_reason("an account has a `name`"))?,
        ),
        None => None,
    };
    let args = match options.get::<RawValue>("args")? {
        Some(raw) => Some(script_value(env, raw.0)?),
        None => None,
    };
    let private_state = options.get::<RuntimeValue>("privateState")?.map(|v| v.0);
    let witnesses = match options.get::<Object>("witnesses")? {
        Some(table) => Some(node_witnesses(&table, artifact)?),
        None => None,
    };
    Ok(Options {
        account,
        args,
        private_state,
        witnesses,
    })
}

#[derive(Default)]
struct Options {
    account: Option<String>,
    args: Option<IrValue>,
    private_state: Option<IrValue>,
    witnesses: Option<Arc<dyn RtWitnesses>>,
}

impl Options {
    fn witnesses(&self) -> Arc<dyn RtWitnesses> {
        self.witnesses
            .clone()
            .unwrap_or_else(|| Arc::new(moonproof_runtime::NoWitnesses))
    }
}

#[napi]
impl Chain {
    /// `"simulator"`, or the network's name.
    #[napi(getter)]
    pub fn kind(&self) -> String {
        self.inner.kind().to_owned()
    }

    /// An account by name; on a network, only the signing wallet or a
    /// name the project maps to it.
    #[napi(
        ts_return_type = "{ name: string; address: string; coinPublicKey: string; userAddress: string }"
    )]
    pub fn account(
        &self,
        #[expect(
            clippy::needless_pass_by_value,
            reason = "napi passes exported arguments by value"
        )]
        name: String,
    ) -> Result<Shown> {
        let account = self
            .project
            .account_on(&*self.inner, &name)
            .map_err(reason)?;
        Ok(Shown(crate::shared::account(&account, &name)))
    }

    /// Deploy `contract` (a project contract's name or a loaded
    /// `Artifact`).
    #[napi(
        ts_args_type = "contract: string | Artifact, options?: { as?: { name: string }; args?: unknown; witnesses?: Record<string, (privateState: any, ...args: any[]) => { observed: unknown; next: unknown }>; privateState?: unknown }",
        ts_return_type = "Promise<Contract>"
    )]
    pub fn deploy(
        &self,
        env: &Env,
        contract: RawValue,
        options: Option<Object>,
    ) -> Result<RawValue> {
        let artifact = self.artifact_of(env, contract)?;
        let options = self::options(env, options, &artifact)?;
        let account = match &options.account {
            Some(name) => self.project.account_on(&*self.inner, name),
            None => self.project.default_account(&*self.inner),
        }
        .map_err(reason)?;
        let (chain, work_artifact, deployer) =
            (Arc::clone(&self.inner), artifact.clone(), account.clone());
        let witnesses = options.witnesses();
        let (args, private_state) = (
            options.args.unwrap_or(IrValue::Null),
            options.private_state.unwrap_or(IrValue::Null),
        );
        let work = async move {
            let id = chain
                .deploy(&work_artifact, args, witnesses, private_state, &deployer)
                .await
                .map_err(reason)?;
            let address = address_of(&*chain, id).await?;
            Ok((id, address))
        };
        let handle_base = (
            Arc::clone(&self.inner),
            Arc::clone(&self.project),
            Arc::clone(&self.open),
            Arc::clone(&self.witness_snapshots),
        );
        let promise = env.spawn_future_with_callback(
            work,
            move |env, (id, address): (ContractId, [u8; 32])| {
                let (chain, project, open, witness_snapshots) = handle_base;
                contract_instance(
                    env,
                    Handle {
                        chain,
                        project,
                        open,
                        witness_snapshots,
                        id,
                        artifact,
                        account,
                        address,
                    },
                )
            },
        )?;
        Ok(RawValue(promise.raw()))
    }

    /// Join the contract deployed at `address` as `contract`.
    #[napi(
        ts_args_type = "contract: string | Artifact, address: string, options?: { witnesses?: Record<string, (privateState: any, ...args: any[]) => { observed: unknown; next: unknown }>; privateState?: unknown }",
        ts_return_type = "Promise<Contract>"
    )]
    pub fn join(
        &self,
        env: &Env,
        contract: RawValue,
        #[expect(
            clippy::needless_pass_by_value,
            reason = "napi passes exported arguments by value"
        )]
        address: String,
        options: Option<Object>,
    ) -> Result<RawValue> {
        let artifact = self.artifact_of(env, contract)?;
        let address = moonproof_testkit::bytes32(&address).map_err(Error::from_reason)?;
        let options = self::options(env, options, &artifact)?;
        let account = self.project.default_account(&*self.inner).map_err(reason)?;
        let (chain, work_artifact) = (Arc::clone(&self.inner), artifact.clone());
        let witnesses = options.witnesses();
        let private_state = options.private_state.unwrap_or(IrValue::Null);
        let work = async move {
            chain
                .join(&work_artifact, address, witnesses, private_state)
                .await
                .map_err(reason)
        };
        let handle_base = (
            Arc::clone(&self.inner),
            Arc::clone(&self.project),
            Arc::clone(&self.open),
            Arc::clone(&self.witness_snapshots),
        );
        let promise = env.spawn_future_with_callback(work, move |env, id: ContractId| {
            let (chain, project, open, witness_snapshots) = handle_base;
            contract_instance(
                env,
                Handle {
                    chain,
                    project,
                    open,
                    witness_snapshots,
                    id,
                    artifact,
                    account,
                    address,
                },
            )
        })?;
        Ok(RawValue(promise.raw()))
    }

    /// An account's or a contract's balance of `token` (NIGHT by default).
    #[napi(
        ts_args_type = "who: { userAddress: string } | Contract, token?: string | Uint8Array",
        ts_return_type = "Promise<bigint>"
    )]
    pub fn balance(
        &self,
        env: &Env,
        who: RawValue,
        token: Option<RuntimeValue>,
    ) -> Result<RawValue> {
        let holder = holder_of(env, who)?;
        let token = token_of(token)?;
        let chain = Arc::clone(&self.inner);
        let promise = env.spawn_future(async move {
            Ok(Shown(Presented::big(
                chain.balance(holder, token).await.map_err(reason)?,
            )))
        })?;
        Ok(RawValue(promise.raw()))
    }

    /// Add `amount` of `token` (NIGHT by default) to a balance. Simulator
    /// only.
    #[napi(
        ts_args_type = "who: { userAddress: string } | Contract, amount: bigint | number, token?: string | Uint8Array",
        ts_return_type = "Promise<void>"
    )]
    pub fn fund(
        &self,
        env: &Env,
        who: RawValue,
        #[expect(
            clippy::needless_pass_by_value,
            reason = "napi passes exported arguments by value"
        )]
        amount: RuntimeValue,
        token: Option<RuntimeValue>,
    ) -> Result<RawValue> {
        let holder = holder_of(env, who)?;
        let token = token_of(token)?;
        let IrValue::Int(amount) = amount.0 else {
            return Err(Error::from_reason("an amount is a number or a bigint"));
        };
        let amount =
            u128::try_from(amount).map_err(|_| Error::from_reason("an amount is not negative"))?;
        let chain = Arc::clone(&self.inner);
        let promise = env.spawn_future(async move {
            chain.fund(holder, token, amount).await.map_err(reason)?;
            Ok(Shown(Presented::Undefined))
        })?;
        Ok(RawValue(promise.raw()))
    }

    /// Block time, in seconds since the Unix epoch.
    #[napi(ts_return_type = "Promise<number>")]
    pub fn now(&self, env: &Env) -> Result<RawValue> {
        let chain = Arc::clone(&self.inner);
        let promise = env.spawn_future(async move {
            Ok(Shown(Presented::whole(u128::from(
                chain.now().await.map_err(reason)?,
            ))))
        })?;
        Ok(RawValue(promise.raw()))
    }

    /// Move the clock `seconds` forward. Simulator only.
    #[napi(ts_return_type = "Promise<void>")]
    pub fn advance(&self, env: &Env, seconds: u32) -> Result<RawValue> {
        let chain = Arc::clone(&self.inner);
        let promise = env.spawn_future(async move {
            chain.advance(u64::from(seconds)).await.map_err(reason)?;
            Ok(Shown(Presented::Undefined))
        })?;
        Ok(RawValue(promise.raw()))
    }

    /// Save the chain's state; `revert` returns to it. Simulator only.
    #[napi(ts_return_type = "Promise<number>")]
    pub fn snapshot(&self, env: &Env) -> Result<RawValue> {
        let chain = Arc::clone(&self.inner);
        let promise = env.spawn_future(async move {
            let snapshot = chain.snapshot().await.map_err(reason)?;
            Ok(Shown(Presented::whole(u128::from(snapshot.id()))))
        })?;
        Ok(RawValue(promise.raw()))
    }

    #[napi(ts_return_type = "Promise<void>")]
    pub fn revert(&self, env: &Env, snapshot: u32) -> Result<RawValue> {
        let chain = Arc::clone(&self.inner);
        let promise = env.spawn_future(async move {
            chain
                .revert(Snapshot::from_id(u64::from(snapshot)))
                .await
                .map_err(reason)?;
            Ok(Shown(Presented::Undefined))
        })?;
        Ok(RawValue(promise.raw()))
    }

    /// Run `body`: every circuit call it makes on this chain lands together
    /// when it finishes (on a network, as one transaction), or none does
    /// when it throws.
    #[napi(
        ts_args_type = "body: () => Promise<unknown>",
        ts_return_type = "Promise<{ txHash: string; blockHeight: number } | undefined>"
    )]
    pub fn batch(
        &self,
        env: &Env,
        #[expect(
            clippy::needless_pass_by_value,
            reason = "napi passes exported arguments by value"
        )]
        body: Function<(), Promise<Ignored>>,
    ) -> Result<RawValue> {
        let body: Arc<ThreadsafeFunction<(), Promise<Ignored>, (), Status, false, true>> = Arc::new(
            body.build_threadsafe_function()
                .callee_handled::<false>()
                .weak::<true>()
                .build_callback(|_ctx: ThreadsafeCallContext<()>| Ok(()))?,
        );
        let (chain, open) = (Arc::clone(&self.inner), Arc::clone(&self.open));
        let promise = env.spawn_future(async move {
            let batch = chain.begin_batch().await.map_err(reason)?;
            *open.lock().unwrap_or_else(PoisonError::into_inner) = Some(batch.id());
            let ran = match body.call_async(()).await {
                Ok(pending) => pending.await.map(drop),
                Err(e) => Err(e),
            };
            *open.lock().unwrap_or_else(PoisonError::into_inner) = None;
            match ran {
                Ok(()) => {
                    let landed = chain.commit_batch(batch).await.map_err(reason)?;
                    Ok(Shown(crate::shared::landed(landed.as_ref())))
                }
                Err(error) => {
                    chain.abort_batch(batch).await.map_err(reason)?;
                    Err(Error::from_reason(format!(
                        "the batch threw, so none of its calls landed: {}",
                        error.reason
                    )))
                }
            }
        })?;
        Ok(RawValue(promise.raw()))
    }

    /// Enable or disable live ZKIR v3.2 verification on subsequent calls.
    #[napi]
    pub fn set_zkir_check(&self, enabled: bool) -> Result<()> {
        self.inner.set_zkir_check(enabled).map_err(reason)
    }

    /// Whether live ZKIR v3.2 verification is currently enabled on this chain.
    #[napi]
    pub fn zkir_check_enabled(&self) -> bool {
        self.inner.zkir_check_enabled()
    }

    /// Set the chain's block timestamp to `timestampSecs` seconds since the
    /// Unix epoch. Simulator only.
    #[napi(
        ts_args_type = "timestampSecs: number | bigint",
        ts_return_type = "Promise<void>"
    )]
    pub fn warp(&self, env: &Env, timestamp_secs: RuntimeValue) -> Result<RawValue> {
        let ts = u64_of(timestamp_secs, "timestampSecs")?;
        let chain = Arc::clone(&self.inner);
        let promise = env.spawn_future(async move {
            chain.warp(ts).await.map_err(reason)?;
            Ok(Shown(Presented::Undefined))
        })?;
        Ok(RawValue(promise.raw()))
    }

    /// Set a holder's exact balance of `token` (NIGHT by default) to `amount`,
    /// replacing any previous balance. Simulator only.
    #[napi(
        ts_args_type = "who: { userAddress: string } | Contract | string, amount: bigint | number | string, token?: string | Uint8Array",
        ts_return_type = "Promise<void>"
    )]
    pub fn deal(
        &self,
        env: &Env,
        who: RawValue,
        amount: RuntimeValue,
        token: Option<RuntimeValue>,
    ) -> Result<RawValue> {
        let holder = holder_of(env, who)?;
        let amount = u128_of(amount, "amount")?;
        let token = token_of(token)?;
        let chain = Arc::clone(&self.inner);
        let promise = env.spawn_future(async move {
            chain.deal(holder, token, amount).await.map_err(reason)?;
            Ok(Shown(Presented::Undefined))
        })?;
        Ok(RawValue(promise.raw()))
    }

    /// Override the caller account for the next call only. Simulator only.
    #[napi(
        ts_args_type = "account: { name: string }",
        ts_return_type = "Promise<void>"
    )]
    pub fn prank(&self, env: &Env, account: Object) -> Result<RawValue> {
        let account = self.account_of(&account)?;
        let chain = Arc::clone(&self.inner);
        let promise = env.spawn_future(async move {
            chain.prank(account).await.map_err(reason)?;
            Ok(Shown(Presented::Undefined))
        })?;
        Ok(RawValue(promise.raw()))
    }

    /// Override the caller account persistently until `stopPrank()`. Simulator
    /// only.
    #[napi(
        ts_args_type = "account: { name: string }",
        ts_return_type = "Promise<void>"
    )]
    pub fn start_prank(&self, env: &Env, account: Object) -> Result<RawValue> {
        let account = self.account_of(&account)?;
        let chain = Arc::clone(&self.inner);
        let promise = env.spawn_future(async move {
            chain.start_prank(account).await.map_err(reason)?;
            Ok(Shown(Presented::Undefined))
        })?;
        Ok(RawValue(promise.raw()))
    }

    /// Clear any active one-shot or persistent caller prank. Simulator only.
    #[napi]
    pub async fn stop_prank(&self) -> Result<()> {
        self.inner.stop_prank().await.map_err(reason)
    }

    /// Compute structured per-contract ledger state diffs between `snapshot`
    /// and current chain state. Simulator only.
    #[napi]
    pub async fn diff_since(&self, snapshot: u32) -> Result<Vec<ContractStateDiff>> {
        let diffs = self
            .inner
            .diff_since(Snapshot::from_id(u64::from(snapshot)))
            .await
            .map_err(reason)?;
        Ok(diffs.iter().map(ContractStateDiff::from).collect())
    }

    /// Aggregated 5D circuit execution profile rows. Simulator only.
    #[napi]
    pub async fn profiler_summary(&self) -> Result<Vec<CircuitProfile>> {
        let rows = self.inner.profiler_summary().await.map_err(reason)?;
        Ok(rows.into_iter().map(CircuitProfile::from).collect())
    }

    /// Render the 5D circuit execution profile as a Markdown/ASCII table.
    #[napi]
    pub async fn profiler_table(&self) -> Result<String> {
        self.inner.profiler_table().await.map_err(reason)
    }

    /// Render the 5D circuit execution profile as JSON.
    #[napi]
    pub async fn profiler_json(&self) -> Result<String> {
        self.inner.profiler_json().await.map_err(reason)
    }

    /// Clear all recorded profiler samples.
    #[napi]
    pub async fn reset_profiler(&self) -> Result<()> {
        self.inner.reset_profiler().await.map_err(reason)
    }

    /// Inspect every declared ledger field across every deployed contract.
    #[napi]
    pub async fn inspect_all_ledgers(&self) -> Result<Vec<InspectedContractLedger>> {
        let all = self.inner.inspect_all_ledgers().await.map_err(reason)?;
        Ok(all
            .into_iter()
            .map(|(contract_name, contract_address, fields)| {
                let fields = fields
                    .into_iter()
                    .map(|(k, v)| (k, v.pretty()))
                    .collect::<HashMap<_, _>>();
                InspectedContractLedger {
                    contract_name,
                    contract_address,
                    fields,
                }
            })
            .collect())
    }

    /// Begin a stateful invariant fuzzing session over this chain.
    #[napi]
    pub fn begin_invariants(
        &self,
        actions: Vec<InvariantActionSpec>,
        invariant_names: Vec<String>,
        config: Option<InvariantConfig>,
    ) -> Result<InvariantSession> {
        let actions = actions.into_iter().map(|a| (a.name, a.weight)).collect();
        let config = match config {
            Some(cfg) => cfg.into_core()?,
            None => moonproof_testkit::InvariantConfig::default(),
        };
        let session =
            ChainInvariantSession::new(Arc::clone(&self.inner), actions, invariant_names, config);
        Ok(InvariantSession::new(session))
    }
}

/// Any value a JS function resolves to, unread.
pub struct Ignored;

impl TypeName for Ignored {
    fn type_name() -> &'static str {
        "unknown"
    }

    fn value_type() -> ValueType {
        ValueType::Unknown
    }
}

impl ValidateNapiValue for Ignored {}

impl FromNapiValue for Ignored {
    unsafe fn from_napi_value(_env: sys::napi_env, _napi_val: sys::napi_value) -> Result<Self> {
        Ok(Self)
    }
}

async fn address_of(chain: &dyn ContractChain, id: ContractId) -> Result<[u8; 32]> {
    match chain.holder(id).await.map_err(reason)? {
        Holder::Contract(address) => Ok(address),
        Holder::User(_) => Err(Error::from_reason(
            "a deployed contract holds as a contract",
        )),
    }
}

/// What a `Contract` holds: its chain, which contract, and the account its
/// circuits are called as.
#[derive(Clone)]
struct Handle {
    chain: Arc<dyn ContractChain>,
    project: Arc<Project>,
    open: Arc<Mutex<Option<u64>>>,
    witness_snapshots: Arc<Mutex<WitnessSnapshotStore>>,
    id: ContractId,
    artifact: Artifact,
    account: Account,
    address: [u8; 32],
}

/// A deployed contract, calling its circuits as one account.
#[napi]
pub struct Contract {
    handle: Handle,
}

#[napi]
impl Contract {
    /// The contract's name in the project.
    #[napi(getter)]
    pub fn name(&self) -> String {
        self.handle.artifact.name().to_owned()
    }

    /// The contract's address, hex-encoded.
    #[napi(getter)]
    pub fn address(&self) -> String {
        hex::encode(self.handle.address)
    }

    /// The account its circuits are called as.
    #[napi(
        getter,
        ts_return_type = "{ name: string; address: string; coinPublicKey: string; userAddress: string }"
    )]
    pub fn account(&self) -> Shown {
        Shown(crate::shared::account(
            &self.handle.account,
            self.handle.account.name(),
        ))
    }

    /// The same contract, called as `account`.
    #[napi(
        js_name = "as",
        ts_args_type = "account: { name: string }",
        ts_return_type = "Contract"
    )]
    pub fn as_account(&self, env: &Env, account: Object) -> Result<RawValue> {
        let name: String = account
            .get("name")?
            .ok_or_else(|| Error::from_reason("an account has a `name`"))?;
        let account = self
            .handle
            .project
            .account_on(&*self.handle.chain, &name)
            .map_err(reason)?;
        contract_instance(
            env,
            Handle {
                account,
                ..self.handle.clone()
            },
        )
    }

    /// Every ledger field, keyed by name.
    #[napi(ts_return_type = "Promise<Record<string, unknown>>")]
    pub fn state(&self, env: &Env) -> Result<RawValue> {
        let handle = self.handle.clone();
        let promise = env.spawn_future(async move {
            let value = handle.chain.ledger(handle.id).await.map_err(reason)?;
            crate::shared::ledger(&handle.artifact, &value)
                .map(Shown)
                .map_err(Error::from_reason)
        })?;
        Ok(RawValue(promise.raw()))
    }

    /// The path to `leaf` in Merkle-tree ledger field `field`, as Compact's
    /// `MerkleTreePath`, found by value or at `index`; `undefined` when the
    /// tree holds no such leaf.
    #[napi(
        ts_args_type = "field: string, leaf: unknown, index?: number | bigint",
        ts_return_type = "Promise<unknown>"
    )]
    pub fn merkle_path(
        &self,
        env: &Env,
        field: String,
        leaf: RawValue,
        index: Option<RuntimeValue>,
    ) -> Result<RawValue> {
        let leaf = script_value(env, leaf.0)?;
        let index = crate::shared::leaf_index(index.map(|i| i.0)).map_err(Error::from_reason)?;
        let handle = self.handle.clone();
        let promise = env.spawn_future(async move {
            let path = handle
                .chain
                .merkle_path(handle.id, &field, &leaf, index)
                .await
                .map_err(reason)?;
            Ok(Shown(
                path.as_ref().map_or(Presented::Undefined, present::plain),
            ))
        })?;
        Ok(RawValue(promise.raw()))
    }

    /// The contract's public state as the ledger holds it, serialized.
    #[napi(ts_return_type = "Promise<Uint8Array>")]
    pub fn public_state(&self, env: &Env) -> Result<RawValue> {
        let handle = self.handle.clone();
        let promise = env.spawn_future(async move {
            Ok(Shown(Presented::Bytes(
                handle.chain.public_state(handle.id).await.map_err(reason)?,
            )))
        })?;
        Ok(RawValue(promise.raw()))
    }

    /// The unshielded token this contract mints under `domainSep`.
    #[napi(ts_return_type = "Promise<string>")]
    pub fn minted_token(
        &self,
        env: &Env,
        #[expect(
            clippy::needless_pass_by_value,
            reason = "napi passes exported arguments by value"
        )]
        domain_sep: Uint8Array,
    ) -> Result<RawValue> {
        let domain_sep = <[u8; 32]>::try_from(domain_sep.as_ref()).map_err(|_| {
            reason(format!(
                "a domain separator is 32 bytes, not {}",
                domain_sep.len()
            ))
        })?;
        let handle = self.handle.clone();
        let promise = env.spawn_future(async move {
            let token = handle
                .chain
                .minted_token(handle.id, domain_sep)
                .await
                .map_err(reason)?;
            Ok(Shown(moonproof_testkit::present::token(token)))
        })?;
        Ok(RawValue(promise.raw()))
    }

    /// Whether `secret` (bytes, UTF-8 text or an integer) shows in the
    /// contract's public state.
    #[napi(
        ts_args_type = "secret: Uint8Array | string | bigint | number",
        ts_return_type = "Promise<boolean>"
    )]
    pub fn exposes(&self, env: &Env, secret: RuntimeValue) -> Result<RawValue> {
        let secret = secret_of(secret)?;
        let handle = self.handle.clone();
        let promise = env.spawn_future(async move {
            let state = handle.chain.public_state(handle.id).await.map_err(reason)?;
            moonproof_testkit::expect::exposes(&state, &secret).map_err(Error::from_reason)
        })?;
        Ok(RawValue(promise.raw()))
    }

    /// The private state its witnesses last left.
    #[napi(ts_return_type = "Promise<unknown>")]
    pub fn private_state(&self, env: &Env) -> Result<RawValue> {
        let handle = self.handle.clone();
        let promise = env.spawn_future(async move {
            Ok(Shown(present::plain(
                &handle
                    .chain
                    .private_state(handle.id)
                    .await
                    .map_err(reason)?,
            )))
        })?;
        Ok(RawValue(promise.raw()))
    }

    /// Configure a dynamic constant witness override on this contract.
    #[napi(
        ts_args_type = "name: string, value: unknown",
        ts_return_type = "Promise<void>"
    )]
    pub fn set_witness(&self, env: &Env, name: String, value: RawValue) -> Result<RawValue> {
        let value = script_value(env, value.0)?;
        let handle = self.handle.clone();
        let promise = env.spawn_future(async move {
            handle
                .chain
                .set_witness(handle.id, &name, value)
                .await
                .map_err(reason)?;
            Ok(Shown(Presented::Undefined))
        })?;
        Ok(RawValue(promise.raw()))
    }

    /// Configure a dynamic constant witness override with private state
    /// rotation on this contract.
    #[napi(
        ts_args_type = "name: string, value: unknown, nextPrivateState: unknown",
        ts_return_type = "Promise<void>"
    )]
    pub fn set_witness_with_state(
        &self,
        env: &Env,
        name: String,
        value: RawValue,
        next_private_state: RawValue,
    ) -> Result<RawValue> {
        let value = script_value(env, value.0)?;
        let next_private_state = script_value(env, next_private_state.0)?;
        let handle = self.handle.clone();
        let promise = env.spawn_future(async move {
            handle
                .chain
                .set_witness_with_state(handle.id, &name, value, next_private_state)
                .await
                .map_err(reason)?;
            Ok(Shown(Presented::Undefined))
        })?;
        Ok(RawValue(promise.raw()))
    }

    /// Configure a scripted witness sequence on this contract.
    #[napi(
        ts_args_type = "name: string, values: unknown[]",
        ts_return_type = "Promise<void>"
    )]
    pub fn set_witness_sequence(&self, env: &Env, name: String, values: Array) -> Result<RawValue> {
        let mut items = Vec::with_capacity(values.len() as usize);
        for i in 0..values.len() {
            let item: RawValue = values
                .get(i)?
                .ok_or_else(|| Error::from_reason("a hole in a witness sequence"))?;
            items.push(script_value(env, item.0)?);
        }
        let handle = self.handle.clone();
        let promise = env.spawn_future(async move {
            handle
                .chain
                .set_witness_sequence(handle.id, &name, items)
                .await
                .map_err(reason)?;
            Ok(Shown(Presented::Undefined))
        })?;
        Ok(RawValue(promise.raw()))
    }

    /// Remove any dynamic witness override for `name` on this contract.
    #[napi]
    pub async fn remove_witness(&self, name: String) -> Result<()> {
        self.handle
            .chain
            .remove_witness(self.handle.id, &name)
            .await
            .map_err(reason)
    }

    /// Remove all dynamic witness overrides on this contract.
    #[napi]
    pub async fn clear_witnesses(&self) -> Result<()> {
        self.handle
            .chain
            .clear_witnesses(self.handle.id)
            .await
            .map_err(reason)
    }

    /// Return all recorded witness invocations on this contract.
    #[napi]
    pub async fn witness_calls(&self) -> Result<Vec<WitnessCallRecord>> {
        let calls = self
            .handle
            .chain
            .witness_calls(self.handle.id)
            .await
            .map_err(reason)?;
        Ok(calls.into_iter().map(WitnessCallRecord::from).collect())
    }

    /// Clear the recorded witness invocation log on this contract.
    #[napi]
    pub async fn clear_witness_log(&self) -> Result<()> {
        self.handle
            .chain
            .clear_witness_log(self.handle.id)
            .await
            .map_err(reason)
    }

    /// Snapshot dynamic witness overrides, sequence cursors, and call log on
    /// this contract; returns an opaque snapshot ID for `revertWitnesses`.
    #[napi]
    pub async fn snapshot_witnesses(&self) -> Result<u32> {
        let snapshot = self
            .handle
            .chain
            .snapshot_witnesses(self.handle.id)
            .await
            .map_err(reason)?;
        let mut store = self
            .handle
            .witness_snapshots
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        store.next_id = store
            .next_id
            .checked_add(1)
            .ok_or_else(|| Error::from_reason("witness snapshot ID space exhausted"))?;
        let id = store.next_id;
        store.snapshots.insert((self.handle.id, id), snapshot);
        Ok(id)
    }

    /// Restore dynamic witness overrides, sequence cursors, and call log from
    /// a snapshot previously created by `snapshotWitnesses()`.
    #[napi]
    pub async fn revert_witnesses(&self, snapshot_id: u32) -> Result<()> {
        let snapshot = {
            let store = self
                .handle
                .witness_snapshots
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            store
                .snapshots
                .get(&(self.handle.id, snapshot_id))
                .cloned()
                .ok_or_else(|| {
                    Error::from_reason(format!("unknown witness snapshot id {snapshot_id}"))
                })?
        };
        self.handle
            .chain
            .revert_witnesses(self.handle.id, snapshot)
            .await
            .map_err(reason)
    }

    /// Call `circuit` on this contract and return both its `Receipt` and
    /// structured per-contract `ContractStateDiff`s.
    #[napi(
        ts_args_type = "circuit: string, args?: unknown, caller?: { name: string }",
        ts_return_type = "Promise<{ receipt: Receipt; diffs: Array<ContractStateDiff> }>"
    )]
    pub fn call_with_diff(
        &self,
        env: &Env,
        circuit: String,
        args: Option<RawValue>,
        caller: Option<Object>,
    ) -> Result<RawValue> {
        let raw_args = match args {
            Some(raw) => Some(script_value(env, raw.0)?),
            None => None,
        };
        let normalized_args = normalize_call_args(&self.handle.artifact, &circuit, raw_args);
        let account = match caller {
            Some(account) => {
                let name: String = account
                    .get("name")?
                    .ok_or_else(|| Error::from_reason("an account has a `name`"))?;
                self.handle
                    .project
                    .account_on(&*self.handle.chain, &name)
                    .map_err(reason)?
            }
            None => self.handle.account.clone(),
        };
        transact_with_diff(env, &self.handle, circuit, Ok(normalized_args), account)
    }

    /// Run the static `MP001`–`MP005` privacy auditor over this contract.
    #[napi]
    pub async fn audit(&self) -> Result<StaticAuditReport> {
        let report = self
            .handle
            .chain
            .static_audit(self.handle.id)
            .await
            .map_err(reason)?;
        Ok(StaticAuditReport::from(&report))
    }

    /// Run the static `MP001`–`MP005` privacy auditor over this contract.
    #[napi]
    pub async fn static_audit(&self) -> Result<StaticAuditReport> {
        self.audit().await
    }

    /// Run the static `MP001`–`MP005` privacy auditor over this contract and
    /// fail if any warning (`Medium`) or error (`High`) finding is present.
    #[napi]
    pub async fn assert_privacy_clean(&self) -> Result<StaticAuditReport> {
        let report = self
            .handle
            .chain
            .assert_privacy_clean(self.handle.id)
            .await
            .map_err(reason)?;
        Ok(StaticAuditReport::from(&report))
    }
}

/// Names a circuit cannot take as a method, because the class has them.
const RESERVED: &[&str] = &[
    "name",
    "address",
    "account",
    "as",
    "state",
    "privateState",
    "call",
    "merklePath",
    "publicState",
    "mintedToken",
    "exposes",
    "circuitMaintenanceTx",
    "contractMaintenanceTx",
    "ledger",
    "tx",
    "txWithDiff",
    "callWithDiff",
    "setWitness",
    "setWitnessWithState",
    "setWitnessSequence",
    "removeWitness",
    "clearWitnesses",
    "witnessCalls",
    "clearWitnessLog",
    "snapshotWitnesses",
    "revertWitnesses",
    "withWitness",
    "scopedWitness",
    "audit",
    "staticAudit",
    "assertPrivacyClean",
    "constructor",
];

/// A `Contract` instance with a method per circuit, each circuit's receipt
/// under `tx`, each circuit's `{ receipt, diffs }` under `txWithDiff`, and a
/// reader per ledger field under `ledger`.
fn contract_instance(env: &Env, handle: Handle) -> Result<RawValue> {
    let mut instance = Contract {
        handle: handle.clone(),
    }
    .into_instance(env)?;
    let mut ledger = Object::new(env)?;
    for field in handle.artifact.ledger_fields() {
        let (h, name, storage) = (handle.clone(), field.name.clone(), field.storage.clone());
        let read = env
            .create_function_from_closure::<(), RawValue, _>(&field.name, move |ctx| {
                read_field(ctx.env, &h, name.clone(), storage.clone())
            })?;
        ledger.set_named_property(&field.name, read)?;
    }
    instance.set_named_property("ledger", ledger)?;
    let mut tx = Object::new(env)?;
    let mut tx_with_diff = Object::new(env)?;
    for circuit in handle.artifact.circuits().iter().filter(|c| c.exported) {
        let (h, name) = (handle.clone(), circuit.name.clone());
        let receipt =
            env.create_function_from_closure::<(), RawValue, _>(&circuit.name, move |ctx| {
                let args = ctx.arguments::<RawValue>()?;
                transact(ctx.env, &h, name.clone(), &args, true)
            })?;
        tx.set_named_property(&circuit.name, receipt)?;
        let (h, name) = (handle.clone(), circuit.name.clone());
        let with_diff =
            env.create_function_from_closure::<(), RawValue, _>(&circuit.name, move |ctx| {
                let args = ctx.arguments::<RawValue>()?;
                let packed = pack_variadic_args(ctx.env, &args);
                transact_with_diff(ctx.env, &h, name.clone(), packed, h.account.clone())
            })?;
        tx_with_diff.set_named_property(&circuit.name, with_diff)?;
        if !RESERVED.contains(&circuit.name.as_str()) {
            let (h, name) = (handle.clone(), circuit.name.clone());
            let method =
                env.create_function_from_closure::<(), RawValue, _>(&circuit.name, move |ctx| {
                    let args = ctx.arguments::<RawValue>()?;
                    transact(ctx.env, &h, name.clone(), &args, false)
                })?;
            instance.set_named_property(&circuit.name, method)?;
        }
    }
    instance.set_named_property("tx", tx)?;
    instance.set_named_property("txWithDiff", tx_with_diff)?;
    let h = handle.clone();
    let call = env.create_function_from_closure::<(), RawValue, _>("call", move |ctx| {
        let args = ctx.arguments::<RawValue>()?;
        let (circuit, rest) = args
            .split_first()
            .ok_or_else(|| Error::from_reason("call(circuit, ...args) names a circuit"))?;
        let circuit = unsafe { String::from_napi_value(ctx.env.raw(), circuit.0)? };
        transact(ctx.env, &h, circuit, rest, false)
    })?;
    instance.set_named_property("call", call)?;
    instance.set_named_property("circuitMaintenanceTx", circuit_maintenance(env, &handle)?)?;
    let mut contract_maintenance = Object::new(env)?;
    let h = handle;
    let replace =
        env.create_function_from_closure::<(), RawValue, _>("replaceAuthority", move |ctx| {
            let key: Uint8Array = ctx.first_arg()?;
            let key = <[u8; 32]>::try_from(key.as_ref())
                .map_err(|_| reason(format!("a signing key is 32 bytes, not {}", key.len())))?;
            let h = h.clone();
            let promise = ctx
                .env
                .spawn_future(async move { landed(h.chain.replace_authority(h.id, key).await) })?;
            Ok(RawValue(promise.raw()))
        })?;
    contract_maintenance.set_named_property("replaceAuthority", replace)?;
    instance.set_named_property("contractMaintenanceTx", contract_maintenance)?;
    Ok(RawValue(instance.raw()))
}

/// `{ [circuit]: { removeVerifierKey(), insertVerifierKey(key) } }` for
/// each provable circuit, as its maintenance authority.
fn circuit_maintenance<'env>(env: &'env Env, handle: &Handle) -> Result<Object<'env>> {
    let mut all = Object::new(env)?;
    for circuit in handle
        .artifact
        .circuits()
        .iter()
        .filter(|c| c.exported && c.proof)
    {
        let mut ops = Object::new(env)?;
        let (h, name) = (handle.clone(), circuit.name.clone());
        let remove =
            env.create_function_from_closure::<(), RawValue, _>("removeVerifierKey", move |ctx| {
                let (h, name) = (h.clone(), name.clone());
                let promise = ctx.env.spawn_future(async move {
                    landed(h.chain.remove_verifier_key(h.id, &name).await)
                })?;
                Ok(RawValue(promise.raw()))
            })?;
        ops.set_named_property("removeVerifierKey", remove)?;
        let (h, name) = (handle.clone(), circuit.name.clone());
        let insert =
            env.create_function_from_closure::<(), RawValue, _>("insertVerifierKey", move |ctx| {
                let key: Uint8Array = ctx.first_arg()?;
                let key = key.to_vec();
                let (h, name) = (h.clone(), name.clone());
                let promise = ctx.env.spawn_future(async move {
                    landed(h.chain.insert_verifier_key(h.id, &name, &key).await)
                })?;
                Ok(RawValue(promise.raw()))
            })?;
        ops.set_named_property("insertVerifierKey", insert)?;
        all.set_named_property(&circuit.name, ops)?;
    }
    Ok(all)
}

/// Where a maintenance transaction landed; `undefined` on the simulator.
fn landed(
    result: moonproof_testkit::Result<Option<moonproof_testkit::Submitted>>,
) -> Result<Shown> {
    let submitted = result.map_err(reason)?;
    Ok(Shown(crate::shared::landed(submitted.as_ref())))
}

fn read_field(env: &Env, handle: &Handle, field: String, storage: Storage) -> Result<RawValue> {
    let handle = handle.clone();
    let promise = env.spawn_future(async move {
        let value = handle.chain.read(handle.id, &field).await.map_err(reason)?;
        Ok(Shown(present::stored(&value, &storage).map_err(reason)?))
    })?;
    Ok(RawValue(promise.raw()))
}

fn pack_variadic_args(env: &Env, args: &[RawValue]) -> Result<IrValue> {
    let values = args
        .iter()
        .map(|arg| script_value(env, arg.0))
        .collect::<Result<Vec<_>>>()?;
    Ok(match values.len() {
        0 => IrValue::Null,
        1 => values.into_iter().next().unwrap_or(IrValue::Null),
        _ => IrValue::Array(values),
    })
}

fn normalize_call_args(artifact: &Artifact, circuit: &str, args: Option<IrValue>) -> IrValue {
    let Some(val) = args else {
        return IrValue::Null;
    };
    let Ok(body) = artifact.circuit(circuit) else {
        return val;
    };
    if body.arguments.is_empty() {
        if matches!(&val, IrValue::Array(items) if items.is_empty()) {
            return IrValue::Null;
        }
        return val;
    }
    if body.arguments.len() == 1
        && !matches!(
            body.arguments[0].arg_type,
            TypeDescriptor::Vector { .. } | TypeDescriptor::Tuple { .. }
        )
        && let IrValue::Array(mut items) = val
    {
        if items.len() == 1 {
            return items.pop().unwrap_or(IrValue::Null);
        }
        return IrValue::Array(items);
    }
    val
}

/// Call `circuit` with `args` as `caller` and resolve to `{ receipt, diffs }`.
fn transact_with_diff(
    env: &Env,
    handle: &Handle,
    circuit: String,
    args: Result<IrValue>,
    caller: Account,
) -> Result<RawValue> {
    let result_type = handle
        .artifact
        .circuit(&circuit)
        .map(|c| c.result_type.clone());
    let handle = handle.clone();
    let work = async move {
        let result_type = result_type.map_err(reason)?;
        let args = args?;
        let execution = handle
            .chain
            .call_with_diff(handle.id, &circuit, args, &caller)
            .await;
        match execution {
            Ok((outcome, diffs)) => Ok(Ok((
                outcome,
                diffs
                    .iter()
                    .map(ContractStateDiff::from)
                    .collect::<Vec<_>>(),
                result_type,
            ))),
            Err(moonproof_testkit::Error::Reverted {
                contract,
                circuit,
                reason,
            }) => Ok(Err(crate::shared::Revert {
                contract,
                circuit,
                reason,
            })),
            Err(other) => Err(reason(other)),
        }
    };
    let promise = env.spawn_future_with_callback(
        work,
        move |env,
              execution: std::result::Result<
            (CallOutcome, Vec<ContractStateDiff>, TypeDescriptor),
            crate::shared::Revert,
        >| {
            let (outcome, diffs, result_type) = match execution {
                Ok(entry) => entry,
                Err(revert) => return Err(revert_error(*env, &revert)),
            };
            let receipt = Receipt {
                outcome,
                result_type,
            }
            .into_instance(env)?;
            let mut out = Object::new(env)?;
            out.set_named_property("receipt", receipt)?;
            out.set_named_property("diffs", diffs)?;
            Ok(RawValue(out.raw()))
        },
    )?;
    Ok(RawValue(promise.raw()))
}

/// Call `circuit` with `args` as the handle's account, in the chain's open
/// batch when there is one: its value, or with `receipt` the receipt. A
/// failed `assert` rejects with an `Error` carrying `reason`, `contract`
/// and `circuit`.
fn transact(
    env: &Env,
    handle: &Handle,
    circuit: String,
    args: &[RawValue],
    receipt: bool,
) -> Result<RawValue> {
    // Invalid arguments or an unknown circuit reject, as a failed call does,
    // rather than throwing synchronously from a Promise-returning method.
    let result_type = handle
        .artifact
        .circuit(&circuit)
        .map(|c| c.result_type.clone());
    let values = args
        .iter()
        .map(|arg| script_value(env, arg.0))
        .collect::<Result<Vec<_>>>();
    let batch = *handle.open.lock().unwrap_or_else(PoisonError::into_inner);
    let handle = handle.clone();
    let work = async move {
        let result_type = result_type.map_err(reason)?;
        let values = values?;
        let args = match values.len() {
            0 => IrValue::Null,
            1 => values.into_iter().next().unwrap_or(IrValue::Null),
            _ => IrValue::Array(values),
        };
        let called = match batch {
            Some(batch) => {
                let batch = Batch::from_id(batch);
                handle
                    .chain
                    .call_in(&batch, handle.id, &circuit, args, &handle.account)
                    .await
            }
            None => {
                handle
                    .chain
                    .call(handle.id, &circuit, args, &handle.account)
                    .await
            }
        };
        crate::shared::called(called)
            .map(|called| called.map(|outcome| (outcome, result_type)))
            .map_err(reason)
    };
    let promise =
        env.spawn_future_with_callback(
            work,
            move |env,
                  called: std::result::Result<
                (CallOutcome, TypeDescriptor),
                crate::shared::Revert,
            >| {
                let (outcome, result_type) = match called {
                    Ok(called) => called,
                    Err(revert) => return Err(revert_error(*env, &revert)),
                };
                if receipt {
                    let instance = Receipt {
                        outcome,
                        result_type,
                    }
                    .into_instance(env)?;
                    return Ok(RawValue(instance.raw()));
                }
                let shown = present::typed(&outcome.result, &result_type).map_err(reason)?;
                Ok(RawValue(unsafe { presented_to_napi(env.raw(), &shown)? }))
            },
        )?;
    Ok(RawValue(promise.raw()))
}

/// The `Error` a revert rejects with: its message, and `contract`,
/// `circuit` and `reason` as properties so a test matches the assertion's
/// own message.
fn revert_error(env: Env, revert: &crate::shared::Revert) -> Error {
    let message = revert.message();
    let built = || -> Result<Error> {
        let mut error = env.create_error(Error::from_reason(message.clone()))?;
        error.set_named_property("contract", revert.contract.as_str())?;
        error.set_named_property("circuit", revert.circuit.as_str())?;
        error.set_named_property("reason", revert.reason.as_str())?;
        Ok(Error::from(error.to_unknown()))
    };
    built().unwrap_or_else(|_| Error::from_reason(message))
}

/// A script's value for a circuit: a `Contract` passed where a contract
/// type is taken becomes the `{ bytes }` reference that type is; arrays
/// are walked for them.
fn script_value(env: &Env, value: sys::napi_value) -> Result<IrValue> {
    let unknown = unsafe { Unknown::from_napi_value(env.raw(), value)? };
    if Contract::instance_of(env, &unknown)? {
        let contract = unsafe { ClassInstance::<Contract>::from_napi_value(env.raw(), value)? };
        let bytes = IrValue::Bytes(contract.handle.address.to_vec());
        return Ok(IrValue::Object(
            [("bytes".to_owned(), bytes)].into_iter().collect(),
        ));
    }
    if unknown.is_array()? {
        let array = unsafe { Array::from_napi_value(env.raw(), value)? };
        let mut items = Vec::with_capacity(array.len() as usize);
        for i in 0..array.len() {
            let item: RawValue = array
                .get(i)?
                .ok_or_else(|| Error::from_reason("a hole in an array argument"))?;
            items.push(script_value(env, item.0)?);
        }
        return Ok(IrValue::Array(items));
    }
    Ok(unsafe { RuntimeValue::from_napi_value(env.raw(), value)? }.0)
}

/// Where a balance is held: a `Contract`, an account by its `userAddress`, or
/// a 64-hex user address string.
fn holder_of(env: &Env, who: RawValue) -> Result<Holder> {
    let unknown = unsafe { Unknown::from_napi_value(env.raw(), who.0)? };
    if unknown.get_type()? == ValueType::String {
        let address = unknown
            .coerce_to_string()?
            .into_utf8()?
            .as_str()?
            .to_owned();
        return Ok(Holder::User(
            moonproof_testkit::bytes32(&address).map_err(Error::from_reason)?,
        ));
    }
    if Contract::instance_of(env, &unknown)? {
        let contract = unsafe { ClassInstance::<Contract>::from_napi_value(env.raw(), who.0)? };
        return Ok(Holder::Contract(contract.handle.address));
    }
    let account = unsafe { Object::from_napi_value(env.raw(), who.0) }.map_err(|_| {
        Error::from_reason("a balance belongs to an account, a deployed contract, or a hex address")
    })?;
    let address: String = account.get("userAddress")?.ok_or_else(|| {
        Error::from_reason("a balance belongs to an account, a deployed contract, or a hex address")
    })?;
    Ok(Holder::User(
        moonproof_testkit::bytes32(&address).map_err(Error::from_reason)?,
    ))
}

fn u64_of(value: RuntimeValue, label: &str) -> Result<u64> {
    match value.0 {
        IrValue::Int(n) => u64::try_from(n).map_err(|_| {
            Error::from_reason(format!("{label} must be a non-negative 64-bit integer"))
        }),
        IrValue::String(s) => s.parse::<u64>().map_err(|_| {
            Error::from_reason(format!("{label} must be a non-negative 64-bit integer"))
        }),
        other => Err(Error::from_reason(format!(
            "{label} must be a number or bigint, not {other}"
        ))),
    }
}

fn u128_of(value: RuntimeValue, label: &str) -> Result<u128> {
    match value.0 {
        IrValue::Int(n) => u128::try_from(n).map_err(|_| {
            Error::from_reason(format!("{label} must be a non-negative 128-bit integer"))
        }),
        IrValue::String(s) => s.parse::<u128>().map_err(|_| {
            Error::from_reason(format!("{label} must be a non-negative 128-bit integer"))
        }),
        other => Err(Error::from_reason(format!(
            "{label} must be a number, bigint, or decimal string, not {other}"
        ))),
    }
}

/// A token from its string form or a 32-byte color; NIGHT when absent.
fn token_of(token: Option<RuntimeValue>) -> Result<Token> {
    crate::shared::token(token.map(|t| t.0)).map_err(Error::from_reason)
}

/// What a witness answers: the value the circuit sees, and the private
/// state that follows.
#[napi(object)]
pub struct WitnessAnswer {
    pub observed: RuntimeValue,
    pub next: Option<RuntimeValue>,
}

/// One witness call: the private state and the arguments, shaped by their
/// declared types.
pub struct WitnessCall {
    private_state: Presented,
    args: Vec<Presented>,
}

/// A witness call's arguments, spread: `(privateState, ...args)`.
pub struct Spread(WitnessCall);

impl JsValuesTupleIntoVec for Spread {
    #[expect(
        clippy::not_unsafe_ptr_arg_deref,
        reason = "napi-rs's trait hands a safe method the raw env; it is the JS thread's live env, as in napi-rs's own impls"
    )]
    fn into_vec(self, env: sys::napi_env) -> Result<Vec<sys::napi_value>> {
        let mut out = Vec::with_capacity(self.0.args.len() + 1);
        out.push(unsafe { presented_to_napi(env, &self.0.private_state)? });
        for arg in &self.0.args {
            out.push(unsafe { presented_to_napi(env, arg)? });
        }
        Ok(out)
    }
}

type WitnessFn = ThreadsafeFunction<WitnessCall, WitnessAnswer, Spread, Status, false, true>;

/// JS witnesses, by name.
struct NodeWitnesses {
    callbacks: HashMap<String, Arc<WitnessFn>>,
    arguments: HashMap<String, Vec<TypeDescriptor>>,
}

impl std::fmt::Debug for NodeWitnesses {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NodeWitnesses")
            .field("witnesses", &self.callbacks.keys().collect::<Vec<_>>())
            .finish_non_exhaustive()
    }
}

fn node_witnesses(table: &Object, artifact: &Artifact) -> Result<Arc<dyn RtWitnesses>> {
    let mut callbacks = HashMap::new();
    for name in Object::keys(table)? {
        let function: Function<Spread, WitnessAnswer> = table.get_named_property(&name)?;
        let tsfn = function
            .build_threadsafe_function::<WitnessCall>()
            .callee_handled::<false>()
            .weak::<true>()
            .build_callback(|ctx: ThreadsafeCallContext<WitnessCall>| Ok(Spread(ctx.value)))?;
        callbacks.insert(name, Arc::new(tsfn));
    }
    let arguments = artifact
        .witnesses()
        .iter()
        .map(|w| {
            (
                w.name.clone(),
                w.arguments.iter().map(|a| a.arg_type.clone()).collect(),
            )
        })
        .collect();
    Ok(Arc::new(NodeWitnesses {
        callbacks,
        arguments,
    }))
}

impl RtWitnesses for NodeWitnesses {
    fn invoke(
        &self,
        witness_name: &str,
        args: &IrValue,
        private_state: &IrValue,
    ) -> IrResult<WitnessResult> {
        let callback = self.callbacks.get(witness_name).ok_or_else(|| {
            IrDriverError::Witness(format!(
                "no witness `{witness_name}`; pass one in `witnesses: {{ {witness_name}: (privateState, ...args) => ... }}`"
            ))
        })?;
        let items = match args {
            IrValue::Array(items) => items.as_slice(),
            IrValue::Null => &[],
            other => std::slice::from_ref(other),
        };
        let shown = match self.arguments.get(witness_name) {
            Some(types) if types.len() == items.len() => items
                .iter()
                .zip(types)
                .map(|(item, ty)| present::typed(item, ty))
                .collect::<std::result::Result<Vec<_>, _>>()
                .map_err(|e| IrDriverError::Witness(e.to_string()))?,
            _ => items.iter().map(present::plain).collect(),
        };
        let call = WitnessCall {
            private_state: present::plain(private_state),
            args: shown,
        };
        let callback = Arc::clone(callback);
        // The circuit runs on a tokio worker; the witness runs on the JS
        // thread, which is free while it awaits the call's promise.
        let answer = tokio::task::block_in_place(|| {
            tokio::runtime::Handle::current()
                .block_on(async move { callback.call_async(call).await })
        })
        .map_err(|e| {
            IrDriverError::Witness(format!("witness `{witness_name}` threw: {}", e.reason))
        })?;
        Ok(WitnessResult {
            observed: answer.observed.0,
            next_private_state: answer.next.map_or_else(|| private_state.clone(), |n| n.0),
        })
    }
}

/// NIGHT, the native unshielded token: its type is all zeros.
#[napi]
pub const NIGHT: &str = "0000000000000000000000000000000000000000000000000000000000000000";

/// What a circuit call returned and did.
#[napi]
pub struct Receipt {
    outcome: CallOutcome,
    result_type: TypeDescriptor,
}

#[napi]
impl Receipt {
    /// The circuit's return value, shaped by its declared type.
    #[napi(getter, ts_return_type = "unknown")]
    pub fn result(&self) -> Result<Shown> {
        present::typed(&self.outcome.result, &self.result_type)
            .map(Shown)
            .map_err(reason)
    }

    /// What it claimed and moved, as the ledger checks it.
    #[napi(getter, ts_return_type = "Record<string, unknown>")]
    pub fn effects(&self) -> Shown {
        Shown(moonproof_testkit::present::effects(&self.outcome.effects))
    }

    #[napi(
        getter,
        ts_return_type = "Array<{ contract: string; version: number; tag: number; kind: string | null; data: Uint8Array[] }>"
    )]
    pub fn events(&self) -> Shown {
        Shown(crate::shared::events(&self.outcome))
    }

    #[napi(
        getter,
        ts_return_type = "Array<{ holder: { user: string } | { contract: string }; token: string; delta: bigint }>"
    )]
    pub fn balance_changes(&self) -> Shown {
        Shown(crate::shared::balance_changes(&self.outcome))
    }

    /// Each call it made to another contract, in order.
    #[napi(
        getter,
        ts_return_type = "Array<{ contract: string; circuit: string; effects: Record<string, unknown> }>"
    )]
    pub fn calls(&self) -> Shown {
        Shown(crate::shared::calls(&self.outcome))
    }

    /// Everything the call puts on chain, serialized.
    #[napi(getter)]
    pub fn public_data(&self) -> Uint8Array {
        Uint8Array::new(self.outcome.public_data.clone())
    }

    /// The transaction that carried the call, on a network.
    #[napi(getter)]
    pub fn tx_hash(&self) -> Option<String> {
        self.outcome.submitted.as_ref().map(|s| s.tx_hash.clone())
    }

    #[napi(getter, ts_return_type = "number | undefined")]
    pub fn block_height(&self) -> Option<Shown> {
        self.outcome
            .submitted
            .as_ref()
            .map(|s| Shown(Presented::whole(u128::from(s.block_height))))
    }

    /// How much the call moved `who`'s balance of `token` (NIGHT by
    /// default).
    #[napi(
        ts_args_type = "who: { userAddress: string } | Contract, token?: string | Uint8Array",
        ts_return_type = "bigint"
    )]
    pub fn balance_change(
        &self,
        env: &Env,
        who: RawValue,
        token: Option<RuntimeValue>,
    ) -> Result<Shown> {
        let holder = holder_of(env, who)?;
        let token = token_of(token)?;
        Ok(Shown(Presented::signed_big(
            self.outcome.balance_change(holder, token),
        )))
    }

    /// Whether the call emitted an event of kind (`"UnshieldedMint"`) or
    /// numeric tag `event`.
    #[napi(ts_args_type = "event: string | number")]
    pub fn emitted(&self, event: RuntimeValue) -> Result<bool> {
        let event = crate::shared::event(event.0).map_err(Error::from_reason)?;
        Ok(self.outcome.emitted(&event))
    }

    /// Whether `secret` (bytes, UTF-8 text or an integer) shows in what
    /// the call put on chain.
    #[napi(ts_args_type = "secret: Uint8Array | string | bigint | number")]
    pub fn exposes(&self, secret: RuntimeValue) -> Result<bool> {
        self.outcome
            .exposes(&secret_of(secret)?)
            .map_err(Error::from_reason)
    }

    /// Live ZKIR v3.2 verification reports collected for the root and callee
    /// frames when ZKIR checking is enabled on the chain.
    #[napi(getter)]
    pub fn zkir_reports(&self) -> Vec<ZkirCheckReport> {
        self.outcome
            .zkir_reports
            .iter()
            .map(ZkirCheckReport::from)
            .collect()
    }

    /// Per-contract structured ledger state diffs produced by this call.
    #[napi(getter)]
    pub fn state_diffs(&self) -> Vec<ContractStateDiff> {
        self.outcome
            .state_diffs
            .iter()
            .map(ContractStateDiff::from)
            .collect()
    }
}

fn secret_of(value: RuntimeValue) -> Result<moonproof_testkit::expect::Secret> {
    crate::shared::secret(value.0).map_err(Error::from_reason)
}
