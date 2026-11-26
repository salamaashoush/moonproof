//! `__moonproofTesting`: the contract environment of `moonproof-testkit`,
//! for the `moonproof/test` module to build its fixtures on.
//!
//! `simulator()` answers a chain object whose methods take and return
//! plain values (contract and account names, circuit arguments, ledger
//! values); the `moonproof/test` module wraps them in the typed contract
//! handles a test sees. Native closures here capture only Rust handles,
//! never a JS value, so the collector sees every reference it must.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};

use anyhow::anyhow;
use ferrijs::rquickjs::function::Opt;
use ferrijs::rquickjs::{self, Ctx, Function, Object, Promise, Value};
use ferrijs::Extension;
use moonproof_runtime::witnesses::Witnesses;
use moonproof_runtime_ir::ir::{Storage, TypeDescriptor};
use moonproof_runtime_ir::RuntimeValue;
use moonproof_testkit::{Account, Artifact, CallOutcome, Chain, ContractChain, ContractId, NetworkChain, Snapshot};

use super::json_bridge::{js_to_runtime, ledger_to_js, runtime_to_js};
use super::throw;
use crate::witnesses::{collect_js_witnesses, JsWitnesses};
use moonproof_runtime::NoWitnesses;

/// The project a test realm runs in: where its contracts are found and
/// which accounts it declares.
pub struct TestProject {
    pub root: PathBuf,
    pub config: moonproof_config::Config,
    /// Where every simulator of the run counts its circuit calls, when the
    /// run reports coverage.
    pub coverage: Option<Arc<moonproof_testkit::Coverage>>,
}

/// The `simulator()` API every realm with this extension gets.
const SIMULATOR: &str = include_str!("../sim.js");

/// Where a realm's project comes from: handed in, or found from the
/// working directory the first time a contract or account is asked for.
enum ProjectSource {
    Given(Arc<TestProject>),
    WorkingDirectory(OnceLock<Result<Arc<TestProject>, String>>),
}

/// What one realm's chains share: the project, and the artifacts loaded
/// from it so far.
struct Environment {
    project: ProjectSource,
    artifacts: Mutex<HashMap<String, Artifact>>,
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
}

/// The project whose `moonproof.toml` the working directory is in.
fn project_from_working_directory() -> anyhow::Result<TestProject> {
    let resolved = moonproof_config::resolver::resolve()?;
    let root = resolved
        .project_path
        .as_deref()
        .and_then(std::path::Path::parent)
        .ok_or_else(|| anyhow!("simulator() deploys a project's contracts, and no moonproof.toml was found here or above"))?
        .to_path_buf();
    Ok(TestProject {
        root,
        config: resolved.merged,
        coverage: None,
    })
}

/// The testing surface as a realm extension.
pub struct TestingExtension {
    environment: Arc<Environment>,
}

impl TestingExtension {
    /// The testing surface for `project`.
    #[must_use]
    pub fn new(project: Arc<TestProject>) -> Self {
        Self::with(ProjectSource::Given(project))
    }

    /// The testing surface for the project the working directory is in,
    /// found when a script first deploys or names an account.
    #[must_use]
    pub fn from_working_directory() -> Self {
        Self::with(ProjectSource::WorkingDirectory(OnceLock::new()))
    }

    fn with(project: ProjectSource) -> Self {
        Self {
            environment: Arc::new(Environment {
                project,
                artifacts: Mutex::new(HashMap::new()),
            }),
        }
    }
}

