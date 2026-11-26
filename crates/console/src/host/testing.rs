//! The contract-chain surface scripts, tests and the console share, as
//! native classes over `moonproof-testkit`'s [`ContractChain`]:
//!
//! - `simulator()` answers a `Chain` running contracts in process;
//!   `connect(network?, wallet?)` one on a configured network, the same
//!   one each time for the same network and wallet.
//! - `Chain` deploys a project contract by name or a loaded `Artifact`,
//!   joins one already deployed, batches calls into one landing, and
//!   moves balances and the clock; `Contract` calls its circuits (each a
//!   method, its receipt under `tx`), reads its ledger, maintains its
//!   verifier keys and authority, and acts `as` another account.
//!
//! Every native closure captures Rust handles only, never a JS value, so
//! the collector sees each reference it must.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};

use anyhow::anyhow;
use ferrijs::rquickjs::function::{Opt, Rest};
use ferrijs::rquickjs::{self, Class, Ctx, Function, Object, Promise, Value};
use ferrijs::Extension;
use moonproof_runtime::witnesses::Witnesses;
use moonproof_runtime::NoWitnesses;
use moonproof_runtime_ir::ir::{Storage, TypeDescriptor};
use moonproof_runtime_ir::RuntimeValue;
use moonproof_testkit::{
    Account, Artifact, Batch, CallOutcome, Chain, ContractChain, ContractId, Holder, NetworkChain, RngSource,
    Snapshot, Submitted, Token,
};
use rquickjs::class::Trace;
use rquickjs::JsLifetime;

use super::json_bridge::{js_to_runtime, ledger_to_js, runtime_to_js, typed_to_js};
use super::receipt::{bigint, holder_from, receipt_to_js, token_from, token_to_js};
use super::throw;
use crate::witnesses::{collect_js_witnesses, JsWitnesses};

/// The project a test realm runs in: where its contracts are found and
/// which accounts it declares.
pub struct TestProject {
    pub root: PathBuf,
    pub config: moonproof_config::Config,
    /// Where every simulator of the run counts its circuit calls, when the
    /// run reports coverage.
    pub coverage: Option<Arc<moonproof_testkit::Coverage>>,
}

/// Where a realm's project comes from: handed in, or found from the
/// working directory the first time a contract or account is asked for.
enum ProjectSource {
    Given(Arc<TestProject>),
    WorkingDirectory(OnceLock<Result<Arc<TestProject>, String>>),
}

/// What one realm's chains share: the project, the artifacts loaded from
/// it so far, and the network chains connected, one per network and
/// wallet.
struct Environment {
    project: ProjectSource,
    artifacts: Mutex<HashMap<String, Artifact>>,
    networks: tokio::sync::Mutex<HashMap<(String, String), Arc<NetworkChain>>>,
    /// Whether a network deploy is recorded in the project's deployment
    /// cache: a script's or the console's is, a test's is not.
    records_deployments: bool,
}

impl Environment {
    fn project(&self) -> anyhow::Result<Arc<TestProject>> {
        match &self.project {
            ProjectSource::Given(project) => Ok(Arc::clone(project)),
            ProjectSource::WorkingDirectory(found) => found
                .get_or_init(|| project_from_working_directory().map(Arc::new).map_err(|e| format!("{e:#}")))
                .clone()
                .map_err(|e| anyhow!(e)),
        }
    }

    fn artifact(&self, name: &str) -> anyhow::Result<Artifact> {
        let mut cache = self.artifacts.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(found) = cache.get(name) {
            return Ok(found.clone());
        }
        let project = self.project()?;
        let artifact = Artifact::from_project(&project.root, &project.config, name)?;
        cache.insert(name.to_owned(), artifact.clone());
        Ok(artifact)
    }

    fn account(&self, name: &str) -> anyhow::Result<Account> {
        let project = self.project().ok();
        Ok(Account::named(project.as_ref().map(|p| &p.config), name)?)
    }

    /// The chain on `network` signing with `wallet`: connected on first
    /// use, the same chain after.
    async fn network_chain(
        &self,
        network: moonproof_session::wallet::chain::NetworkConfig,
        wallet: String,
        rng: Option<RngSource>,
    ) -> anyhow::Result<Arc<NetworkChain>> {
        let mut networks = self.networks.lock().await;
        let key = (network.name.clone(), wallet.clone());
        if let Some(found) = networks.get(&key) {
            return Ok(Arc::clone(found));
        }
        let signer = moonproof_session::signer::Signer::connect(network, &wallet).await?;
        let mut chain = NetworkChain::new(Arc::new(signer));
        if self.records_deployments {
            if let Ok(project) = self.project() {
                chain = chain.recording_deployments(project.root.clone());
            }
        }
        if let Some(rng) = rng {
            chain = chain.with_rng(rng);
        }
        let chain = Arc::new(chain);
        networks.insert(key, Arc::clone(&chain));
        Ok(chain)
    }

    /// The artifact `contract` names: a project contract by name, or a
    /// loaded `Artifact`.
    fn artifact_of<'js>(&self, ctx: &Ctx<'js>, contract: &Value<'js>) -> rquickjs::Result<Artifact> {
        if let Ok(loaded) = Class::<ArtifactJs>::from_value(contract) {
            return Ok(loaded.borrow().artifact.clone());
        }
        let name = contract
            .as_string()
            .map(rquickjs::String::to_string)
            .transpose()?
            .ok_or_else(|| throw(ctx, anyhow!("a contract is a project contract's name or a loaded Artifact")))?;
        self.artifact(&name).map_err(|e| throw(ctx, e))
    }

    /// The wallet `[dev.accounts.<name>] wallet` maps account `name` to.
    fn account_wallet(&self, name: &str) -> Option<String> {
        let project = self.project().ok()?;
        project.config.dev.as_ref()?.accounts.get(name)?.wallet.clone()
    }
}

/// The project whose `moonproof.toml` the working directory is in.
fn project_from_working_directory() -> anyhow::Result<TestProject> {
    let resolved = moonproof_config::resolver::resolve()?;
    let root = resolved
        .project_path
        .as_deref()
        .and_then(std::path::Path::parent)
        .ok_or_else(|| anyhow!("deploying a project's contracts needs a moonproof.toml here or above"))?
        .to_path_buf();
    Ok(TestProject {
        root,
        config: resolved.merged,
        coverage: None,
    })
}

/// The realm's environment, as host state.
#[derive(Clone)]
struct Env(Arc<Environment>);

fn environment(ctx: &Ctx<'_>) -> rquickjs::Result<Arc<Environment>> {
    ferrijs::host::get::<Env>(ctx)
        .map(|env| env.0)
        .ok_or_else(|| throw(ctx, anyhow!("no moonproof project is installed in this realm")))
}

