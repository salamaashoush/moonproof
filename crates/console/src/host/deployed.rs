//! The handles `load`, `deploy` and `join` answer, as native classes:
//! an [`IrHandle`] for a compiled contract loaded into the session, and
//! a [`DeployedHandle`] for one deployed or joined on the network, each
//! circuit a method on it.
//!
//! Both hold session ids only. The session owns the witness callbacks of
//! every deployed contract, so a handle that held the session would form
//! a cycle through them the collector cannot see; each call reaches the
//! session through the realm's host state instead.

use ferrijs::rquickjs::function::Rest;
use ferrijs::rquickjs::{self, class::Trace, Class, Ctx, Function, JsLifetime, Object, Promise, Value};

use crate::session::{DeployedEntry, IrEntry};

use super::{call, maintenance};

/// A compiled contract loaded into the session.
#[derive(Trace, JsLifetime)]
#[rquickjs::class]
pub(crate) struct IrHandle {
    #[qjs(skip_trace)]
    id: String,
    #[qjs(skip_trace)]
    name: String,
    #[qjs(skip_trace)]
    contract_dir: String,
    #[qjs(skip_trace)]
    circuits: Vec<String>,
    #[qjs(skip_trace)]
    ledger: Vec<String>,
    #[qjs(skip_trace)]
    witnesses: Vec<String>,
}

impl IrHandle {
    pub(crate) fn new(id: &str, entry: &IrEntry) -> Self {
        Self {
            id: id.to_owned(),
            name: entry.name.clone(),
            contract_dir: entry.contract_dir.display().to_string(),
            circuits: provable_circuits(entry),
            ledger: exported_fields(entry),
            witnesses: entry.ir.witnesses.iter().map(|w| w.name.clone()).collect(),
        }
    }

    pub(crate) fn session_id(&self) -> &str {
        &self.id
    }
}

#[rquickjs::methods(rename_all = "camelCase")]
impl IrHandle {
    /// A handle comes from `load`, never `new`.
    #[qjs(constructor)]
    pub fn construct(
        #[expect(clippy::needless_pass_by_value, reason = "rquickjs hands a constructor its `Ctx` by value")]
        ctx: Ctx<'_>,
    ) -> rquickjs::Result<Self> {
        Err(super::throw(&ctx, anyhow::anyhow!("an IrHandle comes from load(path), not new IrHandle()")))
    }

    #[qjs(get)]
    pub fn id(&self) -> String {
        self.id.clone()
    }

    #[qjs(get)]
    pub fn name(&self) -> String {
        self.name.clone()
    }

    #[qjs(get)]
    pub fn contract_dir(&self) -> String {
        self.contract_dir.clone()
    }

    /// The exported, provable circuits.
    #[qjs(get)]
    pub fn circuits(&self) -> Vec<String> {
        self.circuits.clone()
    }

    /// The exported ledger fields.
    #[qjs(get)]
    pub fn ledger(&self) -> Vec<String> {
        self.ledger.clone()
    }

    #[qjs(get)]
    pub fn witnesses(&self) -> Vec<String> {
        self.witnesses.clone()
    }
}

/// A contract deployed or joined on the network.
#[derive(Trace, JsLifetime)]
#[rquickjs::class]
pub(crate) struct DeployedHandle {
    #[qjs(skip_trace)]
    id: String,
    #[qjs(skip_trace)]
    name: String,
    #[qjs(skip_trace)]
    address: String,
    #[qjs(skip_trace)]
    circuits: Vec<String>,
}

#[rquickjs::methods(rename_all = "camelCase")]
impl DeployedHandle {
    /// A handle comes from `deploy` or `join`, never `new`.
    #[qjs(constructor)]
    pub fn construct(
        #[expect(clippy::needless_pass_by_value, reason = "rquickjs hands a constructor its `Ctx` by value")]
        ctx: Ctx<'_>,
    ) -> rquickjs::Result<Self> {
        Err(super::throw(
            &ctx,
            anyhow::anyhow!("a DeployedHandle comes from deploy() or join(), not new DeployedHandle()"),
        ))
    }

    #[qjs(get)]
    pub fn id(&self) -> String {
        self.id.clone()
    }

    #[qjs(get)]
    pub fn name(&self) -> String {
        self.name.clone()
    }

