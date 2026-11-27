//! Chains and contracts in a browser: the same core calls the Node
//! addon makes, marshalled through wasm-bindgen. Contract and account
//! objects reach here already normalised by `browser.js`: a contract as
//! `{ contract: address }` where a balance holder is taken and as
//! `{ bytes }` where a circuit takes one.

use std::sync::{Arc, Mutex, PoisonError};

use js_sys::{Array, Function, Promise, Reflect};
use moonproof_runtime::witnesses::Witnesses;
use moonproof_runtime_ir::RuntimeValue as IrValue;
use moonproof_runtime_ir::ir::TypeDescriptor;
use moonproof_runtime_ir::present::{self, Presented};
use moonproof_testkit::{
    Account, Artifact, Batch, CallOutcome, Chain, ContractChain, ContractId, Holder, Project,
};
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::{JsFuture, future_to_promise};

use super::value::{error, from_js, to_js};
use super::witnesses::witnesses;
use crate::shared;

fn rejected(e: impl std::fmt::Display) -> JsValue {
    error(format!("{e:#}"))
}

/// A compiled contract, fetched as bytes.
#[wasm_bindgen(js_name = Artifact)]
pub struct PageArtifact {
    inner: Artifact,
}

#[wasm_bindgen(js_class = Artifact)]
impl PageArtifact {
    /// The contract `name` from its `runtime-ir.cbor` and the verifier
    /// key of each provable circuit, `{ [circuit]: Uint8Array }`.
    /// When `base_url` is provided, network chains fetch proving keys
    /// and ZKIR lazily from it.
    #[wasm_bindgen(js_name = fromBytes)]
    pub fn from_bytes(
        name: &str,
        runtime_ir: &[u8],
        verifier_keys: &JsValue,
        base_url: Option<String>,
    ) -> Result<PageArtifact, JsValue> {
        let mut keys = std::collections::HashMap::new();
        if let Some(table) = verifier_keys.dyn_ref::<js_sys::Object>() {
            for circuit in js_sys::Object::keys(table).iter() {
                let bytes = Reflect::get(table, &circuit)?
                    .dyn_into::<js_sys::Uint8Array>()
                    .map_err(|_| error("a verifier key is a Uint8Array"))?;
                let circuit = circuit
                    .as_string()
                    .ok_or_else(|| error("a circuit name is a string"))?;
                keys.insert(circuit, bytes.to_vec());
            }
        }
        let mut inner = Artifact::from_bytes(name, runtime_ir, keys).map_err(rejected)?;
        if let Some(url) = base_url {
            inner = inner.with_url(url);
        }
        Ok(Self { inner })
    }

    /// The base URL this artifact was loaded from, if any.
    #[wasm_bindgen(getter)]
    pub fn url(&self) -> Option<String> {
        self.inner.url().map(ToOwned::to_owned)
    }

    #[wasm_bindgen(getter)]
    pub fn name(&self) -> String {
        self.inner.name().to_owned()
    }

    /// The exported circuits.
    #[wasm_bindgen(getter)]
    pub fn circuits(&self) -> Vec<String> {
        self.inner
            .circuits()
            .iter()
            .filter(|c| c.exported)
            .map(|c| c.name.clone())
            .collect()
    }

    /// The exported circuits that are proven, and so have keys.
    #[wasm_bindgen(getter)]
    pub fn provable(&self) -> Vec<String> {
        self.inner
            .circuits()
            .iter()
            .filter(|c| c.exported && c.proof)
            .map(|c| c.name.clone())
            .collect()
    }

    #[wasm_bindgen(getter)]
    pub fn ledger(&self) -> Vec<String> {
        self.inner
            .ledger_fields()
            .iter()
            .map(|f| f.name.clone())
            .collect()
    }

    #[wasm_bindgen(getter)]
    pub fn witnesses(&self) -> Vec<String> {
        self.inner
            .witnesses()
            .iter()
            .map(|w| w.name.clone())
            .collect()
    }
}

/// A new in-page simulator.
#[wasm_bindgen]
pub fn simulator() -> PageChain {
    PageChain {
        inner: Arc::new(Chain::simulator()),
        project: Arc::new(Project::from_config(moonproof_config::Config::default())),
        open: Arc::new(Mutex::new(None)),
    }
}

/// A chain the page deploys and calls contracts on.
#[wasm_bindgen(js_name = Chain)]
pub struct PageChain {
    inner: Arc<dyn ContractChain>,
    project: Arc<Project>,
    open: Arc<Mutex<Option<u64>>>,
}