/// The contract-chain surface as a realm extension.
pub struct TestingExtension {
    environment: Arc<Environment>,
}

impl TestingExtension {
    /// The surface for a test run of `project`, whose network deploys are
    /// not recorded as the project's.
    #[must_use]
    pub fn new(project: Arc<TestProject>) -> Self {
        Self::with(ProjectSource::Given(project), false)
    }

    /// The surface for the project the working directory is in, found when
    /// a script first deploys or names an account; its network deploys are
    /// recorded in the project's deployment cache.
    #[must_use]
    pub fn from_working_directory() -> Self {
        Self::with(ProjectSource::WorkingDirectory(OnceLock::new()), true)
    }

    fn with(project: ProjectSource, records_deployments: bool) -> Self {
        Self {
            environment: Arc::new(Environment {
                project,
                artifacts: Mutex::new(HashMap::new()),
                networks: tokio::sync::Mutex::new(HashMap::new()),
                records_deployments,
            }),
        }
    }
}

/// NIGHT, the native unshielded token: its type is all zeros.
const NIGHT: &str = "0000000000000000000000000000000000000000000000000000000000000000";

impl Extension for TestingExtension {
    fn name(&self) -> &'static str {
        "moonproof-testing"
    }

    fn install(
        &self,
        ctx: &Ctx<'_>,
    ) -> rquickjs::Result<()> {
        ferrijs::host::set(ctx, Env(Arc::clone(&self.environment)));
        let globals = ctx.globals();
        Class::<ChainJs>::define(&globals)?;
        Class::<ContractJs>::define(&globals)?;
        Class::<ArtifactJs>::define(&globals)?;
        globals.set("simulator", Function::new(ctx.clone(), simulator)?.with_name("simulator")?)?;
        globals.set("connect", Function::new(ctx.clone(), connect)?.with_name("connect")?)?;
        globals.set("NIGHT", NIGHT)
    }
}

/// `simulator()`: a new in-process chain for the realm's project.
fn simulator(ctx: Ctx<'_>) -> rquickjs::Result<Class<'_, ChainJs>> {
    let env = environment(&ctx)?;
    let mut chain = Chain::simulator();
    if let Some(coverage) = env.project().ok().and_then(|p| p.coverage.clone()) {
        chain = chain.with_coverage(coverage);
    }
    Class::instance(ctx, ChainJs { chain: Arc::new(chain), env })
}

/// `connect(network?, wallet?)`: the configured network `network` (the
/// session's when omitted), signing with `wallet` (the session's).
fn connect(
    #[expect(clippy::needless_pass_by_value, reason = "rquickjs hands a native function its `Ctx` by value")]
    ctx: Ctx<'_>,
    network: Opt<String>,
    wallet: Opt<String>,
) -> rquickjs::Result<Promise<'_>> {
    let (network, wallet) = (network.0, wallet.0);
    let env = environment(&ctx)?;
    let wallet = match wallet {
        Some(name) => name,
        None => super::session(&ctx)?.wallet_name().map_err(|e| throw(&ctx, e))?,
    };
    let network =
        moonproof_session::signer::Signer::resolve_network(network.as_deref()).map_err(|e| throw(&ctx, e))?;
    // The session's seed, when a script sets one, makes the chain's
    // transactions reproducible.
    let rng = super::session(&ctx).ok().map(|session| -> RngSource { Arc::new(move || session.next_rng()) });
    let work_env = Arc::clone(&env);
    let work = async move { work_env.network_chain(network, wallet, rng).await };
    super::promise(&ctx, work, move |ctx, chain: Arc<NetworkChain>| {
        Ok(Class::instance(ctx.clone(), ChainJs { chain, env })?.into_value())
    })
}