impl Extension for TestingExtension {
    fn name(&self) -> &'static str {
        "moonproof-testing"
    }

    fn install<'js>(&self, ctx: &Ctx<'js>) -> rquickjs::Result<()> {
        let testing = Object::new(ctx.clone())?;
        let environment_for_connect = Arc::clone(&self.environment);
        let environment = Arc::clone(&self.environment);
        testing.set(
            "simulator",
            Function::new(ctx.clone(), move |ctx: Ctx<'js>| {
                let mut chain = Chain::simulator();
                if let Some(coverage) = environment.project().ok().and_then(|p| p.coverage.clone()) {
                    chain = chain.with_coverage(coverage);
                }
                let chain: Arc<dyn ContractChain> = Arc::new(chain);
                chain_object(&ctx, Arc::clone(&environment), &chain)
            })?,
        )?;
        testing.set(
            "connect",
            Function::new(
                ctx.clone(),
                move |ctx: Ctx<'js>, network: Opt<String>, wallet: Opt<String>| -> rquickjs::Result<Promise<'js>> {
                    let wallet = match wallet.0 {
                        Some(name) => name,
                        None => super::session(&ctx)?.wallet_name().map_err(|e| throw(&ctx, e))?,
                    };
                    let network = moonproof_session::signer::Signer::resolve_network(network.0.as_deref())
                        .map_err(|e| throw(&ctx, e))?;
                    let work = async move {
                        let signer = moonproof_session::signer::Signer::connect(network, &wallet).await?;
                        Ok(NetworkChain::new(Arc::new(signer)))
                    };
                    let environment = Arc::clone(&environment_for_connect);
                    super::promise(&ctx, work, move |ctx, chain: NetworkChain| {
                        let chain: Arc<dyn ContractChain> = Arc::new(chain);
                        Ok(chain_object(ctx, environment, &chain)?.into_value())
                    })
                },
            )?,
        )?;
        let environment = Arc::clone(&self.environment);
        testing.set(
            "account",
            Function::new(ctx.clone(), move |ctx: Ctx<'js>, name: String| {
                let account = environment.account(&name).map_err(|e| throw(&ctx, e))?;
                account_object(&ctx, &account)
            })?,
        )?;
        let environment = Arc::clone(&self.environment);
        testing.set(
            "accountWallet",
            Function::new(ctx.clone(), move |name: String| -> Option<String> {
                let project = environment.project().ok()?;
                project.config.dev.as_ref()?.accounts.get(&name)?.wallet.clone()
            })?,
        )?;
        let environment = Arc::clone(&self.environment);
        testing.set(
            "contract",
            Function::new(ctx.clone(), move |ctx: Ctx<'js>, name: String| {
                let artifact = environment.artifact(&name).map_err(|e| throw(&ctx, e))?;
                artifact_object(&ctx, &artifact)
            })?,
        )?;
        ctx.globals().set("__moonproofTesting", testing)?;
        ctx.eval::<(), _>(SIMULATOR)
    }
}

/// The account `name` acts as on `chain`: where one wallet signs, that
/// wallet (the script layer checked the name maps to it); otherwise the
/// project's account of that name.
fn signing_account(env: &Environment, chain: &dyn ContractChain, name: &str) -> anyhow::Result<Account> {
    match chain.signer() {
        Some(signer) => Ok(signer.clone()),
        None => env.account(name),
    }
}

/// `{ name, address, coinPublicKey }` for an account.
fn account_object<'js>(ctx: &Ctx<'js>, account: &Account) -> rquickjs::Result<Object<'js>> {
    let obj = Object::new(ctx.clone())?;
    obj.set("name", account.name())?;
    obj.set("address", account.address())?;
    obj.set("coinPublicKey", hex_of(&account.coin_public_key().0))?;
    obj.set("userAddress", hex_of(&account.user_address()))?;
    Ok(obj)
}

/// `{ name, circuits, fields }` for a contract artifact.
fn artifact_object<'js>(ctx: &Ctx<'js>, artifact: &Artifact) -> rquickjs::Result<Object<'js>> {
    let obj = Object::new(ctx.clone())?;
    obj.set("name", artifact.name())?;
    obj.set("dir", artifact.dir().display().to_string())?;
    let circuits: Vec<String> = artifact.circuits().iter().filter(|c| c.exported).map(|c| c.name.clone()).collect();
    obj.set("circuits", circuits)?;
    let fields: Vec<String> = artifact.ledger_fields().iter().map(|f| f.name.clone()).collect();
    obj.set("fields", fields)?;
    Ok(obj)
}

fn hex_of(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    bytes.iter().fold(String::with_capacity(bytes.len() * 2), |mut out, b| {
        let _ = write!(out, "{b:02x}");
        out
    })
}