/// What a deploy or a join is given.
struct Options {
    account: Option<String>,
    args: IrValue,
    private_state: IrValue,
    witnesses: Arc<dyn Witnesses>,
}

fn options(value: &JsValue, artifact: &Artifact) -> Result<Options, JsValue> {
    let field = |name: &str| -> Result<JsValue, JsValue> {
        if value.is_undefined() || value.is_null() {
            Ok(JsValue::UNDEFINED)
        } else {
            Reflect::get(value, &JsValue::from_str(name))
        }
    };
    let account = field("as")?;
    let account = if account.is_undefined() {
        None
    } else {
        Some(
            Reflect::get(&account, &JsValue::from_str("name"))?
                .as_string()
                .ok_or_else(|| error("an account has a `name`"))?,
        )
    };
    let table = field("witnesses")?;
    Ok(Options {
        account,
        args: from_js(&field("args")?)?,
        private_state: from_js(&field("privateState")?)?,
        witnesses: if table.is_undefined() {
            Arc::new(moonproof_runtime::NoWitnesses)
        } else {
            witnesses(&table, artifact)?
        },
    })
}

fn holder(value: &JsValue) -> Result<Holder, JsValue> {
    let key = |name: &str| Reflect::get(value, &JsValue::from_str(name)).map(|v| v.as_string());
    let parse = |hex: String| moonproof_testkit::bytes32(&hex).map_err(error);
    if let Some(contract) = key("contract")? {
        return parse(contract).map(Holder::Contract);
    }
    if let Some(user) = key("userAddress")?.or(key("user")?) {
        return parse(user).map(Holder::User);
    }
    Err(error(
        "a balance belongs to an account or a deployed contract",
    ))
}

fn token(value: &JsValue) -> Result<moonproof_testkit::Token, JsValue> {
    let value = if value.is_undefined() {
        None
    } else {
        Some(from_js(value)?)
    };
    shared::token(value).map_err(error)
}

#[wasm_bindgen(js_class = Chain)]
impl PageChain {
    /// `"simulator"`, or a network's name.
    #[wasm_bindgen(getter)]
    pub fn kind(&self) -> String {
        self.inner.kind().to_owned()
    }

    /// An account by name.
    pub fn account(&self, name: &str) -> Result<JsValue, JsValue> {
        let account = self
            .project
            .account_on(&*self.inner, name)
            .map_err(rejected)?;
        Ok(to_js(&shared::account(&account, name)))
    }

    /// Deploy `artifact`; resolves to its contract.
    pub fn deploy(&self, artifact: &PageArtifact, options: &JsValue) -> Result<Promise, JsValue> {
        let artifact = artifact.inner.clone();
        let options = self::options(options, &artifact)?;
        let (name, account) = self.signer(options.account.as_deref())?;
        let (chain, project, open) = self.parts();
        Ok(future_to_promise(async move {
            let id = chain
                .deploy(
                    &artifact,
                    options.args,
                    options.witnesses,
                    options.private_state,
                    &account,
                )
                .await
                .map_err(rejected)?;
            let address = address_of(&*chain, id).await?;
            Ok(ContractHandle {
                chain,
                project,
                open,
                id,
                artifact,
                account,
                account_name: name,
                address,
            }
            .into())
        }))
    }

    /// Join the contract deployed at `address` as `artifact`.
    pub fn join(
        &self,
        artifact: &PageArtifact,
        address: &str,
        options: &JsValue,
    ) -> Result<Promise, JsValue> {
        let artifact = artifact.inner.clone();
        let options = self::options(options, &artifact)?;
        let (name, account) = self.signer(None)?;
        let address = moonproof_testkit::bytes32(address).map_err(error)?;
        let (chain, project, open) = self.parts();
        Ok(future_to_promise(async move {
            let id = chain
                .join(&artifact, address, options.witnesses, options.private_state)
                .await
                .map_err(rejected)?;
            Ok(ContractHandle {
                chain,
                project,
                open,
                id,
                artifact,
                account,
                account_name: name,
                address,
            }
            .into())
        }))
    }