/// `connect()`, then `then` on the chain it answers: how the console's
/// `deploy`, `join` and `scopedTx` act on the session's network.
pub(crate) fn on_session_chain<'js, F>(ctx: &Ctx<'js>, then: F) -> rquickjs::Result<Promise<'js>>
where
    F: FnOnce(&Ctx<'js>, &ChainJs) -> rquickjs::Result<Promise<'js>> + 'js,
{
    let connected = connect(ctx.clone(), Opt(None), Opt(None))?;
    let work = async move { connected.into_future::<Class<'js, ChainJs>>().await.map_err(|e| anyhow!("{e}")) };
    super::promise(ctx, work, move |ctx, chain: Class<'js, ChainJs>| {
        Ok(then(ctx, &chain.borrow())?.into_value())
    })
}

/// A chain contracts deploy on: the simulator or a network.
#[derive(Trace, JsLifetime)]
#[rquickjs::class(rename = "Chain")]
pub struct ChainJs {
    #[qjs(skip_trace)]
    chain: Arc<dyn ContractChain>,
    #[qjs(skip_trace)]
    env: Arc<Environment>,
}

#[rquickjs::methods(rename_all = "camelCase")]
impl ChainJs {
    /// A chain comes from `simulator()` or `connect()`, never `new`.
    #[qjs(constructor)]
    pub fn new(
        #[expect(clippy::needless_pass_by_value, reason = "rquickjs hands a constructor its `Ctx` by value")]
        ctx: Ctx<'_>,
    ) -> rquickjs::Result<Self> {
        Err(throw(&ctx, anyhow!("a Chain comes from simulator() or connect(), not new Chain()")))
    }

    /// `"simulator"`, or the network's name.
    #[qjs(get)]
    pub fn kind(&self) -> String {
        self.chain.kind().to_owned()
    }

    /// An account by name. Where one wallet signs (a network), a name
    /// resolves only to that wallet: its own name, or one the project maps
    /// to it with `[dev.accounts.<name>] wallet = "<wallet>"`.
    pub fn account<'js>(
        &self,
        #[expect(clippy::needless_pass_by_value, reason = "rquickjs hands a method its `Ctx` by value")]
        ctx: Ctx<'js>,
        #[expect(
            clippy::needless_pass_by_value,
            reason = "rquickjs extracts JS arguments by value; a `&T` parameter would mean a borrowed class instance"
        )]
        name: String,
    ) -> rquickjs::Result<Object<'js>> {
        let account = named_account(&self.env, &*self.chain, &name).map_err(|e| throw(&ctx, e))?;
        account_object(&ctx, &account, &name)
    }

    /// Deploy project contract `contract`; `options` names the deployer
    /// (`as`), the constructor's `args`, its `witnesses` and their
    /// starting `privateState`.
    pub fn deploy<'js>(
        &self,
        #[expect(clippy::needless_pass_by_value, reason = "rquickjs hands a method its `Ctx` by value")]
        ctx: Ctx<'js>,
        #[expect(
            clippy::needless_pass_by_value,
            reason = "rquickjs extracts JS arguments by value; a `&T` parameter would mean a borrowed class instance"
        )]
        contract: Value<'js>,
        options: Opt<Value<'js>>,
    ) -> rquickjs::Result<Promise<'js>> {
        let env = Arc::clone(&self.env);
        let chain = Arc::clone(&self.chain);
        let artifact = env.artifact_of(&ctx, &contract)?;
        let options = Options::from(&ctx, options.0, "deploy")?;
        let deployer = match options.get("as")? {
            Some(account) => account_of(&ctx, &env, &*chain, &account)?,
            None => default_account(&env, &*chain).map_err(|e| throw(&ctx, e))?,
        };
        let args = match options.get("args")? {
            Some(value) => script_value(&ctx, value)?,
            None => RuntimeValue::Null,
        };
        let (witnesses, private_state) = options.witnesses(&ctx, &artifact)?;
        let (work_chain, work_artifact, work_deployer) = (Arc::clone(&chain), artifact.clone(), deployer.clone());
        let work = ferrijs::host::scoped(&ctx, async move {
            let id = work_chain
                .deploy(&work_artifact, args, witnesses, private_state, &work_deployer)
                .await?;
            let Holder::Contract(address) = work_chain.holder(id).await? else {
                return Err(anyhow!("a deployed contract holds as a contract"));
            };
            Ok((id, address))
        });
        super::promise(&ctx, work, move |ctx, (id, address): (ContractId, [u8; 32])| {
            let handle = Handle {
                chain,
                env,
                id,
                artifact,
                account: deployer,
                address,
            };
            Ok(contract_instance(ctx, handle)?.into_inner().into_value())
        })
    }

    /// Join the contract deployed at `address` as `contract` (a project
    /// contract's name or a loaded `Artifact`); `options` names its
    /// `witnesses` and their starting `privateState`.
    pub fn join<'js>(
        &self,
        #[expect(clippy::needless_pass_by_value, reason = "rquickjs hands a method its `Ctx` by value")]
        ctx: Ctx<'js>,
        #[expect(
            clippy::needless_pass_by_value,
            reason = "rquickjs extracts JS arguments by value; a `&T` parameter would mean a borrowed class instance"
        )]
        contract: Value<'js>,
        #[expect(
            clippy::needless_pass_by_value,
            reason = "rquickjs extracts JS arguments by value; a `&T` parameter would mean a borrowed class instance"
        )]
        address: String,
        options: Opt<Value<'js>>,
    ) -> rquickjs::Result<Promise<'js>> {
        let env = Arc::clone(&self.env);
        let chain = Arc::clone(&self.chain);
        let artifact = env.artifact_of(&ctx, &contract)?;
        let address = contract_address(&address).map_err(|e| throw(&ctx, e))?;
        let options = Options::from(&ctx, options.0, "join")?;
        let account = default_account(&env, &*chain).map_err(|e| throw(&ctx, e))?;
        let (witnesses, private_state) = options.witnesses(&ctx, &artifact)?;
        let (work_chain, work_artifact) = (Arc::clone(&chain), artifact.clone());
        let work = ferrijs::host::scoped(&ctx, async move {
            Ok(work_chain.join(&work_artifact, address, witnesses, private_state).await?)
        });
        super::promise(&ctx, work, move |ctx, id: ContractId| {
            let handle = Handle {
                chain,
                env,
                id,
                artifact,
                account,
                address,
            };
            Ok(contract_instance(ctx, handle)?.into_inner().into_value())
        })
    }

    /// Run `body`, every circuit call it makes on this chain landing
    /// together when it finishes (on a network, as one transaction), or
    /// none of them when it throws. Resolves to the transaction landed,
    /// or `undefined` on the simulator or when `body` made no call.
    pub fn batch<'js>(
        &self,
        #[expect(clippy::needless_pass_by_value, reason = "rquickjs hands a method its `Ctx` by value")]
        ctx: Ctx<'js>,
        body: Function<'js>,
    ) -> rquickjs::Result<Promise<'js>> {
        let chain = Arc::clone(&self.chain);
        let body = ferrijs::host::Callback::save(&ctx, body);
        let run_ctx = ctx.clone();
        let work = ferrijs::host::scoped(&ctx, async move {
            let batch = chain.begin_batch().await?;
            let ran = {
                let _open = OpenBatch::open(&run_ctx, &chain, batch.id());
                body.call_async(&run_ctx, ()).await
            };
            match ran {
                Ok(_) => Ok(chain.commit_batch(batch).await?),
                Err(error) => {
                    chain.abort_batch(batch).await?;
                    Err(anyhow!("the batch threw, so none of its calls landed: {}", thrown_message(&run_ctx, error)))
                },
            }
        });
        super::promise(&ctx, work, |ctx, submitted: Option<Submitted>| submitted_to_js(ctx, submitted.as_ref()))
    }

    /// Add `amount` of `token` (NIGHT by default) to an account's or a
    /// contract's balance.
    pub fn fund<'js>(
        &self,
        #[expect(clippy::needless_pass_by_value, reason = "rquickjs hands a method its `Ctx` by value")]
        ctx: Ctx<'js>,
        #[expect(
            clippy::needless_pass_by_value,
            reason = "rquickjs extracts JS arguments by value; a `&T` parameter would mean a borrowed class instance"
        )]
        who: Value<'js>,
        amount: Value<'js>,
        token: Opt<Value<'js>>,
    ) -> rquickjs::Result<Promise<'js>> {
        let holder = holder_of(&ctx, &who)?;
        let token = token_or_night(&ctx, token)?;
        let amount = match js_to_runtime(&ctx, amount).map_err(|e| throw(&ctx, e))? {
            RuntimeValue::Int(n) => {
                u128::try_from(n).map_err(|_| throw(&ctx, anyhow!("an amount is not negative")))?
            },
            other => return Err(throw(&ctx, anyhow!("an amount is a number or bigint, not {other}"))),
        };
        let chain = Arc::clone(&self.chain);
        let work = async move { Ok(chain.fund(holder, token, amount).await?) };
        super::promise(&ctx, work, |ctx, ()| Ok(Value::new_undefined(ctx.clone())))
    }

    /// An account's or a contract's balance of `token` (NIGHT by default).
    pub fn balance<'js>(
        &self,
        #[expect(clippy::needless_pass_by_value, reason = "rquickjs hands a method its `Ctx` by value")]
        ctx: Ctx<'js>,
        #[expect(
            clippy::needless_pass_by_value,
            reason = "rquickjs extracts JS arguments by value; a `&T` parameter would mean a borrowed class instance"
        )]
        who: Value<'js>,
        token: Opt<Value<'js>>,
    ) -> rquickjs::Result<Promise<'js>> {
        let holder = holder_of(&ctx, &who)?;
        let token = token_or_night(&ctx, token)?;
        let chain = Arc::clone(&self.chain);
        let work = async move { Ok(chain.balance(holder, token).await?) };
        super::promise(&ctx, work, |ctx, balance: u128| bigint(ctx, balance))
    }

    /// The unshielded token `contract` mints under `domainSep`.
    pub fn minted_token<'js>(
        &self,
        ctx: Ctx<'js>,
        #[expect(
            clippy::needless_pass_by_value,
            reason = "rquickjs extracts JS arguments by value; a `&T` parameter would mean a borrowed class instance"
        )]
        contract: Class<'js, ContractJs>,
        domain_sep: Value<'js>,
    ) -> rquickjs::Result<Promise<'js>> {
        if !Arc::ptr_eq(&self.chain, &contract.borrow().handle.chain) {
            return Err(throw(&ctx, anyhow!("that contract is deployed on another chain")));
        }
        contract.borrow().minted_token(ctx, domain_sep)
    }

    /// Block time, in seconds since the Unix epoch.
    pub fn now<'js>(
        &self,
        #[expect(clippy::needless_pass_by_value, reason = "rquickjs hands a method its `Ctx` by value")]
        ctx: Ctx<'js>,
    ) -> rquickjs::Result<Promise<'js>> {
        let chain = Arc::clone(&self.chain);
        let work = async move { Ok(chain.now().await?) };
        super::promise(&ctx, work, |ctx, now: u64| whole_number(ctx, now))
    }

    /// Move the clock `seconds` forward.
    pub fn advance<'js>(
        &self,
        #[expect(clippy::needless_pass_by_value, reason = "rquickjs hands a method its `Ctx` by value")]
        ctx: Ctx<'js>,
        seconds: f64,
    ) -> rquickjs::Result<Promise<'js>> {
        let seconds = non_negative(&ctx, seconds)?;
        let chain = Arc::clone(&self.chain);
        let work = async move { Ok(chain.advance(seconds).await?) };
        super::promise(&ctx, work, |ctx, ()| Ok(Value::new_undefined(ctx.clone())))
    }

    /// Save the chain's state; `revert` returns to it, as often as needed.
    pub fn snapshot<'js>(
        &self,
        #[expect(clippy::needless_pass_by_value, reason = "rquickjs hands a method its `Ctx` by value")]
        ctx: Ctx<'js>,
    ) -> rquickjs::Result<Promise<'js>> {
        let chain = Arc::clone(&self.chain);
        let work = async move { Ok(chain.snapshot().await?) };
        super::promise(&ctx, work, |ctx, snapshot: Snapshot| whole_number(ctx, snapshot.id()))
    }

    pub fn revert<'js>(
        &self,
        #[expect(clippy::needless_pass_by_value, reason = "rquickjs hands a method its `Ctx` by value")]
        ctx: Ctx<'js>,
        snapshot: f64,
    ) -> rquickjs::Result<Promise<'js>> {
        let id = non_negative(&ctx, snapshot)?;
        let chain = Arc::clone(&self.chain);
        let work = async move { Ok(chain.revert(Snapshot::from_id(id)).await?) };
        super::promise(&ctx, work, |ctx, ()| Ok(Value::new_undefined(ctx.clone())))
    }
}