/// The witnesses a `{ witnesses: { name: fn } }` option names, or none;
/// each is handed its arguments shaped by the types `artifact` declares.
fn witnesses_from<'js>(ctx: &Ctx<'js>, value: Opt<Value<'js>>, artifact: &Artifact) -> rquickjs::Result<Arc<dyn Witnesses>> {
    let table = match value.0 {
        Some(v) if !v.is_undefined() && !v.is_null() => v
            .into_object()
            .ok_or_else(|| throw(ctx, anyhow!("`witnesses` must be an object of `{{name: function}}`")))?,
        _ => return Ok(Arc::new(NoWitnesses)),
    };
    Ok(match collect_js_witnesses(ctx, Some(table))? {
        Some(map) => {
            let arguments = artifact
                .witnesses()
                .iter()
                .map(|w| (w.name.clone(), w.arguments.iter().map(|a| a.arg_type.clone()).collect()))
                .collect();
            Arc::new(JsWitnesses::new(map).with_argument_types(arguments))
        }
        None => Arc::new(NoWitnesses),
    })
}

fn value_or_null<'js>(ctx: &Ctx<'js>, value: Opt<Value<'js>>) -> rquickjs::Result<RuntimeValue> {
    match value.0 {
        Some(v) => js_to_runtime(ctx, v).map_err(|e| throw(ctx, e)),
        None => Ok(RuntimeValue::Null),
    }
}

/// A chain as a JS object of methods, each answering a promise.
fn chain_object<'js>(ctx: &Ctx<'js>, environment: Arc<Environment>, chain: &Arc<dyn ContractChain>) -> rquickjs::Result<Object<'js>> {
    let obj = Object::new(ctx.clone())?;
    install_deploy(ctx, &obj, Arc::clone(&environment), Arc::clone(chain))?;
    install_call(ctx, &obj, environment, Arc::clone(chain))?;
    install_reads(ctx, &obj, chain)?;
    install_time(ctx, &obj, chain)?;
    install_balances(ctx, &obj, chain)?;
    install_merkle(ctx, &obj, chain)?;
    obj.set("kind", chain.kind())?;
    if let Some(signer) = chain.signer() {
        obj.set("signer", account_object(ctx, signer)?)?;
    }
    Ok(obj)
}

/// `deploy(contract, args, witnesses, privateState, deployer)` answers the
/// contract's id.
fn install_deploy<'js>(ctx: &Ctx<'js>, obj: &Object<'js>, env: Arc<Environment>, chain: Arc<dyn ContractChain>) -> rquickjs::Result<()> {
    obj.set(
        "deploy",
        Function::new(
            ctx.clone(),
            move |ctx: Ctx<'js>,
                  contract: String,
                  args: Opt<Value<'js>>,
                  witnesses: Opt<Value<'js>>,
                  private_state: Opt<Value<'js>>,
                  deployer: String|
                  -> rquickjs::Result<Promise<'js>> {
                let args = value_or_null(&ctx, args)?;
                let artifact = env.artifact(&contract).map_err(|e| throw(&ctx, e))?;
                let witnesses = witnesses_from(&ctx, witnesses, &artifact)?;
                let private_state = value_or_null(&ctx, private_state)?;
                let (env, chain) = (Arc::clone(&env), Arc::clone(&chain));
                let work = ferrijs::host::scoped(&ctx, async move {
                    let deployer = signing_account(&env, &*chain, &deployer)?;
                    Ok(chain.deploy(&artifact, args, witnesses, private_state, &deployer).await?)
                });
                super::promise(&ctx, work, |ctx, id: ContractId| contract_id_to_js(ctx, id))
            },
        )?,
    )
}