    /// A holder's balance of `token` (NIGHT by default).
    pub fn balance(&self, holder: &JsValue, token: &JsValue) -> Result<Promise, JsValue> {
        let (holder, token) = (self::holder(holder)?, self::token(token)?);
        let chain = Arc::clone(&self.inner);
        Ok(future_to_promise(async move {
            let balance = chain.balance(holder, token).await.map_err(rejected)?;
            Ok(to_js(&Presented::big(balance)))
        }))
    }

    /// Add `amount` of `token` (NIGHT by default) to a holder's balance.
    pub fn fund(
        &self,
        holder: &JsValue,
        amount: &JsValue,
        token: &JsValue,
    ) -> Result<Promise, JsValue> {
        let (holder, token) = (self::holder(holder)?, self::token(token)?);
        let amount = match from_js(amount)? {
            IrValue::Int(n) => u128::try_from(n).map_err(|_| error("an amount is not negative"))?,
            other => return Err(error(format!("an amount is a whole number, not {other}"))),
        };
        let chain = Arc::clone(&self.inner);
        Ok(future_to_promise(async move {
            chain.fund(holder, token, amount).await.map_err(rejected)?;
            Ok(JsValue::UNDEFINED)
        }))
    }

    /// Block time, in seconds since the Unix epoch.
    pub fn now(&self) -> Promise {
        let chain = Arc::clone(&self.inner);
        future_to_promise(async move {
            let now = chain.now().await.map_err(rejected)?;
            Ok(to_js(&Presented::whole(u128::from(now))))
        })
    }

    /// Move the clock forward.
    pub fn advance(&self, seconds: u32) -> Promise {
        let chain = Arc::clone(&self.inner);
        future_to_promise(async move {
            chain.advance(u64::from(seconds)).await.map_err(rejected)?;
            Ok(JsValue::UNDEFINED)
        })
    }

    /// Save the chain's state; `revert` returns to it.
    pub fn snapshot(&self) -> Promise {
        let chain = Arc::clone(&self.inner);
        future_to_promise(async move {
            let snapshot = chain.snapshot().await.map_err(rejected)?;
            Ok(to_js(&Presented::whole(u128::from(snapshot.id()))))
        })
    }

    pub fn revert(&self, snapshot: u32) -> Promise {
        let chain = Arc::clone(&self.inner);
        future_to_promise(async move {
            chain
                .revert(moonproof_testkit::Snapshot::from_id(u64::from(snapshot)))
                .await
                .map_err(rejected)?;
            Ok(JsValue::UNDEFINED)
        })
    }

    /// Run `body`: every call it makes on this chain lands together when
    /// it finishes, or none does when it throws.
    pub fn batch(&self, body: Function) -> Promise {
        let (chain, open) = (Arc::clone(&self.inner), Arc::clone(&self.open));
        future_to_promise(async move {
            let batch = chain.begin_batch().await.map_err(rejected)?;
            *open.lock().unwrap_or_else(PoisonError::into_inner) = Some(batch.id());
            let ran = match body.call0(&JsValue::NULL) {
                Ok(pending) => JsFuture::from(Promise::resolve(&pending)).await.map(drop),
                Err(e) => Err(e),
            };
            *open.lock().unwrap_or_else(PoisonError::into_inner) = None;
            match ran {
                Ok(()) => {
                    let landed = chain.commit_batch(batch).await.map_err(rejected)?;
                    Ok(to_js(&shared::landed(landed.as_ref())))
                }
                Err(thrown) => {
                    chain.abort_batch(batch).await.map_err(rejected)?;
                    let message = thrown
                        .dyn_ref::<js_sys::Error>()
                        .map_or_else(|| format!("{thrown:?}"), |e| String::from(e.message()));
                    Err(error(format!(
                        "the batch threw, so none of its calls landed: {message}"
                    )))
                }
            }
        })
    }
}

/// A chain's shared parts, which every contract handle on it holds.
type ChainParts = (
    Arc<dyn ContractChain>,
    Arc<Project>,
    Arc<Mutex<Option<u64>>>,
);

impl PageChain {
    pub(crate) fn from_chain(inner: Arc<dyn ContractChain>) -> Self {
        Self {
            inner,
            project: Arc::new(Project::from_config(moonproof_config::Config::default())),
            open: Arc::new(Mutex::new(None)),
        }
    }

    fn parts(&self) -> ChainParts {
        (
            Arc::clone(&self.inner),
            Arc::clone(&self.project),
            Arc::clone(&self.open),
        )
    }