/// What a `Contract` instance holds: its chain, which contract, and the
/// account its circuits are called as.
#[derive(Clone)]
struct Handle {
    chain: Arc<dyn ContractChain>,
    env: Arc<Environment>,
    id: ContractId,
    artifact: Artifact,
    account: Account,
    address: [u8; 32],
}

/// A deployed contract, calling its circuits as one account.
#[derive(Trace, JsLifetime)]
#[rquickjs::class(rename = "Contract")]
pub struct ContractJs {
    #[qjs(skip_trace)]
    handle: Handle,
}

#[rquickjs::methods(rename_all = "camelCase")]
impl ContractJs {
    /// A contract comes from `chain.deploy`, never `new`.
    #[qjs(constructor)]
    pub fn new(
        #[expect(clippy::needless_pass_by_value, reason = "rquickjs hands a constructor its `Ctx` by value")]
        ctx: Ctx<'_>,
    ) -> rquickjs::Result<Self> {
        Err(throw(&ctx, anyhow!("a Contract comes from chain.deploy(), not new Contract()")))
    }

    /// The contract's name in the project.
    #[qjs(get)]
    pub fn name(&self) -> String {
        self.handle.artifact.name().to_owned()
    }

    /// The account its circuits are called as.
    #[qjs(get)]
    pub fn account<'js>(
        &self,
        #[expect(clippy::needless_pass_by_value, reason = "rquickjs hands a method its `Ctx` by value")]
        ctx: Ctx<'js>,
    ) -> rquickjs::Result<Object<'js>> {
        account_object(&ctx, &self.handle.account, self.handle.account.name())
    }

    /// The same contract, called as `account`.
    #[qjs(rename = "as")]
    pub fn as_account<'js>(
        &self,
        #[expect(clippy::needless_pass_by_value, reason = "rquickjs hands a method its `Ctx` by value")]
        ctx: Ctx<'js>,
        #[expect(
            clippy::needless_pass_by_value,
            reason = "rquickjs extracts JS arguments by value; a `&T` parameter would mean a borrowed class instance"
        )]
        account: Value<'js>,
    ) -> rquickjs::Result<Class<'js, ContractJs>> {
        let account = account_of(&ctx, &self.handle.env, &*self.handle.chain, &account)?;
        contract_instance(
            &ctx,
            Handle {
                account,
                ..self.handle.clone()
            },
        )
    }

    /// Call `circuit`; resolves to its return value.
    pub fn call<'js>(
        &self,
        #[expect(clippy::needless_pass_by_value, reason = "rquickjs hands a method its `Ctx` by value")]
        ctx: Ctx<'js>,
        circuit: String,
        #[expect(
            clippy::needless_pass_by_value,
            reason = "rquickjs extracts JS arguments by value; a `&T` parameter would mean a borrowed class instance"
        )]
        args: Rest<Value<'js>>,
    ) -> rquickjs::Result<Promise<'js>> {
        transact(&ctx, &self.handle, circuit, &args.0, false)
    }

    /// Call `circuit`; resolves to the call's receipt.
    pub fn transact<'js>(
        &self,
        #[expect(clippy::needless_pass_by_value, reason = "rquickjs hands a method its `Ctx` by value")]
        ctx: Ctx<'js>,
        circuit: String,
        #[expect(
            clippy::needless_pass_by_value,
            reason = "rquickjs extracts JS arguments by value; a `&T` parameter would mean a borrowed class instance"
        )]
        args: Rest<Value<'js>>,
    ) -> rquickjs::Result<Promise<'js>> {
        transact(&ctx, &self.handle, circuit, &args.0, true)
    }

    /// Every ledger field, keyed by name.
    pub fn state<'js>(
        &self,
        #[expect(clippy::needless_pass_by_value, reason = "rquickjs hands a method its `Ctx` by value")]
        ctx: Ctx<'js>,
    ) -> rquickjs::Result<Promise<'js>> {
        let handle = self.handle.clone();
        let work = async move { Ok(handle.chain.ledger(handle.id).await?) };
        let artifact = self.handle.artifact.clone();
        super::promise(&ctx, work, move |ctx, value: RuntimeValue| ledger_object(ctx, &value, &artifact))
    }

    /// The private state its witnesses last left.
    pub fn private_state<'js>(
        &self,
        #[expect(clippy::needless_pass_by_value, reason = "rquickjs hands a method its `Ctx` by value")]
        ctx: Ctx<'js>,
    ) -> rquickjs::Result<Promise<'js>> {
        let handle = self.handle.clone();
        let work = async move { Ok(handle.chain.private_state(handle.id).await?) };
        super::promise(&ctx, work, |ctx, value: RuntimeValue| runtime_to_js(ctx, &value))
    }

    /// The contract's address, hex-encoded.
    pub fn address(&self) -> String {
        hex::encode(self.handle.address)
    }

    /// The `MerkleTreePath` to `leaf` in Merkle-tree field `field`, found
    /// by value or at `index`; `undefined` when the tree holds none.
    pub fn merkle_path<'js>(
        &self,
        #[expect(clippy::needless_pass_by_value, reason = "rquickjs hands a method its `Ctx` by value")]
        ctx: Ctx<'js>,
        field: String,
        leaf: Value<'js>,
        index: Opt<Value<'js>>,
    ) -> rquickjs::Result<Promise<'js>> {
        let leaf = js_to_runtime(&ctx, leaf).map_err(|e| throw(&ctx, e))?;
        let index = match index.0.filter(|v| !v.is_undefined() && !v.is_null()) {
            None => None,
            Some(value) => match js_to_runtime(&ctx, value).map_err(|e| throw(&ctx, e))? {
                RuntimeValue::Int(i) => {
                    Some(u64::try_from(i).map_err(|_| throw(&ctx, anyhow!("a leaf index is not negative")))?)
                },
                other => return Err(throw(&ctx, anyhow!("a leaf index is a whole number, not {other}"))),
            },
        };
        let handle = self.handle.clone();
        let work = async move { Ok(handle.chain.merkle_path(handle.id, &field, &leaf, index).await?) };
        super::promise(&ctx, work, |ctx, path: Option<RuntimeValue>| match path {
            Some(path) => runtime_to_js(ctx, &path),
            None => Ok(Value::new_undefined(ctx.clone())),
        })
    }

    /// The contract's public state as the ledger holds it, serialized.
    pub fn public_state<'js>(
        &self,
        #[expect(clippy::needless_pass_by_value, reason = "rquickjs hands a method its `Ctx` by value")]
        ctx: Ctx<'js>,
    ) -> rquickjs::Result<Promise<'js>> {
        let handle = self.handle.clone();
        let work = async move { Ok(handle.chain.public_state(handle.id).await?) };
        super::promise(&ctx, work, |ctx, bytes: Vec<u8>| {
            Ok(rquickjs::TypedArray::<u8>::new(ctx.clone(), bytes.as_slice())?.into_value())
        })
    }

    /// The unshielded token this contract mints under `domainSep`.
    pub fn minted_token<'js>(
        &self,
        #[expect(clippy::needless_pass_by_value, reason = "rquickjs hands a method its `Ctx` by value")]
        ctx: Ctx<'js>,
        domain_sep: Value<'js>,
    ) -> rquickjs::Result<Promise<'js>> {
        let domain_sep = match js_to_runtime(&ctx, domain_sep).map_err(|e| throw(&ctx, e))? {
            RuntimeValue::Bytes(b) => <[u8; 32]>::try_from(b.as_slice())
                .map_err(|_| throw(&ctx, anyhow!("a domain separator is 32 bytes, not {}", b.len())))?,
            other => {
                return Err(throw(&ctx, anyhow!("a domain separator is a 32-byte Uint8Array, not {other}")));
            },
        };
        let handle = self.handle.clone();
        let work = async move { Ok(handle.chain.minted_token(handle.id, domain_sep).await?) };
        super::promise(&ctx, work, |ctx, token: Token| {
            Ok(rquickjs::String::from_str(ctx.clone(), &token_to_js(token))?.into_value())
        })
    }
}