/// `call(id, circuit, args, caller)` answers the circuit's return value.
fn install_call<'js>(ctx: &Ctx<'js>, obj: &Object<'js>, env: Arc<Environment>, chain: Arc<dyn ContractChain>) -> rquickjs::Result<()> {
    obj.set(
        "call",
        Function::new(
            ctx.clone(),
            move |ctx: Ctx<'js>, id: u32, circuit: String, args: Opt<Value<'js>>, caller: String| -> rquickjs::Result<Promise<'js>> {
                let args = value_or_null(&ctx, args)?;
                let (env, chain) = (Arc::clone(&env), Arc::clone(&chain));
                let work = ferrijs::host::scoped(&ctx, async move {
                    let caller = signing_account(&env, &*chain, &caller)?;
                    let id = contract_id(id);
                    let outcome = match chain.call(id, &circuit, args, &caller).await {
                        Ok(outcome) => outcome,
                        Err(moonproof_testkit::Error::Reverted { contract, circuit, reason }) => {
                            return Ok(Err(Revert { contract, circuit, reason }));
                        },
                        Err(other) => return Err(other.into()),
                    };
                    let artifact = chain.artifact(id).await?;
                    Ok(Ok((outcome, artifact.circuit(&circuit)?.result_type.clone())))
                });
                super::promise(&ctx, work, |ctx, called: Result<(CallOutcome, TypeDescriptor), Revert>| match called {
                    Ok((outcome, ty)) => super::receipt::receipt_to_js(ctx, &outcome, &ty),
                    Err(revert) => Err(revert.throw(ctx)),
                })
            },
        )?,
    )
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
    fn throw(&self, ctx: &Ctx<'_>) -> rquickjs::Error {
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

/// `read(id, field)`, `ledger(id)`, `privateState(id)` and `address(id)`.
fn install_reads<'js>(ctx: &Ctx<'js>, obj: &Object<'js>, chain: &Arc<dyn ContractChain>) -> rquickjs::Result<()> {
    let ch = Arc::clone(chain);
    obj.set(
        "read",
        Function::new(ctx.clone(), move |ctx: Ctx<'js>, id: u32, field: String| -> rquickjs::Result<Promise<'js>> {
            let ch = Arc::clone(&ch);
            let work = async move {
                let id = contract_id(id);
                let value = ch.read(id, &field).await?;
                Ok((value, ch.artifact(id).await?.ledger_field(&field)?.storage.clone()))
            };
            super::promise(&ctx, work, |ctx, (value, storage): (RuntimeValue, Storage)| ledger_to_js(ctx, &value, &storage))
        })?,
    )?;
    let ch = Arc::clone(chain);
    obj.set(
        "ledger",
        Function::new(ctx.clone(), move |ctx: Ctx<'js>, id: u32| -> rquickjs::Result<Promise<'js>> {
            let ch = Arc::clone(&ch);
            let work = async move {
                let id = contract_id(id);
                let value = ch.ledger(id).await?;
                Ok((value, ch.artifact(id).await?))
            };
            super::promise(&ctx, work, |ctx, (value, artifact): (RuntimeValue, Artifact)| {
                ledger_object(ctx, &value, &artifact)
            })
        })?,
    )?;
    let ch = Arc::clone(chain);
    obj.set(
        "privateState",
        Function::new(ctx.clone(), move |ctx: Ctx<'js>, id: u32| -> rquickjs::Result<Promise<'js>> {
            let ch = Arc::clone(&ch);
            let work = async move { Ok(ch.private_state(contract_id(id)).await?) };
            super::promise(&ctx, work, |ctx, value: RuntimeValue| runtime_to_js(ctx, &value))
        })?,
    )?;
    let ch = Arc::clone(chain);
    obj.set(
        "publicState",
        Function::new(ctx.clone(), move |ctx: Ctx<'js>, id: u32| -> rquickjs::Result<Promise<'js>> {
            let ch = Arc::clone(&ch);
            let work = async move { Ok(ch.public_state(contract_id(id)).await?) };
            super::promise(&ctx, work, |ctx, bytes: Vec<u8>| {
                Ok(rquickjs::TypedArray::<u8>::new(ctx.clone(), bytes.as_slice())?.into_value())
            })
        })?,
    )?;
    let ch = Arc::clone(chain);
    obj.set(
        "address",
        Function::new(ctx.clone(), move |ctx: Ctx<'js>, id: u32| -> rquickjs::Result<Promise<'js>> {
            let ch = Arc::clone(&ch);
            let work = async move { Ok(ch.address(contract_id(id)).await?) };
            super::promise(&ctx, work, |ctx, address: String| {
                Ok(rquickjs::String::from_str(ctx.clone(), &address)?.into_value())
            })
        })?,
    )
}