    /// The account a deploy or a join acts as, and its name.
    fn signer(&self, name: Option<&str>) -> Result<(String, Account), JsValue> {
        match name {
            Some(name) => self
                .project
                .account_on(&*self.inner, name)
                .map(|account| (name.to_owned(), account)),
            None => self
                .project
                .default_account(&*self.inner)
                .map(|account| (account.name().to_owned(), account)),
        }
        .map_err(rejected)
    }
}

async fn address_of(chain: &dyn ContractChain, id: ContractId) -> Result<[u8; 32], JsValue> {
    match chain.holder(id).await.map_err(rejected)? {
        Holder::Contract(address) => Ok(address),
        Holder::User(_) => Err(error("a contract's holder is the contract")),
    }
}

/// A deployed contract, called as one account. `browser.js` dresses it
/// as a contract with a method per circuit.
#[wasm_bindgen]
pub struct ContractHandle {
    chain: Arc<dyn ContractChain>,
    project: Arc<Project>,
    open: Arc<Mutex<Option<u64>>>,
    id: ContractId,
    artifact: Artifact,
    account: Account,
    account_name: String,
    address: [u8; 32],
}

#[wasm_bindgen]
impl ContractHandle {
    #[wasm_bindgen(getter)]
    pub fn name(&self) -> String {
        self.artifact.name().to_owned()
    }

    /// The contract's address, hex-encoded.
    #[wasm_bindgen(getter)]
    pub fn address(&self) -> String {
        hex::encode(self.address)
    }

    /// The account its circuits are called as.
    #[wasm_bindgen(getter)]
    pub fn account(&self) -> JsValue {
        to_js(&shared::account(&self.account, &self.account_name))
    }

    /// The artifact it was deployed or joined as.
    #[wasm_bindgen(getter)]
    pub fn artifact(&self) -> PageArtifact {
        PageArtifact {
            inner: self.artifact.clone(),
        }
    }

    /// The same contract, called as account `name`.
    #[wasm_bindgen(js_name = as)]
    pub fn as_account(&self, name: &str) -> Result<ContractHandle, JsValue> {
        let account = self
            .project
            .account_on(&*self.chain, name)
            .map_err(rejected)?;
        Ok(ContractHandle {
            chain: Arc::clone(&self.chain),
            project: Arc::clone(&self.project),
            open: Arc::clone(&self.open),
            id: self.id,
            artifact: self.artifact.clone(),
            account,
            account_name: name.to_owned(),
            address: self.address,
        })
    }

    /// Call `circuit` with `args`, in the chain's open batch when there is
    /// one: its value, or with `receipt` its `Receipt`. A failed `assert`
    /// rejects with an `Error` carrying `contract`, `circuit` and `reason`.
    pub fn call(&self, circuit: String, args: &Array, receipt: bool) -> Result<Promise, JsValue> {
        let result_type = self
            .artifact
            .circuit(&circuit)
            .map(|c| c.result_type.clone());
        let values = args
            .iter()
            .map(|arg| from_js(&arg))
            .collect::<Result<Vec<_>, _>>();
        let batch = *self.open.lock().unwrap_or_else(PoisonError::into_inner);
        let (chain, id, account) = (Arc::clone(&self.chain), self.id, self.account.clone());
        Ok(future_to_promise(async move {
            let result_type = result_type.map_err(rejected)?;
            let mut values = values?;
            let args = match values.len() {
                0 => IrValue::Null,
                1 => values.swap_remove(0),
                _ => IrValue::Array(values),
            };
            let called = match batch {
                Some(batch) => {
                    chain
                        .call_in(&Batch::from_id(batch), id, &circuit, args, &account)
                        .await
                }
                None => chain.call(id, &circuit, args, &account).await,
            };
            let outcome = match shared::called(called).map_err(rejected)? {
                Ok(outcome) => outcome,
                Err(revert) => return Err(revert_error(&revert)),
            };
            if receipt {
                return Ok(Receipt {
                    outcome,
                    result_type,
                }
                .into());
            }
            let shown = present::typed(&outcome.result, &result_type).map_err(rejected)?;
            Ok(to_js(&shown))
        }))
    }

    /// Ledger field `field`.
    pub fn read(&self, field: String) -> Result<Promise, JsValue> {
        let storage = self
            .artifact
            .ledger_field(&field)
            .map_err(rejected)?
            .storage
            .clone();
        let (chain, id) = (Arc::clone(&self.chain), self.id);
        Ok(future_to_promise(async move {
            let value = chain.read(id, &field).await.map_err(rejected)?;
            Ok(to_js(&present::stored(&value, &storage).map_err(rejected)?))
        }))
    }

