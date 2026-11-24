//! moonproof's own script surface, installed into the realm as one
//! ferrijs [`Extension`].
//!
//! Each submodule installs one namespace (`wallet.*`, `network.*`, …)
//! as a global, the preamble then adds the pure-JS helpers on top, and
//! the `moonproof` native module re-exports the same objects so
//! `import { wallet } from 'moonproof'` and `require('moonproof')` see
//! exactly what the globals are.
//!
//! Host fns reach the session through [`ferrijs::host`] state rather
//! than capturing it: the session owns the JS witness callbacks of
//! every deployed contract, and a native closure that held it would
//! form a cycle through those callbacks that the collector cannot see.
//!
//! Anything that waits on the network, the node, or the prover answers
//! a `Promise`: the work runs as a future on the realm's event loop, so
//! timers and other promises keep moving while it is parked.

use std::future::Future;
use std::sync::Mutex;

use ferrijs::rquickjs::{self, Ctx, Function, Object, Promise, Value};
use ferrijs::{Extension, ModuleRegistry, NativeModule, ObjectModule};

use crate::session::ReplSession;

mod address;
mod blake2b;
mod call;
mod contracts;
pub(crate) mod json_bridge;
mod maintenance;
mod network;
pub(super) mod prove;
mod rng;
mod scoped;
mod tx;
mod wallet;

const PREAMBLE: &str = include_str!("../preamble.js");

/// The console's host surface for one realm.
pub(crate) struct MoonproofExtension {
    /// Handed to the realm on install, leaving the realm's host state
    /// its only long-lived owner. The session holds the witness
    /// callbacks of every deployed contract, and those must be released
    /// while the engine they belong to is torn down, not after it.
    session: Mutex<Option<ReplSession>>,
}

impl MoonproofExtension {
    pub(crate) fn new(session: ReplSession) -> Self {
        Self {
            session: Mutex::new(Some(session)),
        }
    }
}

impl Extension for MoonproofExtension {
    fn name(&self) -> &str {
        "moonproof"
    }

    fn modules(&self, registry: &mut ModuleRegistry) -> Result<(), String> {
        registry.register(NativeModule::from_object::<MoonproofModule>(["moonproof"]))
    }

    fn install(&self, ctx: &Ctx<'_>) -> rquickjs::Result<()> {
        let session = self
            .session
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take()
            .ok_or_else(|| {
                throw(
                    ctx,
                    anyhow::anyhow!("the moonproof session was already installed"),
                )
            })?;
        ferrijs::host::set(ctx, session);
        wallet::install(ctx)?;
        network::install(ctx)?;
        contracts::install(ctx)?;
        call::install(ctx)?;
        tx::install(ctx)?;
        prove::install(ctx)?;
        address::install(ctx)?;
        rng::install(ctx)?;
        maintenance::install(ctx)?;
        scoped::install(ctx)?;
        blake2b::install(ctx)?;
        install_process_exit(ctx)?;
        install_node_globals(ctx)?;
        ctx.eval::<(), _>(PREAMBLE)
    }
}

/// `import … from 'moonproof'`: the globals the extension and the
/// preamble installed, read once when the module is first linked.
struct MoonproofModule;

impl ObjectModule for MoonproofModule {
    const EXPORTS: &'static [&'static str] = &[
        "load",
        "deploy",
        "join",
        "scopedTx",
        "wallet",
        "network",
        "contracts",
        "tx",
        "prove",
        "address",
        "rng",
        "hex",
        "bytes",
        "time",
        "until",
        "assert",
        "assertEq",
    ];

    fn build<'js>(ctx: &Ctx<'js>) -> rquickjs::Result<Object<'js>> {
        let globals = ctx.globals();
        let module = Object::new(ctx.clone())?;
        for name in Self::EXPORTS {
            module.set(*name, globals.get::<_, Value<'js>>(*name)?)?;
        }
        Ok(module)
    }
}

/// `process.exit(code)` ends the console process, as it does under
/// Node. ferrijs withholds it because an embedded realm must not kill
/// its host; here the console is the process the script was started
/// as, and `--exec` scripts use it to set their exit status.
fn install_process_exit(ctx: &Ctx<'_>) -> rquickjs::Result<()> {
    let process: Object<'_> = ctx.globals().get("process")?;
    process.set("exit", Function::new(ctx.clone(), process_exit)?)
}