/// Names a circuit cannot take as a method, because the class has them.
const RESERVED: &[&str] = &[
    "name",
    "account",
    "as",
    "call",
    "transact",
    "state",
    "privateState",
    "address",
    "merklePath",
    "publicState",
    "mintedToken",
    "ledger",
    "tx",
    "circuitMaintenanceTx",
    "contractMaintenanceTx",
    "constructor",
];

/// A `Contract` instance with a method per circuit, each circuit's receipt
/// under `tx`, and each ledger field a reader under `ledger`.
fn contract_instance<'js>(
    ctx: &Ctx<'js>,
    #[expect(
        clippy::needless_pass_by_value,
        reason = "rquickjs extracts JS arguments by value; a `&T` parameter would mean a borrowed class instance"
    )]
    handle: Handle,
) -> rquickjs::Result<Class<'js, ContractJs>> {
    let instance = Class::instance(ctx.clone(), ContractJs { handle: handle.clone() })?;
    let ledger = Object::new(ctx.clone())?;
    for field in handle.artifact.ledger_fields() {
        let (h, name, storage) = (handle.clone(), field.name.clone(), field.storage.clone());
        let read = Function::new(ctx.clone(), move |ctx: Ctx<'js>| {
            read_field(&ctx, &h, name.clone(), storage.clone())
        })?;
        ledger.set(field.name.as_str(), read)?;
    }
    instance.set("ledger", ledger)?;
    let tx = Object::new(ctx.clone())?;
    for circuit in handle.artifact.circuits().iter().filter(|c| c.exported) {
        let (h, name) = (handle.clone(), circuit.name.clone());
        let receipt = Function::new(ctx.clone(), move |ctx: Ctx<'js>, args: Rest<Value<'js>>| {
            transact(&ctx, &h, name.clone(), &args.0, true)
        })?;
        tx.set(circuit.name.as_str(), receipt)?;
        if !RESERVED.contains(&circuit.name.as_str()) {
            let (h, name) = (handle.clone(), circuit.name.clone());
            let method = Function::new(ctx.clone(), move |ctx: Ctx<'js>, args: Rest<Value<'js>>| {
                transact(&ctx, &h, name.clone(), &args.0, false)
            })?;
            instance.set(circuit.name.as_str(), method)?;
        }
    }
    instance.set("tx", tx)?;
    instance.set("circuitMaintenanceTx", circuit_maintenance(ctx, &handle)?)?;
    let contract_maintenance = Object::new(ctx.clone())?;
    let h = handle.clone();
    contract_maintenance.set(
        "replaceAuthority",
        Function::new(ctx.clone(), move |ctx: Ctx<'js>, key: Value<'js>| -> rquickjs::Result<Promise<'js>> {
            let key: [u8; 32] = super::prove::value_to_bytes(&ctx, &key)?
                .try_into()
                .map_err(|bytes: Vec<u8>| throw(&ctx, anyhow!("a signing key is 32 bytes, not {}", bytes.len())))?;
            let h = h.clone();
            let work = async move { Ok(h.chain.replace_authority(h.id, key).await?) };
            super::promise(&ctx, work, |ctx, submitted: Option<Submitted>| submitted_to_js(ctx, submitted.as_ref()))
        })?,
    )?;
    instance.set("contractMaintenanceTx", contract_maintenance)?;
    Ok(instance)
}

