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
use std::sync::{Arc, Mutex};

use anyhow::anyhow;
use ferrijs::rquickjs::function::Opt;
use ferrijs::rquickjs::{self, Ctx, Function, Object, Promise, Value};
use ferrijs::Extension;
use moonproof_runtime::witnesses::Witnesses;
use moonproof_runtime_ir::ir::{Storage, TypeDescriptor};
use moonproof_runtime_ir::RuntimeValue;
use moonproof_testkit::{Account, Artifact, Chain, ContractId, Snapshot};

use super::json_bridge::{js_to_runtime, ledger_to_js, runtime_to_js, typed_to_js};
use super::throw;
use crate::witnesses::{collect_js_witnesses, JsWitnesses};
use moonproof_runtime::NoWitnesses;

/// The project a test realm runs in: where its contracts are found and
/// which accounts it declares.
pub struct TestProject {
    pub root: PathBuf,
    pub config: moonproof_config::Config,
}

/// What one realm's chains share: the project, and the artifacts loaded
/// from it so far.
struct Environment {
    project: Arc<TestProject>,
    artifacts: Mutex<HashMap<String, Artifact>>,
}

impl Environment {
    fn artifact(&self, name: &str) -> anyhow::Result<Artifact> {
        let mut cache = self.artifacts.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(found) = cache.get(name) {
            return Ok(found.clone());
        }
        let artifact = Artifact::from_project(&self.project.root, &self.project.config, name)?;
        cache.insert(name.to_owned(), artifact.clone());
        Ok(artifact)
    }

    fn account(&self, name: &str) -> anyhow::Result<Account> {
        Ok(Account::named(Some(&self.project.config), name)?)
    }
}

/// The testing surface as a realm extension.
pub struct TestingExtension {
    environment: Arc<Environment>,
}

impl TestingExtension {
    #[must_use]
    pub fn new(project: Arc<TestProject>) -> Self {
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
        let environment = Arc::clone(&self.environment);
        testing.set(
            "simulator",
            Function::new(ctx.clone(), move |ctx: Ctx<'js>| {
                chain_object(&ctx, Arc::clone(&environment), &Arc::new(Chain::simulator()))
            })?,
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
            "contract",
            Function::new(ctx.clone(), move |ctx: Ctx<'js>, name: String| {
                let artifact = environment.artifact(&name).map_err(|e| throw(&ctx, e))?;
                artifact_object(&ctx, &artifact)
            })?,
        )?;
        ctx.globals().set("__moonproofTesting", testing)
    }
}

/// `{ name, address, coinPublicKey }` for an account.
fn account_object<'js>(ctx: &Ctx<'js>, account: &Account) -> rquickjs::Result<Object<'js>> {
    let obj = Object::new(ctx.clone())?;
    obj.set("name", account.name())?;
    obj.set("address", account.address())?;
    obj.set("coinPublicKey", hex_of(&account.coin_public_key().0))?;
    Ok(obj)
}

/// `{ name, circuits, fields }` for a contract artifact.
fn artifact_object<'js>(ctx: &Ctx<'js>, artifact: &Artifact) -> rquickjs::Result<Object<'js>> {
    let obj = Object::new(ctx.clone())?;
    obj.set("name", artifact.name())?;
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
fn chain_object<'js>(ctx: &Ctx<'js>, environment: Arc<Environment>, chain: &Arc<Chain>) -> rquickjs::Result<Object<'js>> {
    let obj = Object::new(ctx.clone())?;
    install_deploy(ctx, &obj, Arc::clone(&environment), Arc::clone(chain))?;
    install_call(ctx, &obj, environment, Arc::clone(chain))?;
    install_reads(ctx, &obj, chain)?;
    install_time(ctx, &obj, chain)?;
    obj.set("kind", "simulator")?;
    Ok(obj)
}

/// `deploy(contract, args, witnesses, privateState, deployer)` answers the
/// contract's id.
fn install_deploy<'js>(ctx: &Ctx<'js>, obj: &Object<'js>, env: Arc<Environment>, chain: Arc<Chain>) -> rquickjs::Result<()> {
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
                    let deployer = env.account(&deployer)?;
                    Ok(chain.deploy(&artifact, args, witnesses, private_state, &deployer).await?)
                });
                super::promise(&ctx, work, |ctx, id: ContractId| contract_id_to_js(ctx, id))
            },
        )?,
    )
}

/// `call(id, circuit, args, caller)` answers the circuit's return value.
fn install_call<'js>(ctx: &Ctx<'js>, obj: &Object<'js>, env: Arc<Environment>, chain: Arc<Chain>) -> rquickjs::Result<()> {
    obj.set(
        "call",
        Function::new(
            ctx.clone(),
            move |ctx: Ctx<'js>, id: u32, circuit: String, args: Opt<Value<'js>>, caller: String| -> rquickjs::Result<Promise<'js>> {
                let args = value_or_null(&ctx, args)?;
                let (env, chain) = (Arc::clone(&env), Arc::clone(&chain));
                let work = ferrijs::host::scoped(&ctx, async move {
                    let caller = env.account(&caller)?;
                    let id = contract_id(id);
                    let result = chain.call(id, &circuit, args, &caller).await?.result;
                    let artifact = chain.artifact(id).await?;
                    Ok((result, artifact.circuit(&circuit)?.result_type.clone()))
                });
                super::promise(&ctx, work, |ctx, (value, ty): (RuntimeValue, TypeDescriptor)| typed_to_js(ctx, &value, &ty))
            },
        )?,
    )
}

/// `read(id, field)`, `ledger(id)`, `privateState(id)` and `address(id)`.
fn install_reads<'js>(ctx: &Ctx<'js>, obj: &Object<'js>, chain: &Arc<Chain>) -> rquickjs::Result<()> {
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

/// `snapshot()`, `revert(snapshot)`, `advance(seconds)` and `now()`.
/// Snapshot numbers and the clock, in seconds, cross as `u32`: both fit
/// until 2106.
fn install_time<'js>(ctx: &Ctx<'js>, obj: &Object<'js>, chain: &Arc<Chain>) -> rquickjs::Result<()> {
    let ch = Arc::clone(chain);
    obj.set(
        "snapshot",
        Function::new(ctx.clone(), move |ctx: Ctx<'js>| -> rquickjs::Result<Promise<'js>> {
            let ch = Arc::clone(&ch);
            let work = async move { Ok(ch.snapshot().await) };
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
                ch.advance(u64::from(seconds)).await;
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
            let work = async move { Ok(ch.now().await) };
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