    /// `0x`-prefixed hex.
    #[qjs(get)]
    pub fn address(&self) -> String {
        self.address.clone()
    }

    #[qjs(get)]
    pub fn circuits(&self) -> Vec<String> {
        self.circuits.clone()
    }

    /// What its witnesses last left.
    pub fn private_state<'js>(
        &self,
        #[expect(clippy::needless_pass_by_value, reason = "rquickjs hands a method its `Ctx` by value")]
        ctx: Ctx<'js>,
    ) -> rquickjs::Result<Value<'js>> {
        call::private_state(&ctx, &self.id)
    }
}

/// Names a circuit cannot take as a method, because the handle has them.
const RESERVED: &[&str] = &[
    "id",
    "name",
    "address",
    "circuits",
    "ledger",
    "privateState",
    "circuitMaintenanceTx",
    "contractMaintenanceTx",
    "constructor",
];

/// A [`DeployedHandle`] for deployed contract `id`: a method per circuit,
/// a reader per ledger field under `ledger`, and its maintenance
/// transactions.
pub(crate) fn deployed_instance<'js>(
    ctx: &Ctx<'js>,
    id: &str,
    entry: &DeployedEntry,
    ir: &IrEntry,
) -> rquickjs::Result<Class<'js, DeployedHandle>> {
    let circuits = provable_circuits(ir);
    let instance = Class::instance(
        ctx.clone(),
        DeployedHandle {
            id: id.to_owned(),
            name: ir.name.clone(),
            address: format!("0x{}", hex::encode(entry.address.0 .0)),
            circuits: circuits.clone(),
        },
    )?;

    let ledger = Object::new(ctx.clone())?;
    for field in exported_fields(ir) {
        let (deployed, name) = (id.to_owned(), field.clone());
        let read = Function::new(ctx.clone(), move |ctx: Ctx<'js>| -> rquickjs::Result<Promise<'js>> {
            call::read_ledger(&ctx, deployed.clone(), name.clone())
        })?;
        ledger.set(field.as_str(), read)?;
    }
    instance.set("ledger", ledger)?;

    let circuit_maintenance = Object::new(ctx.clone())?;
    for circuit in &circuits {
        let ops = Object::new(ctx.clone())?;
        let (deployed, name) = (id.to_owned(), circuit.clone());
        ops.set(
            "removeVerifierKey",
            Function::new(ctx.clone(), move |ctx: Ctx<'js>| {
                maintenance::remove_vk(ctx, deployed.clone(), name.clone())
            })?,
        )?;
        let (deployed, name) = (id.to_owned(), circuit.clone());
        ops.set(
            "insertVerifierKey",
            Function::new(ctx.clone(), move |ctx: Ctx<'js>, key: Value<'js>| {
                maintenance::insert_vk(ctx, deployed.clone(), name.clone(), key)
            })?,
        )?;
        circuit_maintenance.set(circuit.as_str(), ops)?;
    }
    instance.set("circuitMaintenanceTx", circuit_maintenance)?;

    let contract_maintenance = Object::new(ctx.clone())?;
    let deployed = id.to_owned();
    contract_maintenance.set(
        "replaceAuthority",
        Function::new(ctx.clone(), move |ctx: Ctx<'js>, key: Value<'js>| {
            maintenance::replace_authority(ctx, deployed.clone(), key)
        })?,
    )?;
    instance.set("contractMaintenanceTx", contract_maintenance)?;

    for circuit in circuits.iter().filter(|c| !RESERVED.contains(&c.as_str())) {
        let (deployed, name) = (id.to_owned(), circuit.clone());
        let method = Function::new(ctx.clone(), move |ctx: Ctx<'js>, args: Rest<Value<'js>>| {
            call::call_circuit(&ctx, deployed.clone(), name.clone(), &args.0)
        })?
        .with_name(circuit.as_str())?;
        instance.set(circuit.as_str(), method)?;
    }
    Ok(instance)
}

fn provable_circuits(entry: &IrEntry) -> Vec<String> {
    entry
        .ir
        .circuits
        .iter()
        .filter(|c| c.exported && c.proof)
        .map(|c| c.name.clone())
        .collect()
}

fn exported_fields(entry: &IrEntry) -> Vec<String> {
    entry.ir.ledger.iter().filter(|f| f.exported).map(|f| f.name.clone()).collect()
}