fn process_exit(code: rquickjs::function::Opt<i32>) {
    use std::io::Write as _;
    let _ = std::io::stdout().flush();
    let _ = std::io::stderr().flush();
    std::process::exit(code.0.unwrap_or(0));
}

/// `fs` comes from `Builder::fs_global`; `path` is the same module
/// `require('node:path')` answers, bound globally the way Node's REPL
/// binds its built-in modules.
fn install_node_globals(ctx: &Ctx<'_>) -> rquickjs::Result<()> {
    let require: Function<'_> = ctx.globals().get("require")?;
    let path: Value<'_> = require.call(("node:path",))?;
    ctx.globals().set("path", path)
}

/// The session the extension installed into this realm.
pub(crate) fn session(ctx: &Ctx<'_>) -> rquickjs::Result<ReplSession> {
    ferrijs::host::get::<ReplSession>(ctx).ok_or_else(|| {
        throw(
            ctx,
            anyhow::anyhow!("no moonproof session is installed in this realm"),
        )
    })
}

/// Install `globals[name] = { method_a, method_b, … }`.
pub(crate) fn install_namespace<'js>(
    ctx: &Ctx<'js>,
    name: &str,
    methods: &[(&str, Function<'js>)],
) -> rquickjs::Result<()> {
    let ns = Object::new(ctx.clone())?;
    for (method, func) in methods {
        ns.set(*method, func.clone())?;
    }
    ctx.globals().set(name, ns)
}

/// Throw `err` as a JS `Error` carrying its whole context chain.
pub(crate) fn throw(ctx: &Ctx<'_>, err: anyhow::Error) -> rquickjs::Error {
    ferrijs::value::throw_error(ctx, "Error", None, &format!("{err:#}"))
}

/// Run `work` on the realm's event loop and answer the promise it
/// settles. `convert` builds the JS value from the result at settle
/// time; a failure is thrown at settle time too, because an exception
/// raised before the future parks would be gone from the context by the
/// time the promise rejects.
pub(crate) fn promise<'js, T, W, C>(
    ctx: &Ctx<'js>,
    work: W,
    convert: C,
) -> rquickjs::Result<Promise<'js>>
where
    T: 'js,
    W: Future<Output = anyhow::Result<T>> + 'js,
    C: FnOnce(&Ctx<'js>, T) -> rquickjs::Result<Value<'js>> + 'js,
{
    let settle_ctx = ctx.clone();
    Promise::wrap_future(ctx, async move {
        match work.await {
            Ok(value) => convert(&settle_ctx, value),
            Err(err) => Err(throw(&settle_ctx, err)),
        }
    })
}

/// `u128` as a JS `bigint`. Wallet amounts routinely exceed
/// `Number.MAX_SAFE_INTEGER`, and `BigInt::from_*` only takes 64 bits,
/// so the full range goes through the `BigInt(decimal)` constructor.
pub(crate) fn u128_to_bigint<'js>(ctx: &Ctx<'js>, n: u128) -> rquickjs::Result<Value<'js>> {
    let ctor: Function<'js> = ctx.globals().get("BigInt")?;
    ctor.call((n.to_string(),))
}

/// What a submitted transaction resolves to in script.
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct FinalizedView {
    tx_hash: String,
    block_hash: String,
    block_height: u64,
}

impl From<&moonproof_contracts::types::FinalizedTxData> for FinalizedView {
    fn from(data: &moonproof_contracts::types::FinalizedTxData) -> Self {
        Self {
            tx_hash: data.tx_hash.as_str().to_owned(),
            block_hash: data.block_hash.as_str().to_owned(),
            block_height: data.block_height,
        }
    }
}

/// A `Serialize` value handed to script through ferrijs-serde.
pub(crate) fn to_js<'js, T: serde::Serialize>(
    ctx: &Ctx<'js>,
    value: &T,
) -> rquickjs::Result<Value<'js>> {
    ferrijs::value::serde_to_js(ctx, value)
}