/// `{ [circuit]: { removeVerifierKey(), insertVerifierKey(key) } }` for
/// each provable circuit.
fn circuit_maintenance<'js>(ctx: &Ctx<'js>, handle: &Handle) -> rquickjs::Result<Object<'js>> {
    let all = Object::new(ctx.clone())?;
    for circuit in handle.artifact.circuits().iter().filter(|c| c.exported && c.proof) {
        let ops = Object::new(ctx.clone())?;
        let (h, name) = (handle.clone(), circuit.name.clone());
        ops.set(
            "removeVerifierKey",
            Function::new(ctx.clone(), move |ctx: Ctx<'js>| -> rquickjs::Result<Promise<'js>> {
                let (h, name) = (h.clone(), name.clone());
                let work = async move { Ok(h.chain.remove_verifier_key(h.id, &name).await?) };
                super::promise(&ctx, work, |ctx, submitted: Option<Submitted>| {
                    submitted_to_js(ctx, submitted.as_ref())
                })
            })?,
        )?;
        let (h, name) = (handle.clone(), circuit.name.clone());
        ops.set(
            "insertVerifierKey",
            Function::new(ctx.clone(), move |ctx: Ctx<'js>, key: Value<'js>| -> rquickjs::Result<Promise<'js>> {
                let key = super::prove::value_to_bytes(&ctx, &key)?;
                let (h, name) = (h.clone(), name.clone());
                let work = async move { Ok(h.chain.insert_verifier_key(h.id, &name, &key).await?) };
                super::promise(&ctx, work, |ctx, submitted: Option<Submitted>| {
                    submitted_to_js(ctx, submitted.as_ref())
                })
            })?,
        )?;
        all.set(circuit.name.as_str(), ops)?;
    }
    Ok(all)
}

/// `{ txHash, blockHeight }` for a landed transaction; `undefined` where
/// none was submitted.
fn submitted_to_js<'js>(ctx: &Ctx<'js>, submitted: Option<&Submitted>) -> rquickjs::Result<Value<'js>> {
    let Some(submitted) = submitted else {
        return Ok(Value::new_undefined(ctx.clone()));
    };
    let obj = Object::new(ctx.clone())?;
    obj.set("txHash", submitted.tx_hash.as_str())?;
    obj.set("blockHeight", whole_number(ctx, submitted.block_height)?)?;
    Ok(obj.into_value())
}

/// The batches open in the realm, by the chain they batch: realm state
/// rather than a task-local, since a batch body's calls are futures of
/// their own on the event loop and only the realm is common to them.
#[derive(Default)]
struct OpenBatches(Vec<(usize, u64)>);

fn chain_key(chain: &Arc<dyn ContractChain>) -> usize {
    Arc::as_ptr(chain).cast::<()>() as usize
}

/// The batch open on `chain` when a script makes a call, if any.
fn open_batch(ctx: &Ctx<'_>, chain: &Arc<dyn ContractChain>) -> Option<u64> {
    let key = chain_key(chain);
    ferrijs::host::with(ctx, |open: &mut OpenBatches| {
        open.0.iter().rev().find(|(chain, _)| *chain == key).map(|(_, batch)| *batch)
    })
    .flatten()
}

/// Keeps a batch open for as long as it lives.
struct OpenBatch<'js> {
    ctx: Ctx<'js>,
    entry: (usize, u64),
}

impl<'js> OpenBatch<'js> {
    fn open(ctx: &Ctx<'js>, chain: &Arc<dyn ContractChain>, batch: u64) -> Self {
        let entry = (chain_key(chain), batch);
        ferrijs::host::with_or_default(ctx, |open: &mut OpenBatches| open.0.push(entry));
        Self { ctx: ctx.clone(), entry }
    }
}

impl Drop for OpenBatch<'_> {
    fn drop(&mut self) {
        // Two batches awaited together close in either order, so this
        // removes its own entry rather than the last.
        ferrijs::host::with(&self.ctx, |open: &mut OpenBatches| {
            if let Some(at) = open.0.iter().rposition(|entry| *entry == self.entry) {
                open.0.remove(at);
            }
        });
    }
}

/// What a script function threw, as text.
fn thrown_message(ctx: &Ctx<'_>, error: rquickjs::Error) -> String {
    use ferrijs::JsResultExt as _;
    Err::<(), _>(error).or_script_error(ctx).err().map_or_else(String::new, |e| e.message)
}

/// A compiled contract: loaded from its output with `load(path)`, or a
/// project contract by name. Deploy or join it on any chain.
#[derive(Trace, JsLifetime)]
#[rquickjs::class(rename = "Artifact")]
pub struct ArtifactJs {
    #[qjs(skip_trace)]
    artifact: Artifact,
}

impl ArtifactJs {
    pub(crate) fn new(artifact: Artifact) -> Self {
        Self { artifact }
    }
}

#[rquickjs::methods(rename_all = "camelCase")]
impl ArtifactJs {
    /// An artifact comes from `load`, never `new`.
    #[qjs(constructor)]
    pub fn construct(
        #[expect(clippy::needless_pass_by_value, reason = "rquickjs hands a constructor its `Ctx` by value")]
        ctx: Ctx<'_>,
    ) -> rquickjs::Result<Self> {
        Err(throw(&ctx, anyhow!("an Artifact comes from load(path), not new Artifact()")))
    }

    #[qjs(get)]
    pub fn name(&self) -> String {
        self.artifact.name().to_owned()
    }