    /// Every ledger field, keyed by name.
    pub fn state(&self) -> Promise {
        let (chain, id, artifact) = (Arc::clone(&self.chain), self.id, self.artifact.clone());
        future_to_promise(async move {
            let value = chain.ledger(id).await.map_err(rejected)?;
            Ok(to_js(&shared::ledger(&artifact, &value).map_err(error)?))
        })
    }

    /// The private state its witnesses last left.
    #[wasm_bindgen(js_name = privateState)]
    pub fn private_state(&self) -> Promise {
        let (chain, id) = (Arc::clone(&self.chain), self.id);
        future_to_promise(async move {
            let state = chain.private_state(id).await.map_err(rejected)?;
            Ok(to_js(&present::plain(&state)))
        })
    }

    /// The path to `leaf` in Merkle-tree field `field`, found by value or
    /// at `index`; `undefined` when the tree holds no such leaf.
    #[wasm_bindgen(js_name = merklePath)]
    pub fn merkle_path(
        &self,
        field: String,
        leaf: &JsValue,
        index: &JsValue,
    ) -> Result<Promise, JsValue> {
        let leaf = from_js(leaf)?;
        let index = shared::leaf_index(Some(from_js(index)?)).map_err(error)?;
        let (chain, id) = (Arc::clone(&self.chain), self.id);
        Ok(future_to_promise(async move {
            let path = chain
                .merkle_path(id, &field, &leaf, index)
                .await
                .map_err(rejected)?;
            Ok(to_js(
                &path.as_ref().map_or(Presented::Undefined, present::plain),
            ))
        }))
    }

    /// The contract's public state as the ledger holds it, serialized.
    #[wasm_bindgen(js_name = publicState)]
    pub fn public_state(&self) -> Promise {
        let (chain, id) = (Arc::clone(&self.chain), self.id);
        future_to_promise(async move {
            let state = chain.public_state(id).await.map_err(rejected)?;
            Ok(to_js(&Presented::Bytes(state)))
        })
    }

    /// The unshielded token this contract mints under `domainSep`.
    #[wasm_bindgen(js_name = mintedToken)]
    pub fn minted_token(&self, domain_sep: &[u8]) -> Result<Promise, JsValue> {
        let domain_sep = <[u8; 32]>::try_from(domain_sep).map_err(|_| {
            error(format!(
                "a domain separator is 32 bytes, not {}",
                domain_sep.len()
            ))
        })?;
        let (chain, id) = (Arc::clone(&self.chain), self.id);
        Ok(future_to_promise(async move {
            let token = chain.minted_token(id, domain_sep).await.map_err(rejected)?;
            Ok(to_js(&moonproof_testkit::present::token(token)))
        }))
    }

    /// Whether `secret` (bytes, UTF-8 text or an integer) shows in the
    /// contract's public state.
    pub fn exposes(&self, secret: &JsValue) -> Result<Promise, JsValue> {
        let secret = shared::secret(from_js(secret)?).map_err(error)?;
        let (chain, id) = (Arc::clone(&self.chain), self.id);
        Ok(future_to_promise(async move {
            let state = chain.public_state(id).await.map_err(rejected)?;
            moonproof_testkit::expect::exposes(&state, &secret)
                .map(JsValue::from_bool)
                .map_err(error)
        }))
    }

    /// Remove `circuit`'s verifier key, as the maintenance authority.
    #[wasm_bindgen(js_name = removeVerifierKey)]
    pub fn remove_verifier_key(&self, circuit: String) -> Promise {
        let (chain, id) = (Arc::clone(&self.chain), self.id);
        future_to_promise(async move {
            let landed = chain
                .remove_verifier_key(id, &circuit)
                .await
                .map_err(rejected)?;
            Ok(to_js(&shared::landed(landed.as_ref())))
        })
    }

    /// Insert `key` as `circuit`'s verifier key, as the maintenance
    /// authority.
    #[wasm_bindgen(js_name = insertVerifierKey)]
    pub fn insert_verifier_key(&self, circuit: String, key: Vec<u8>) -> Promise {
        let (chain, id) = (Arc::clone(&self.chain), self.id);
        future_to_promise(async move {
            let landed = chain
                .insert_verifier_key(id, &circuit, &key)
                .await
                .map_err(rejected)?;
            Ok(to_js(&shared::landed(landed.as_ref())))
        })
    }