/// `fund(kind, address, token, amount)`, `balance(kind, address, token)`,
/// `holder(id)` and `mintedToken(id, domainSep)`.
fn install_balances<'js>(ctx: &Ctx<'js>, obj: &Object<'js>, chain: &Arc<dyn ContractChain>) -> rquickjs::Result<()> {
    use super::receipt::{bigint, holder_from, holder_to_js, token_from, token_to_js};
    let ch = Arc::clone(chain);
    obj.set(
        "fund",
        Function::new(
            ctx.clone(),
            move |ctx: Ctx<'js>, kind: String, address: String, token: Value<'js>, amount: Value<'js>| -> rquickjs::Result<Promise<'js>> {
                let holder = holder_from(&kind, &address).map_err(|e| throw(&ctx, e))?;
                let token = token_from(&ctx, &token).map_err(|e| throw(&ctx, e))?;
                let amount = match js_to_runtime(&ctx, amount).map_err(|e| throw(&ctx, e))? {
                    RuntimeValue::Int(n) => u128::try_from(n).map_err(|_| throw(&ctx, anyhow!("an amount is not negative")))?,
                    other => return Err(throw(&ctx, anyhow!("an amount is a number or bigint, not {other}"))),
                };
                let ch = Arc::clone(&ch);
                let work = async move { Ok(ch.fund(holder, token, amount).await?) };
                super::promise(&ctx, work, |ctx, ()| Ok(Value::new_undefined(ctx.clone())))
            },
        )?,
    )?;
    let ch = Arc::clone(chain);
    obj.set(
        "balance",
        Function::new(
            ctx.clone(),
            move |ctx: Ctx<'js>, kind: String, address: String, token: Value<'js>| -> rquickjs::Result<Promise<'js>> {
                let holder = holder_from(&kind, &address).map_err(|e| throw(&ctx, e))?;
                let token = token_from(&ctx, &token).map_err(|e| throw(&ctx, e))?;
                let ch = Arc::clone(&ch);
                let work = async move { Ok(ch.balance(holder, token).await?) };
                super::promise(&ctx, work, |ctx, balance: u128| bigint(ctx, balance))
            },
        )?,
    )?;
    let ch = Arc::clone(chain);
    obj.set(
        "holder",
        Function::new(ctx.clone(), move |ctx: Ctx<'js>, id: u32| -> rquickjs::Result<Promise<'js>> {
            let ch = Arc::clone(&ch);
            let work = async move { Ok(ch.holder(contract_id(id)).await?) };
            super::promise(&ctx, work, |ctx, holder| Ok(holder_to_js(ctx, holder)?.into_value()))
        })?,
    )?;
    let ch = Arc::clone(chain);
    obj.set(
        "mintedToken",
        Function::new(ctx.clone(), move |ctx: Ctx<'js>, id: u32, domain_sep: Value<'js>| -> rquickjs::Result<Promise<'js>> {
            let domain_sep = match js_to_runtime(&ctx, domain_sep).map_err(|e| throw(&ctx, e))? {
                RuntimeValue::Bytes(b) => <[u8; 32]>::try_from(b.as_slice())
                    .map_err(|_| throw(&ctx, anyhow!("a domain separator is 32 bytes, not {}", b.len())))?,
                other => return Err(throw(&ctx, anyhow!("a domain separator is a 32-byte Uint8Array, not {other}"))),
            };
            let ch = Arc::clone(&ch);
            let work = async move { Ok(ch.minted_token(contract_id(id), domain_sep).await?) };
            super::promise(&ctx, work, |ctx, token| {
                Ok(rquickjs::String::from_str(ctx.clone(), &token_to_js(token))?.into_value())
            })
        })?,
    )
}

/// Every ledger field, each shaped by its declared storage.
fn ledger_object<'js>(ctx: &Ctx<'js>, value: &RuntimeValue, artifact: &Artifact) -> rquickjs::Result<Value<'js>> {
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