    /// The directory its IR and keys were loaded from.
    #[qjs(get)]
    pub fn contract_dir(&self) -> String {
        self.artifact.dir().display().to_string()
    }

    /// The exported circuits.
    #[qjs(get)]
    pub fn circuits(&self) -> Vec<String> {
        self.artifact.circuits().iter().filter(|c| c.exported).map(|c| c.name.clone()).collect()
    }

    /// The ledger fields.
    #[qjs(get)]
    pub fn ledger(&self) -> Vec<String> {
        self.artifact.ledger_fields().iter().map(|f| f.name.clone()).collect()
    }

    /// The witnesses its circuits call.
    #[qjs(get)]
    pub fn witnesses(&self) -> Vec<String> {
        self.artifact.witnesses().iter().map(|w| w.name.clone()).collect()
    }
}

/// A deploy's or a join's options object, read a key at a time.
struct Options<'js>(Option<Object<'js>>);

impl<'js> Options<'js> {
    fn from(ctx: &Ctx<'js>, value: Option<Value<'js>>, what: &str) -> rquickjs::Result<Self> {
        match value.filter(|v| !v.is_undefined() && !v.is_null()) {
            None => Ok(Self(None)),
            Some(value) => value
                .into_object()
                .map(|obj| Self(Some(obj)))
                .ok_or_else(|| throw(ctx, anyhow!("{what} options are an object"))),
        }
    }

    fn get(&self, key: &str) -> rquickjs::Result<Option<Value<'js>>> {
        match &self.0 {
            Some(obj) => obj.get::<_, Option<Value<'js>>>(key).map(|v| v.filter(|v| !v.is_undefined())),
            None => Ok(None),
        }
    }

    /// The `witnesses` and their starting `privateState`.
    fn witnesses(
        &self,
        ctx: &Ctx<'js>,
        artifact: &Artifact,
    ) -> rquickjs::Result<(Arc<dyn Witnesses>, RuntimeValue)> {
        let witnesses = witnesses_from(ctx, self.get("witnesses")?, artifact)?;
        let private_state = match self.get("privateState")? {
            Some(value) => js_to_runtime(ctx, value).map_err(|e| throw(ctx, e))?,
            None => RuntimeValue::Null,
        };
        Ok((witnesses, private_state))
    }
}

/// Who acts when a script names no one: where one wallet signs, that
/// wallet; on the simulator, `alice`.
fn default_account(env: &Environment, chain: &dyn ContractChain) -> anyhow::Result<Account> {
    match chain.signer() {
        Some(signer) => Ok(signer.clone()),
        None => env.account("alice"),
    }
}

/// A contract address from hex, with or without `0x`.
fn contract_address(text: &str) -> anyhow::Result<[u8; 32]> {
    let trimmed = text.strip_prefix("0x").unwrap_or(text);
    let bytes = hex::decode(trimmed).map_err(|e| anyhow!("`{text}` is not a hex address: {e}"))?;
    <[u8; 32]>::try_from(bytes.as_slice()).map_err(|_| anyhow!("an address is 32 bytes, not {}", bytes.len()))
}

fn read_field<'js>(
    ctx: &Ctx<'js>,
    handle: &Handle,
    field: String,
    storage: Storage,
) -> rquickjs::Result<Promise<'js>> {
    let handle = handle.clone();
    let work = async move { Ok(handle.chain.read(handle.id, &field).await?) };
    super::promise(ctx, work, move |ctx, value: RuntimeValue| ledger_to_js(ctx, &value, &storage))
}

/// Call `circuit` with `args` as the handle's account: its value, or with
/// `receipt` the whole receipt. A failed `assert` rejects with an `Error`
/// carrying `reason`, `contract` and `circuit`.
fn transact<'js>(
    ctx: &Ctx<'js>,
    handle: &Handle,
    circuit: String,
    args: &[Value<'js>],
    receipt: bool,
) -> rquickjs::Result<Promise<'js>> {
    let result_type = handle.artifact.circuit(&circuit).map(|c| c.result_type.clone());
    let args = circuit_args(ctx, args)?;
    let batch = open_batch(ctx, &handle.chain);
    let handle = handle.clone();
    let work = ferrijs::host::scoped(ctx, async move {
        let result_type = result_type?;
        let called = match batch {
            Some(batch) => {
                let batch = Batch::from_id(batch);
                handle.chain.call_in(&batch, handle.id, &circuit, args, &handle.account).await
            },
            None => handle.chain.call(handle.id, &circuit, args, &handle.account).await,
        };
        match called {
            Ok(outcome) => Ok(Ok((outcome, result_type))),
            Err(moonproof_testkit::Error::Reverted { contract, circuit, reason }) => {
                Ok(Err(Revert { contract, circuit, reason }))
            },
            Err(other) => Err(other.into()),
        }
    });
    super::promise(ctx, work, move |ctx, called: Result<(CallOutcome, TypeDescriptor), Revert>| match called {
        Ok((outcome, ty)) if receipt => receipt_to_js(ctx, &outcome, &ty),
        Ok((outcome, ty)) => typed_to_js(ctx, &outcome.result, &ty),
        Err(revert) => Err(revert.throw(ctx)),
    })
}

/// A circuit's positional arguments as the executor takes them: nothing,
/// the one value, or the list.
fn circuit_args<'js>(
    ctx: &Ctx<'js>,
    args: &[Value<'js>],
) -> rquickjs::Result<RuntimeValue> {
    let mut values = args
        .iter()
        .map(|arg| script_value(ctx, arg.clone()))
        .collect::<rquickjs::Result<Vec<_>>>()?;
    Ok(match values.len() {
        0 => RuntimeValue::Null,
        1 => values.pop().unwrap_or(RuntimeValue::Null),
        _ => RuntimeValue::Array(values),
    })
}

/// A script's value for a contract: a deployed `Contract` passed where a
/// contract type is taken becomes the `{ bytes }` reference that type is.
fn script_value<'js>(
    ctx: &Ctx<'js>,
    value: Value<'js>,
) -> rquickjs::Result<RuntimeValue> {
    if let Ok(contract) = Class::<ContractJs>::from_value(&value) {
        let bytes = RuntimeValue::Bytes(contract.borrow().handle.address.to_vec());
        return Ok(RuntimeValue::Object([("bytes".to_owned(), bytes)].into_iter().collect()));
    }
    if let Some(array) = value.as_array() {
        let items = array
            .iter::<Value<'js>>()
            .map(|item| script_value(ctx, item?))
            .collect::<rquickjs::Result<Vec<_>>>()?;
        return Ok(RuntimeValue::Array(items));
    }
    js_to_runtime(ctx, value).map_err(|e| throw(ctx, e))
}