    /// Make the holder of the 32-byte signing `key` the sole maintenance
    /// authority.
    #[wasm_bindgen(js_name = replaceAuthority)]
    pub fn replace_authority(&self, key: &[u8]) -> Result<Promise, JsValue> {
        let key = <[u8; 32]>::try_from(key)
            .map_err(|_| error(format!("a signing key is 32 bytes, not {}", key.len())))?;
        let (chain, id) = (Arc::clone(&self.chain), self.id);
        Ok(future_to_promise(async move {
            let landed = chain.replace_authority(id, key).await.map_err(rejected)?;
            Ok(to_js(&shared::landed(landed.as_ref())))
        }))
    }
}

/// The `Error` a revert rejects with, carrying `contract`, `circuit` and
/// `reason` so a test matches the assertion's own message.
fn revert_error(revert: &shared::Revert) -> JsValue {
    let error = js_sys::Error::new(&revert.message());
    for (key, value) in [
        ("contract", &revert.contract),
        ("circuit", &revert.circuit),
        ("reason", &revert.reason),
    ] {
        // Setting a property on a fresh Error cannot fail.
        let _ = Reflect::set(&error, &JsValue::from_str(key), &JsValue::from_str(value));
    }
    error.into()
}

/// What a circuit call returned and did.
#[wasm_bindgen]
pub struct Receipt {
    outcome: CallOutcome,
    result_type: TypeDescriptor,
}

#[wasm_bindgen]
impl Receipt {
    /// The circuit's return value, shaped by its declared type.
    #[wasm_bindgen(getter)]
    pub fn result(&self) -> Result<JsValue, JsValue> {
        present::typed(&self.outcome.result, &self.result_type)
            .map(|shown| to_js(&shown))
            .map_err(rejected)
    }

    /// What it claimed and moved, as the ledger checks it.
    #[wasm_bindgen(getter)]
    pub fn effects(&self) -> JsValue {
        to_js(&moonproof_testkit::present::effects(&self.outcome.effects))
    }

    #[wasm_bindgen(getter)]
    pub fn events(&self) -> JsValue {
        to_js(&shared::events(&self.outcome))
    }

    #[wasm_bindgen(getter, js_name = balanceChanges)]
    pub fn balance_changes(&self) -> JsValue {
        to_js(&shared::balance_changes(&self.outcome))
    }

    /// Each call it made to another contract, in order.
    #[wasm_bindgen(getter)]
    pub fn calls(&self) -> JsValue {
        to_js(&shared::calls(&self.outcome))
    }

    /// Everything the call puts on chain, serialized.
    #[wasm_bindgen(getter, js_name = publicData)]
    pub fn public_data(&self) -> Vec<u8> {
        self.outcome.public_data.clone()
    }

    /// The transaction that carried the call, on a network.
    #[wasm_bindgen(getter, js_name = txHash)]
    pub fn tx_hash(&self) -> Option<String> {
        self.outcome.submitted.as_ref().map(|s| s.tx_hash.clone())
    }

    #[wasm_bindgen(getter, js_name = blockHeight)]
    pub fn block_height(&self) -> JsValue {
        self.outcome
            .submitted
            .as_ref()
            .map_or(JsValue::UNDEFINED, |s| {
                to_js(&Presented::whole(u128::from(s.block_height)))
            })
    }

    /// How much the call moved `holder`'s balance of `token` (NIGHT by
    /// default).
    #[wasm_bindgen(js_name = balanceChange)]
    pub fn balance_change(&self, holder: &JsValue, token: &JsValue) -> Result<JsValue, JsValue> {
        let (holder, token) = (self::holder(holder)?, self::token(token)?);
        Ok(to_js(&Presented::signed_big(
            self.outcome.balance_change(holder, token),
        )))
    }

    /// Whether the call emitted an event of that kind or tag.
    pub fn emitted(&self, event: &JsValue) -> Result<bool, JsValue> {
        let event = shared::event(from_js(event)?).map_err(error)?;
        Ok(self.outcome.emitted(&event))
    }

    /// Whether `secret` shows in what the call put on chain.
    pub fn exposes(&self, secret: &JsValue) -> Result<bool, JsValue> {
        let secret = shared::secret(from_js(secret)?).map_err(error)?;
        self.outcome.exposes(&secret).map_err(error)
    }
}