/// `merklePath(id, field, leaf, index?)`: the `MerkleTreePath` to a leaf,
/// or `undefined` when the tree holds none.
fn install_merkle<'js>(ctx: &Ctx<'js>, obj: &Object<'js>, chain: &Arc<dyn ContractChain>) -> rquickjs::Result<()> {
    let ch = Arc::clone(chain);
    obj.set(
        "merklePath",
        Function::new(
            ctx.clone(),
            move |ctx: Ctx<'js>, id: u32, field: String, leaf: Value<'js>, index: Opt<Value<'js>>| -> rquickjs::Result<Promise<'js>> {
                let leaf = js_to_runtime(&ctx, leaf).map_err(|e| throw(&ctx, e))?;
                let index = match value_or_null(&ctx, index)? {
                    RuntimeValue::Null => None,
                    RuntimeValue::Int(i) => {
                        Some(u64::try_from(i).map_err(|_| throw(&ctx, anyhow!("a leaf index is not negative")))?)
                    },
                    other => return Err(throw(&ctx, anyhow!("a leaf index is a whole number, not {other}"))),
                };
                let ch = Arc::clone(&ch);
                let work = async move { Ok(ch.merkle_path(contract_id(id), &field, &leaf, index).await?) };
                super::promise(&ctx, work, |ctx, path: Option<RuntimeValue>| match path {
                    Some(path) => runtime_to_js(ctx, &path),
                    None => Ok(Value::new_undefined(ctx.clone())),
                })
            },
        )?,
    )
}

/// `snapshot()`, `revert(snapshot)`, `advance(seconds)` and `now()`.
/// Snapshot numbers and the clock, in seconds, cross as `u32`: both fit
/// until 2106.
fn install_time<'js>(ctx: &Ctx<'js>, obj: &Object<'js>, chain: &Arc<dyn ContractChain>) -> rquickjs::Result<()> {
    let ch = Arc::clone(chain);
    obj.set(
        "snapshot",
        Function::new(ctx.clone(), move |ctx: Ctx<'js>| -> rquickjs::Result<Promise<'js>> {
            let ch = Arc::clone(&ch);
            let work = async move { Ok(ch.snapshot().await?) };
            super::promise(&ctx, work, |ctx, snap: Snapshot| u32_to_js(ctx, snap.id()))
        })?,
    )?;
    let ch = Arc::clone(chain);
    obj.set(
        "revert",
        Function::new(ctx.clone(), move |ctx: Ctx<'js>, id: u32| -> rquickjs::Result<Promise<'js>> {
            let ch = Arc::clone(&ch);
            let work = async move { Ok(ch.revert(Snapshot::from_id(u64::from(id))).await?) };
            super::promise(&ctx, work, |ctx, ()| Ok(Value::new_undefined(ctx.clone())))
        })?,
    )?;
    let ch = Arc::clone(chain);
    obj.set(
        "advance",
        Function::new(ctx.clone(), move |ctx: Ctx<'js>, seconds: u32| -> rquickjs::Result<Promise<'js>> {
            let ch = Arc::clone(&ch);
            let work = async move {
                ch.advance(u64::from(seconds)).await?;
                Ok(())
            };
            super::promise(&ctx, work, |ctx, ()| Ok(Value::new_undefined(ctx.clone())))
        })?,
    )?;
    let ch = Arc::clone(chain);
    obj.set(
        "now",
        Function::new(ctx.clone(), move |ctx: Ctx<'js>| -> rquickjs::Result<Promise<'js>> {
            let ch = Arc::clone(&ch);
            let work = async move { Ok(ch.now().await?) };
            super::promise(&ctx, work, |ctx, now: u64| u32_to_js(ctx, now))
        })?,
    )
}

fn contract_id(id: u32) -> ContractId {
    ContractId::from_index(id as usize)
}

fn contract_id_to_js<'js>(ctx: &Ctx<'js>, id: ContractId) -> rquickjs::Result<Value<'js>> {
    u32_to_js(ctx, u64::try_from(id.index()).unwrap_or(u64::MAX))
}

fn u32_to_js<'js>(ctx: &Ctx<'js>, n: u64) -> rquickjs::Result<Value<'js>> {
    let n = u32::try_from(n).map_err(|_| throw(ctx, anyhow!("{n} does not fit a JS integer this surface hands out")))?;
    Ok(Value::new_number(ctx.clone(), f64::from(n)))
}