/// Where a balance is held: a deployed `Contract`, or an account.
fn holder_of<'js>(
    ctx: &Ctx<'js>,
    who: &Value<'js>,
) -> rquickjs::Result<Holder> {
    if let Ok(contract) = Class::<ContractJs>::from_value(who) {
        return Ok(Holder::Contract(contract.borrow().handle.address));
    }
    let address = who
        .as_object()
        .and_then(|o| o.get::<_, Option<String>>("userAddress").ok().flatten())
        .ok_or_else(|| throw(ctx, anyhow!("a balance belongs to an account or a deployed contract")))?;
    holder_from("user", &address).map_err(|e| throw(ctx, e))
}

fn token_or_night<'js>(
    ctx: &Ctx<'js>,
    token: Opt<Value<'js>>,
) -> rquickjs::Result<Token> {
    match token.0.filter(|v| !v.is_undefined()) {
        Some(token) => token_from(ctx, &token).map_err(|e| throw(ctx, e)),
        None => Ok(Token::NIGHT),
    }
}

/// The account `name` is on `chain`: where one wallet signs, that wallet
/// under any name the project maps to it; otherwise the project's account
/// of that name.
fn named_account(env: &Environment, chain: &dyn ContractChain, name: &str) -> anyhow::Result<Account> {
    let Some(signer) = chain.signer() else {
        return env.account(name);
    };
    if name == signer.name() || env.account_wallet(name).as_deref() == Some(signer.name()) {
        return Ok(signer.clone());
    }
    Err(anyhow!(
        "on {}, calls are signed by wallet \"{}\"; account \"{name}\" is not mapped to it \
         (set [dev.accounts.{name}] wallet = \"{}\" in moonproof.toml)",
        chain.kind(),
        signer.name(),
        signer.name()
    ))
}

/// The account a script value names: an account object, by its `name`.
fn account_of<'js>(
    ctx: &Ctx<'js>,
    env: &Environment,
    chain: &dyn ContractChain,
    value: &Value<'js>,
) -> rquickjs::Result<Account> {
    let name = value
        .as_object()
        .and_then(|o| o.get::<_, Option<String>>("name").ok().flatten())
        .ok_or_else(|| {
            throw(
                ctx,
                anyhow!("an account is an object with a `name`, as `chain.account(name)` answers"),
            )
        })?;
    named_account(env, chain, &name).map_err(|e| throw(ctx, e))
}

/// `{ name, address, coinPublicKey, userAddress }` for `account`, under
/// `name`.
fn account_object<'js>(
    ctx: &Ctx<'js>,
    account: &Account,
    name: &str,
) -> rquickjs::Result<Object<'js>> {
    let obj = Object::new(ctx.clone())?;
    obj.set("name", name)?;
    obj.set("address", account.address())?;
    obj.set("coinPublicKey", hex::encode(account.coin_public_key().0))?;
    obj.set("userAddress", hex::encode(account.user_address()))?;
    Ok(obj)
}

/// The witnesses a `{ witnesses: { name: fn } }` option names, or none;
/// each is called as `(privateState, ...args)`, its arguments shaped by
/// the types `artifact` declares.
fn witnesses_from<'js>(
    ctx: &Ctx<'js>,
    value: Option<Value<'js>>,
    artifact: &Artifact,
) -> rquickjs::Result<Arc<dyn Witnesses>> {
    let Some(value) = value.filter(|v| !v.is_null()) else {
        return Ok(Arc::new(NoWitnesses));
    };
    let table = value
        .into_object()
        .ok_or_else(|| throw(ctx, anyhow!("`witnesses` must be an object of `{{name: function}}`")))?;
    Ok(match collect_js_witnesses(ctx, Some(table))? {
        Some(map) => {
            let arguments = artifact
                .witnesses()
                .iter()
                .map(|w| (w.name.clone(), w.arguments.iter().map(|a| a.arg_type.clone()).collect()))
                .collect();
            Arc::new(JsWitnesses::new(map).with_argument_types(arguments))
        },
        None => Arc::new(NoWitnesses),
    })
}

/// Every ledger field, each shaped by its declared storage.
fn ledger_object<'js>(
    ctx: &Ctx<'js>,
    value: &RuntimeValue,
    artifact: &Artifact,
) -> rquickjs::Result<Value<'js>> {
    let RuntimeValue::Object(fields) = value else {
        return runtime_to_js(ctx, value);
    };
    let obj = Object::new(ctx.clone())?;
    for field in artifact.ledger_fields() {
        if let Some(found) = fields.get(&field.name) {
            obj.set(field.name.as_str(), ledger_to_js(ctx, found, &field.storage)?)?;
        }
    }
    Ok(obj.into_value())
}

/// A call whose circuit's `assert` did not hold.
struct Revert {
    contract: String,
    circuit: String,
    reason: String,
}

impl Revert {
    /// Throw it as an `Error` carrying `contract`, `circuit` and `reason`,
    /// so a test matches the assertion's own message.
    fn throw(
        &self,
        ctx: &Ctx<'_>,
    ) -> rquickjs::Error {
        let message = format!("{}.{} reverted: {}", self.contract, self.circuit, self.reason);
        let thrown = ferrijs::value::throw_error(ctx, "Error", None, &message);
        let error = ctx.catch();
        if let Some(obj) = error.as_object() {
            let annotate = || -> rquickjs::Result<()> {
                obj.set("contract", self.contract.as_str())?;
                obj.set("circuit", self.circuit.as_str())?;
                obj.set("reason", self.reason.as_str())
            };
            if annotate().is_ok() {
                return ctx.throw(error);
            }
        }
        thrown
    }
}

/// A whole number for JS: exact up to 2^53, past which it cannot be one.
fn whole_number<'js>(
    ctx: &Ctx<'js>,
    n: u64,
) -> rquickjs::Result<Value<'js>> {
    let high = u32::try_from(n >> 32)
        .ok()
        .filter(|high| *high < (1 << 21))
        .ok_or_else(|| throw(ctx, anyhow!("{n} is past what a JS number holds exactly")))?;
    let low = u32::try_from(n & 0xffff_ffff).unwrap_or(0);
    Ok(Value::new_number(ctx.clone(), f64::from(high) * 4_294_967_296.0 + f64::from(low)))
}

/// A whole, non-negative number from JS.
fn non_negative(
    ctx: &Ctx<'_>,
    n: f64,
) -> rquickjs::Result<u64> {
    if !(n >= 0.0 && n.fract() == 0.0 && n <= 9_007_199_254_740_991.0) {
        return Err(throw(ctx, anyhow!("{n} is not a whole, non-negative number")));
    }
    format!("{n}")
        .parse::<u64>()
        .map_err(|e| throw(ctx, anyhow!("{n}: {e}")))
}
