#![allow(clippy::needless_pass_by_value)]

//! Unified `Chain` / `Contract` / `Artifact` / `Receipt` / `Account`
//! surface for Flutter & Dart applications and tests.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

use flutter_rust_bridge::frb;
use moonproof_runtime_ir::RuntimeValue as IrValue;
use moonproof_testkit::expect::Secret;
use moonproof_testkit::{
    Account as TkAccount, Artifact as TkArtifact, BalanceChange as TkBalanceChange,
    Batch as TkBatch, CallEffects as TkCallEffects, CallOutcome, ContractChain, ContractId,
    Coverage, Event as TkEvent, Holder as TkHolder, Project, Snapshot as TkSnapshot, Submitted,
    Token as TkToken,
};

fn process_coverage() -> &'static Arc<Coverage> {
    static COV: OnceLock<Arc<Coverage>> = OnceLock::new();
    COV.get_or_init(|| Arc::new(Coverage::default()))
}

fn coverage_dir_from_env() -> Option<PathBuf> {
    std::env::var("MOONPROOF_COVERAGE_OUT")
        .ok()
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

fn maybe_flush_env_coverage() {
    if let Some(dir) = coverage_dir_from_env() {
        let _ = process_coverage().write_to(&dir);
    }
}

fn build_project(dir: Option<&Path>) -> anyhow::Result<Arc<Project>> {
    let project = match dir {
        Some(path) => Project::from_dir(path)?,
        None => Project::from_working_directory()?,
    };
    let project = if coverage_dir_from_env().is_some() {
        project.with_coverage(Arc::clone(process_coverage()))
    } else {
        project
    };
    Ok(Arc::new(project))
}

/// Canonical NIGHT token type string (64 zero hex digits).
#[frb(sync)]
pub fn night_token() -> String {
    TkToken::NIGHT.to_string()
}

/// Flush accumulated circuit coverage to `dir` (or `MOONPROOF_COVERAGE_OUT`).
#[frb(sync)]
pub fn flush_coverage(dir: Option<String>) -> anyhow::Result<()> {
    let target = dir
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .or_else(coverage_dir_from_env);
    if let Some(path) = target {
        process_coverage().write_to(&path)?;
    }
    Ok(())
}

// ===========================================================================
// RuntimeValue — Dart-friendly value representation
// ===========================================================================

/// Runtime value crossing the Dart/Rust boundary.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RuntimeValue {
    Null,
    Bool {
        value: bool,
    },
    /// Arbitrary-width integer encoded in decimal (preserves full 128-bit range).
    Int {
        value: String,
    },
    Bytes {
        value: Vec<u8>,
    },
    Str {
        value: String,
    },
    Array {
        items: Vec<RuntimeValue>,
    },
    Object {
        entries: Vec<RuntimeValueEntry>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RuntimeValueEntry {
    pub key: String,
    pub value: RuntimeValue,
}

impl From<IrValue> for RuntimeValue {
    fn from(v: IrValue) -> Self {
        match v {
            IrValue::Null => Self::Null,
            IrValue::Bool(value) => Self::Bool { value },
            IrValue::Int(i) => Self::Int {
                value: i.to_string(),
            },
            IrValue::Bytes(value) => Self::Bytes { value },
            IrValue::String(value) => Self::Str { value },
            IrValue::Array(items) => Self::Array {
                items: items.into_iter().map(Into::into).collect(),
            },
            IrValue::Object(map) => Self::Object {
                entries: map
                    .into_iter()
                    .map(|(key, value)| RuntimeValueEntry {
                        key,
                        value: value.into(),
                    })
                    .collect(),
            },
        }
    }
}

fn into_ir_value(v: RuntimeValue) -> anyhow::Result<IrValue> {
    Ok(match v {
        RuntimeValue::Null => IrValue::Null,
        RuntimeValue::Bool { value } => IrValue::Bool(value),
        RuntimeValue::Int { value } => {
            let n = value
                .parse::<i128>()
                .map_err(|e| anyhow::anyhow!("invalid integer `{value}`: {e}"))?;
            IrValue::Int(n)
        }
        RuntimeValue::Bytes { value } => IrValue::Bytes(value),
        RuntimeValue::Str { value } => IrValue::String(value),
        RuntimeValue::Array { items } => {
            let mut out = Vec::with_capacity(items.len());
            for item in items {
                out.push(into_ir_value(item)?);
            }
            IrValue::Array(out)
        }
        RuntimeValue::Object { entries } => {
            let mut out = BTreeMap::new();
            for entry in entries {
                out.insert(entry.key, into_ir_value(entry.value)?);
            }
            IrValue::Object(out)
        }
    })
}

fn pack_args(args: Vec<RuntimeValue>) -> anyhow::Result<IrValue> {
    match args.len() {
        0 => Ok(IrValue::Null),
        1 => into_ir_value(args.into_iter().next().expect("len == 1")),
        _ => {
            let mut out = Vec::with_capacity(args.len());
            for item in args {
                out.push(into_ir_value(item)?);
            }
            Ok(IrValue::Array(out))
        }
    }
}

// ===========================================================================
// Value records
// ===========================================================================

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Account {
    pub name: String,
    pub coin_public_key_hex: String,
    pub user_address_hex: String,
}

impl From<&TkAccount> for Account {
    fn from(a: &TkAccount) -> Self {
        Self {
            name: a.name().to_owned(),
            coin_public_key_hex: hex::encode(a.coin_public_key().0),
            user_address_hex: hex::encode(a.user_address()),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HolderRef {
    User { address: String },
    Contract { address: String },
}

impl HolderRef {
    fn to_tk(&self) -> anyhow::Result<TkHolder> {
        match self {
            Self::User { address } => Ok(TkHolder::User(
                moonproof_testkit::bytes32(address).map_err(|e| anyhow::anyhow!("{e}"))?,
            )),
            Self::Contract { address } => Ok(TkHolder::Contract(
                moonproof_testkit::bytes32(address).map_err(|e| anyhow::anyhow!("{e}"))?,
            )),
        }
    }
}

impl From<TkHolder> for HolderRef {
    fn from(h: TkHolder) -> Self {
        match h {
            TkHolder::User(bytes) => Self::User {
                address: hex::encode(bytes),
            },
            TkHolder::Contract(bytes) => Self::Contract {
                address: hex::encode(bytes),
            },
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BalanceChange {
    pub holder: HolderRef,
    pub token: String,
    pub delta: String,
}

impl From<&TkBalanceChange> for BalanceChange {
    fn from(b: &TkBalanceChange) -> Self {
        Self {
            holder: b.holder.into(),
            token: b.token.to_string(),
            delta: b.delta.to_string(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ContractEvent {
    pub contract: String,
    pub version: u32,
    pub tag: u32,
    pub kind: Option<String>,
    pub data: Vec<Vec<u8>>,
}

impl From<&TkEvent> for ContractEvent {
    fn from(e: &TkEvent) -> Self {
        Self {
            contract: hex::encode(e.contract),
            version: e.version,
            tag: e.tag,
            kind: e.kind().map(str::to_owned),
            data: e.data.clone(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CallEffects {
    pub claimed_nullifiers: Vec<Vec<u8>>,
    pub claimed_shielded_receives: Vec<Vec<u8>>,
    pub claimed_shielded_spends: Vec<Vec<u8>>,
    pub claimed_contract_calls: usize,
    pub claimed_unshielded_spends: usize,
    pub minted_shielded: usize,
    pub minted_unshielded: usize,
}

impl From<&TkCallEffects> for CallEffects {
    fn from(e: &TkCallEffects) -> Self {
        Self {
            claimed_nullifiers: e.claimed_nullifiers.iter().map(|b| b.to_vec()).collect(),
            claimed_shielded_receives: e
                .claimed_shielded_receives
                .iter()
                .map(|b| b.to_vec())
                .collect(),
            claimed_shielded_spends: e
                .claimed_shielded_spends
                .iter()
                .map(|b| b.to_vec())
                .collect(),
            claimed_contract_calls: e.claimed_contract_calls.len(),
            claimed_unshielded_spends: e.claimed_unshielded_spends.len(),
            minted_shielded: e.shielded_mints.len(),
            minted_unshielded: e.unshielded_mints.len(),
        }
    }
}

#[derive(Debug)]
struct RejectingWitnesses;

impl moonproof_runtime::witnesses::Witnesses for RejectingWitnesses {
    fn invoke(
        &self,
        witness_name: &str,
        _args: &IrValue,
        _private_state: &IrValue,
    ) -> moonproof_runtime::IrResult<moonproof_runtime::witnesses::WitnessResult> {
        Err(moonproof_runtime::IrDriverError::Witness(format!(
            "contract invoked witness `{witness_name}` but no witnesses were supplied"
        )))
    }
}

fn no_witnesses() -> moonproof_testkit::Witnesses {
    Arc::new(RejectingWitnesses)
}

#[frb(ignore)]
#[derive(Debug)]
struct SharedWitnessMap {
    values: std::sync::RwLock<HashMap<String, IrValue>>,
}

impl moonproof_runtime::witnesses::Witnesses for SharedWitnessMap {
    fn invoke(
        &self,
        witness_name: &str,
        _args: &IrValue,
        private_state: &IrValue,
    ) -> moonproof_runtime::IrResult<moonproof_runtime::witnesses::WitnessResult> {
        let guard = self.values.read().map_err(|_| {
            moonproof_runtime::IrDriverError::Witness("witness store lock poisoned".to_owned())
        })?;
        let Some(value) = guard.get(witness_name) else {
            return Err(moonproof_runtime::IrDriverError::Witness(format!(
                "witness `{witness_name}` not set in WitnessStore"
            )));
        };
        Ok(moonproof_runtime::witnesses::WitnessResult {
            observed: value.clone(),
            next_private_state: private_state.clone(),
        })
    }
}

/// Thread-safe, mutable off-chain witness store shared with deployed or joined
/// contracts. Call [`WitnessStore::set`] before a circuit call/prove and
/// [`WitnessStore::clear`] immediately afterward so private inputs never linger.
#[frb(opaque)]
pub struct WitnessStore {
    inner: Arc<SharedWitnessMap>,
}

/// Create an empty [`WitnessStore`].
#[frb(sync)]
pub fn witness_store_new() -> WitnessStore {
    WitnessStore {
        inner: Arc::new(SharedWitnessMap {
            values: std::sync::RwLock::new(HashMap::new()),
        }),
    }
}

impl WitnessStore {
    /// Stage a single witness value by Compact witness name.
    #[frb(sync)]
    pub fn set(&self, name: String, value: RuntimeValue) -> anyhow::Result<()> {
        let ir = into_ir_value(value)?;
        let mut guard = self
            .inner
            .values
            .write()
            .map_err(|_| anyhow::anyhow!("witness store lock poisoned"))?;
        guard.insert(name, ir);
        Ok(())
    }

    /// Stage multiple witness values atomically.
    #[frb(sync)]
    pub fn set_all(&self, entries: Vec<RuntimeValueEntry>) -> anyhow::Result<()> {
        let mut converted = Vec::with_capacity(entries.len());
        for entry in entries {
            converted.push((entry.key, into_ir_value(entry.value)?));
        }
        let mut guard = self
            .inner
            .values
            .write()
            .map_err(|_| anyhow::anyhow!("witness store lock poisoned"))?;
        for (k, v) in converted {
            guard.insert(k, v);
        }
        Ok(())
    }

    /// Remove a single staged witness value.
    #[frb(sync)]
    pub fn remove(&self, name: String) -> anyhow::Result<()> {
        let mut guard = self
            .inner
            .values
            .write()
            .map_err(|_| anyhow::anyhow!("witness store lock poisoned"))?;
        guard.remove(&name);
        Ok(())
    }

    /// Clear all staged witness values immediately.
    #[frb(sync)]
    pub fn clear(&self) -> anyhow::Result<()> {
        let mut guard = self
            .inner
            .values
            .write()
            .map_err(|_| anyhow::anyhow!("witness store lock poisoned"))?;
        guard.clear();
        Ok(())
    }

    fn as_witnesses(&self) -> moonproof_testkit::Witnesses {
        Arc::clone(&self.inner) as moonproof_testkit::Witnesses
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LandedTx {
    pub tx_hash: String,
    pub block_height: u64,
}

impl From<Submitted> for LandedTx {
    fn from(s: Submitted) -> Self {
        Self {
            tx_hash: s.tx_hash,
            block_height: s.block_height,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct DeployOptions {
    pub account: Option<String>,
    pub args: Option<RuntimeValue>,
    pub private_state: Option<RuntimeValue>,
}

fn parse_token(s: Option<&str>) -> anyhow::Result<TkToken> {
    match s {
        None | Some("") => Ok(TkToken::NIGHT),
        Some(raw) => raw.parse().map_err(|e| anyhow::anyhow!("{e}")),
    }
}

fn parse_u128(label: &str, s: &str) -> anyhow::Result<u128> {
    s.parse::<u128>()
        .map_err(|e| anyhow::anyhow!("invalid {label} `{s}`: {e}"))
}

// ===========================================================================
// Artifact
// ===========================================================================

#[frb(opaque)]
pub struct Artifact {
    inner: TkArtifact,
}

#[frb(sync)]
pub fn load_artifact(path: String) -> anyhow::Result<Artifact> {
    let inner = TkArtifact::load(Path::new(&path))?;
    Ok(Artifact { inner })
}

#[frb(sync)]
#[expect(
    clippy::implicit_hasher,
    reason = "flutter_rust_bridge cannot export functions generic over the hasher"
)]
pub fn artifact_from_bytes(
    name: String,
    runtime_ir: Vec<u8>,
    verifier_keys: HashMap<String, Vec<u8>>,
) -> anyhow::Result<Artifact> {
    let inner = TkArtifact::from_bytes(&name, &runtime_ir, verifier_keys)?;
    Ok(Artifact { inner })
}

impl Artifact {
    #[frb(sync)]
    pub fn name(&self) -> String {
        self.inner.name().to_owned()
    }

    #[frb(sync)]
    pub fn circuits(&self) -> Vec<String> {
        self.inner
            .circuits()
            .iter()
            .filter(|c| c.exported)
            .map(|c| c.name.clone())
            .collect()
    }

    #[frb(sync)]
    pub fn provable_circuits(&self) -> Vec<String> {
        self.inner
            .circuits()
            .iter()
            .filter(|c| c.exported && c.proof)
            .map(|c| c.name.clone())
            .collect()
    }

    #[frb(sync)]
    pub fn ledger_fields(&self) -> Vec<String> {
        self.inner
            .ledger_fields()
            .iter()
            .map(|f| f.name.clone())
            .collect()
    }

    #[frb(sync)]
    pub fn witnesses(&self) -> Vec<String> {
        self.inner
            .witnesses()
            .iter()
            .map(|w| w.name.clone())
            .collect()
    }
}

// ===========================================================================
// Receipt
// ===========================================================================

#[frb(opaque)]
pub struct Receipt {
    outcome: CallOutcome,
}

impl Receipt {
    #[frb(sync)]
    pub fn result(&self) -> RuntimeValue {
        self.outcome.result.clone().into()
    }

    #[frb(sync)]
    pub fn effects(&self) -> CallEffects {
        (&self.outcome.effects).into()
    }

    #[frb(sync)]
    pub fn events(&self) -> Vec<ContractEvent> {
        self.outcome.events.iter().map(Into::into).collect()
    }

    #[frb(sync)]
    pub fn balance_changes(&self) -> Vec<BalanceChange> {
        self.outcome
            .balance_changes
            .iter()
            .map(Into::into)
            .collect()
    }

    #[frb(sync)]
    pub fn public_data(&self) -> Vec<u8> {
        self.outcome.public_data.clone()
    }

    #[frb(sync)]
    pub fn tx_hash(&self) -> Option<String> {
        self.outcome.submitted.as_ref().map(|s| s.tx_hash.clone())
    }

    #[frb(sync)]
    pub fn block_height(&self) -> Option<u64> {
        self.outcome.submitted.as_ref().map(|s| s.block_height)
    }

    #[frb(sync)]
    pub fn exposes_bytes(&self, secret: Vec<u8>) -> anyhow::Result<bool> {
        self.outcome
            .exposes(&Secret::Bytes(secret))
            .map_err(|e| anyhow::anyhow!("{e}"))
    }

    #[frb(sync)]
    pub fn exposes_string(&self, secret: String) -> anyhow::Result<bool> {
        self.outcome
            .exposes(&Secret::Text(secret))
            .map_err(|e| anyhow::anyhow!("{e}"))
    }

    #[frb(sync)]
    pub fn exposes_int(&self, secret: String) -> anyhow::Result<bool> {
        let n = parse_u128("secret int", &secret)?;
        self.outcome
            .exposes(&Secret::Integer(n))
            .map_err(|e| anyhow::anyhow!("{e}"))
    }
}

// ===========================================================================
// Chain & Contract
// ===========================================================================

#[frb(opaque)]
pub struct Chain {
    project: Arc<Project>,
    inner: Arc<dyn ContractChain>,
}

impl Drop for Chain {
    fn drop(&mut self) {
        maybe_flush_env_coverage();
    }
}

/// Open a fresh in-process simulator resolved from CWD or `MOONPROOF_PROJECT_ROOT`.
#[frb(sync)]
pub fn simulator() -> anyhow::Result<Chain> {
    let project = build_project(None)?;
    let inner: Arc<dyn ContractChain> = Arc::new(project.simulator());
    Ok(Chain { project, inner })
}

/// Open a fresh in-process simulator rooted at `project_root`.
#[frb(sync)]
pub fn simulator_at(project_root: String) -> anyhow::Result<Chain> {
    let project = build_project(Some(Path::new(&project_root)))?;
    let inner: Arc<dyn ContractChain> = Arc::new(project.simulator());
    Ok(Chain { project, inner })
}

/// Open a standalone in-process simulator without requiring `moonproof.toml`
/// on disk (ideal for mobile/desktop Flutter apps using embedded contract IR).
#[frb(sync)]
pub fn simulator_standalone() -> Chain {
    let project = Arc::new(Project::standalone());
    let inner: Arc<dyn ContractChain> = Arc::new(project.simulator());
    Chain { project, inner }
}

/// Connect asynchronously to a configured network.
#[frb]
pub async fn connect(network: Option<String>, wallet: Option<String>) -> anyhow::Result<Chain> {
    let project = build_project(None)?;
    let inner: Arc<dyn ContractChain> = project
        .connect(network.as_deref(), wallet.as_deref(), None)
        .await?;
    Ok(Chain { project, inner })
}

/// Connect asynchronously to a configured network rooted at `project_root`.
#[frb]
pub async fn connect_at(
    project_root: String,
    network: Option<String>,
    wallet: Option<String>,
) -> anyhow::Result<Chain> {
    let project = build_project(Some(Path::new(&project_root)))?;
    let inner: Arc<dyn ContractChain> = project
        .connect(network.as_deref(), wallet.as_deref(), None)
        .await?;
    Ok(Chain { project, inner })
}

/// Explicit Midnight network endpoints for programmatic connection without a
/// `moonproof.toml` or local CLI keystore (for Flutter mobile/desktop apps).
#[derive(Clone, PartialEq, Eq)]
pub struct NetworkEndpointConfig {
    pub indexer_uri: String,
    pub node_ws_url: String,
    pub network_id: String,
    pub proof_server_url: Option<String>,
    pub wallet_mnemonic: Option<String>,
    pub wallet_seed_hex: Option<String>,
}

impl std::fmt::Debug for NetworkEndpointConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NetworkEndpointConfig")
            .field("indexer_uri", &self.indexer_uri)
            .field("node_ws_url", &self.node_ws_url)
            .field("network_id", &self.network_id)
            .field("proof_server_url", &self.proof_server_url)
            .field(
                "has_wallet",
                &(self.wallet_mnemonic.is_some() || self.wallet_seed_hex.is_some()),
            )
            .finish()
    }
}

/// Connect directly to an explicit Midnight network endpoint using a mnemonic
/// or hex seed without requiring `moonproof.toml` or a local CLI keystore.
#[frb]
pub async fn connect_endpoint(config: NetworkEndpointConfig) -> anyhow::Result<Chain> {
    let seed = if let Some(phrase) = config
        .wallet_mnemonic
        .as_deref()
        .filter(|s| !s.trim().is_empty())
    {
        moonproof_dapp::keystore::seed_from_mnemonic(phrase)?
    } else if let Some(seed_hex) = config
        .wallet_seed_hex
        .as_deref()
        .filter(|s| !s.trim().is_empty())
    {
        moonproof_dapp::keystore::seed_from_hex(seed_hex)?
    } else {
        anyhow::bail!("wallet_mnemonic or wallet_seed_hex is required to connect");
    };
    let project = Arc::new(Project::standalone());
    let inner: Arc<dyn ContractChain> = project
        .connect_endpoint(
            config.indexer_uri,
            config.node_ws_url,
            config.network_id,
            config.proof_server_url,
            &seed,
        )
        .await?;
    Ok(Chain { project, inner })
}

/// Open the chain selected by `MOONPROOF_CHAIN` (`simulator` by default).
#[frb]
pub async fn chain_from_env() -> anyhow::Result<Chain> {
    let chain = std::env::var("MOONPROOF_CHAIN")
        .ok()
        .filter(|v| !v.is_empty());
    match chain.as_deref() {
        None | Some("simulator") => simulator(),
        Some(network) => connect(Some(network.to_owned()), None).await,
    }
}

impl Chain {
    async fn deploy_impl(
        &self,
        artifact: TkArtifact,
        options: DeployOptions,
        witnesses: moonproof_testkit::Witnesses,
    ) -> anyhow::Result<Contract> {
        let account = match options.account.as_deref() {
            Some(name) => self.project.account_on(self.inner.as_ref(), name)?,
            None => self.project.default_account(self.inner.as_ref())?,
        };
        let args = match options.args {
            Some(v) => into_ir_value(v)?,
            None => IrValue::Null,
        };
        let private_state = match options.private_state {
            Some(v) => into_ir_value(v)?,
            None => IrValue::Null,
        };
        let id = self
            .inner
            .deploy(&artifact, args, witnesses, private_state, &account)
            .await?;
        let address = self.inner.address(id).await?;
        let holder = self.inner.holder(id).await?.into();
        Ok(Contract {
            project: Arc::clone(&self.project),
            chain: Arc::clone(&self.inner),
            id,
            name: artifact.name().to_owned(),
            address,
            holder,
            account,
        })
    }

    async fn join_impl(
        &self,
        artifact: TkArtifact,
        address_hex: &str,
        private_state: Option<RuntimeValue>,
        witnesses: moonproof_testkit::Witnesses,
    ) -> anyhow::Result<Contract> {
        let address =
            moonproof_testkit::bytes32(address_hex).map_err(|e| anyhow::anyhow!("{e}"))?;
        let ps = match private_state {
            Some(v) => into_ir_value(v)?,
            None => IrValue::Null,
        };
        let id = self.inner.join(&artifact, address, witnesses, ps).await?;
        let addr_str = self.inner.address(id).await?;
        let holder = self.inner.holder(id).await?.into();
        let account = self.project.default_account(self.inner.as_ref())?;
        Ok(Contract {
            project: Arc::clone(&self.project),
            chain: Arc::clone(&self.inner),
            id,
            name: artifact.name().to_owned(),
            address: addr_str,
            holder,
            account,
        })
    }

    #[frb(sync)]
    pub fn kind(&self) -> String {
        self.inner.kind().to_owned()
    }

    #[frb(sync)]
    pub fn account(&self, name: String) -> anyhow::Result<Account> {
        let acc = self.project.account_on(self.inner.as_ref(), &name)?;
        Ok((&acc).into())
    }

    #[frb(sync)]
    pub fn holder_for_account(&self, name: String) -> anyhow::Result<HolderRef> {
        let acc = self.project.account_on(self.inner.as_ref(), &name)?;
        Ok(HolderRef::User {
            address: hex::encode(acc.user_address()),
        })
    }

    #[frb]
    pub async fn deploy(&self, contract: String) -> anyhow::Result<Contract> {
        let artifact = self.project.artifact(&contract)?;
        self.deploy_impl(artifact, DeployOptions::default(), no_witnesses())
            .await
    }

    #[frb]
    pub async fn deploy_with(
        &self,
        contract: String,
        options: DeployOptions,
    ) -> anyhow::Result<Contract> {
        let artifact = self.project.artifact(&contract)?;
        self.deploy_impl(artifact, options, no_witnesses()).await
    }

    #[frb]
    pub async fn deploy_with_witnesses(
        &self,
        contract: String,
        options: DeployOptions,
        witnesses: &WitnessStore,
    ) -> anyhow::Result<Contract> {
        let artifact = self.project.artifact(&contract)?;
        self.deploy_impl(artifact, options, witnesses.as_witnesses())
            .await
    }

    #[frb]
    pub async fn deploy_artifact(&self, artifact: &Artifact) -> anyhow::Result<Contract> {
        self.deploy_impl(
            artifact.inner.clone(),
            DeployOptions::default(),
            no_witnesses(),
        )
        .await
    }

    #[frb]
    pub async fn deploy_artifact_with(
        &self,
        artifact: &Artifact,
        options: DeployOptions,
    ) -> anyhow::Result<Contract> {
        self.deploy_impl(artifact.inner.clone(), options, no_witnesses())
            .await
    }

    #[frb]
    pub async fn deploy_artifact_with_witnesses(
        &self,
        artifact: &Artifact,
        options: DeployOptions,
        witnesses: &WitnessStore,
    ) -> anyhow::Result<Contract> {
        self.deploy_impl(artifact.inner.clone(), options, witnesses.as_witnesses())
            .await
    }

    #[frb]
    pub async fn join(
        &self,
        contract: String,
        address: String,
        private_state: Option<RuntimeValue>,
    ) -> anyhow::Result<Contract> {
        let artifact = self.project.artifact(&contract)?;
        self.join_impl(artifact, &address, private_state, no_witnesses())
            .await
    }

    #[frb]
    pub async fn join_with_witnesses(
        &self,
        contract: String,
        address: String,
        private_state: Option<RuntimeValue>,
        witnesses: &WitnessStore,
    ) -> anyhow::Result<Contract> {
        let artifact = self.project.artifact(&contract)?;
        self.join_impl(artifact, &address, private_state, witnesses.as_witnesses())
            .await
    }

    #[frb]
    pub async fn join_artifact(
        &self,
        artifact: &Artifact,
        address: String,
        private_state: Option<RuntimeValue>,
    ) -> anyhow::Result<Contract> {
        self.join_impl(
            artifact.inner.clone(),
            &address,
            private_state,
            no_witnesses(),
        )
        .await
    }

    #[frb]
    pub async fn join_artifact_with_witnesses(
        &self,
        artifact: &Artifact,
        address: String,
        private_state: Option<RuntimeValue>,
        witnesses: &WitnessStore,
    ) -> anyhow::Result<Contract> {
        self.join_impl(
            artifact.inner.clone(),
            &address,
            private_state,
            witnesses.as_witnesses(),
        )
        .await
    }

    #[frb]
    pub async fn fund(
        &self,
        holder: HolderRef,
        amount: String,
        token: Option<String>,
    ) -> anyhow::Result<()> {
        let h = holder.to_tk()?;
        let amt = parse_u128("amount", &amount)?;
        let tok = parse_token(token.as_deref())?;
        self.inner.fund(h, tok, amt).await?;
        Ok(())
    }

    #[frb]
    pub async fn balance(
        &self,
        holder: HolderRef,
        token: Option<String>,
    ) -> anyhow::Result<String> {
        let h = holder.to_tk()?;
        let tok = parse_token(token.as_deref())?;
        Ok(self.inner.balance(h, tok).await?.to_string())
    }

    #[frb]
    pub async fn now(&self) -> anyhow::Result<u64> {
        Ok(self.inner.now().await?)
    }

    #[frb]
    pub async fn advance(&self, seconds: u64) -> anyhow::Result<()> {
        self.inner.advance(seconds).await?;
        Ok(())
    }

    #[frb]
    pub async fn snapshot(&self) -> anyhow::Result<u64> {
        Ok(self.inner.snapshot().await?.id())
    }

    #[frb]
    pub async fn revert(&self, snapshot_id: u64) -> anyhow::Result<()> {
        self.inner.revert(TkSnapshot::from_id(snapshot_id)).await?;
        Ok(())
    }

    #[frb]
    pub async fn begin_batch(&self) -> anyhow::Result<u64> {
        Ok(self.inner.begin_batch().await?.id())
    }

    #[frb]
    pub async fn commit_batch(&self, batch_id: u64) -> anyhow::Result<Option<LandedTx>> {
        let landed = self.inner.commit_batch(TkBatch::from_id(batch_id)).await?;
        Ok(landed.map(Into::into))
    }

    #[frb]
    pub async fn abort_batch(&self, batch_id: u64) -> anyhow::Result<()> {
        self.inner.abort_batch(TkBatch::from_id(batch_id)).await?;
        Ok(())
    }
}

#[frb(opaque)]
pub struct Contract {
    project: Arc<Project>,
    chain: Arc<dyn ContractChain>,
    id: ContractId,
    name: String,
    address: String,
    holder: HolderRef,
    account: TkAccount,
}

impl Contract {
    #[frb(sync)]
    pub fn name(&self) -> String {
        self.name.clone()
    }

    #[frb(sync)]
    pub fn address(&self) -> String {
        self.address.clone()
    }

    #[frb(sync)]
    pub fn holder(&self) -> HolderRef {
        self.holder.clone()
    }

    #[frb(sync)]
    pub fn account(&self) -> Account {
        (&self.account).into()
    }

    #[frb(sync)]
    pub fn as_account(&self, name: String) -> anyhow::Result<Self> {
        let account = self.project.account_on(self.chain.as_ref(), &name)?;
        Ok(Self {
            project: Arc::clone(&self.project),
            chain: Arc::clone(&self.chain),
            id: self.id,
            name: self.name.clone(),
            address: self.address.clone(),
            holder: self.holder.clone(),
            account,
        })
    }

    #[frb]
    pub async fn call(
        &self,
        circuit: String,
        args: Vec<RuntimeValue>,
    ) -> anyhow::Result<RuntimeValue> {
        let receipt = self.tx(circuit, args).await?;
        Ok(receipt.result())
    }

    #[frb]
    pub async fn tx(&self, circuit: String, args: Vec<RuntimeValue>) -> anyhow::Result<Receipt> {
        let ir_args = pack_args(args)?;
        let outcome = self
            .chain
            .call(self.id, &circuit, ir_args, &self.account)
            .await?;
        Ok(Receipt { outcome })
    }

    /// Generate an unbalanced, ZK-proven transaction (`ProvenTx` tagged bytes)
    /// without balancing DUST fees or submitting to the node.
    #[frb]
    pub async fn prove(&self, circuit: String, args: Vec<RuntimeValue>) -> anyhow::Result<Vec<u8>> {
        let ir_args = pack_args(args)?;
        Ok(self
            .chain
            .prove_unbalanced(self.id, &circuit, ir_args, &self.account)
            .await?)
    }

    #[frb]
    pub async fn call_in_batch(
        &self,
        batch_id: u64,
        circuit: String,
        args: Vec<RuntimeValue>,
    ) -> anyhow::Result<Receipt> {
        let ir_args = pack_args(args)?;
        let batch = TkBatch::from_id(batch_id);
        let outcome = self
            .chain
            .call_in(&batch, self.id, &circuit, ir_args, &self.account)
            .await?;
        Ok(Receipt { outcome })
    }

    #[frb]
    pub async fn read(&self, field: String) -> anyhow::Result<RuntimeValue> {
        Ok(self.chain.read(self.id, &field).await?.into())
    }

    #[frb]
    pub async fn state(&self) -> anyhow::Result<RuntimeValue> {
        Ok(self.chain.ledger(self.id).await?.into())
    }

    #[frb]
    pub async fn private_state(&self) -> anyhow::Result<RuntimeValue> {
        Ok(self.chain.private_state(self.id).await?.into())
    }

    #[frb]
    pub async fn public_state(&self) -> anyhow::Result<Vec<u8>> {
        Ok(self.chain.public_state(self.id).await?)
    }

    #[frb]
    pub async fn minted_token(&self, domain_sep: Vec<u8>) -> anyhow::Result<String> {
        let sep: [u8; 32] = domain_sep.try_into().map_err(|v: Vec<u8>| {
            anyhow::anyhow!("domain_sep must be 32 bytes, got {}", v.len())
        })?;
        Ok(self.chain.minted_token(self.id, sep).await?.to_string())
    }

    #[frb]
    pub async fn merkle_path(
        &self,
        field: String,
        leaf: RuntimeValue,
        index: Option<u64>,
    ) -> anyhow::Result<Option<RuntimeValue>> {
        let ir_leaf = into_ir_value(leaf)?;
        let path = self
            .chain
            .merkle_path(self.id, &field, &ir_leaf, index)
            .await?;
        Ok(path.map(Into::into))
    }

    #[frb]
    pub async fn exposes_bytes(&self, secret: Vec<u8>) -> anyhow::Result<bool> {
        let state = self.public_state().await?;
        moonproof_testkit::expect::exposes(&state, &Secret::Bytes(secret))
            .map_err(|e| anyhow::anyhow!("{e}"))
    }

    #[frb]
    pub async fn exposes_string(&self, secret: String) -> anyhow::Result<bool> {
        let state = self.public_state().await?;
        moonproof_testkit::expect::exposes(&state, &Secret::Text(secret))
            .map_err(|e| anyhow::anyhow!("{e}"))
    }

    #[frb]
    pub async fn exposes_int(&self, secret: String) -> anyhow::Result<bool> {
        let n = parse_u128("secret int", &secret)?;
        let state = self.public_state().await?;
        moonproof_testkit::expect::exposes(&state, &Secret::Integer(n))
            .map_err(|e| anyhow::anyhow!("{e}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn counter_fixture_dir() -> PathBuf {
        let mut p = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        p.pop();
        p.push("test-fixtures/contracts/counter");
        p
    }

    #[tokio::test]
    async fn simulator_deploy_call_snapshot_and_batch() {
        let tmp = tempfile::tempdir().expect("tempdir");
        std::fs::write(
            tmp.path().join("moonproof.toml"),
            "[project]\nname = \"flutter_demo\"\n",
        )
        .expect("write config");

        let chain = simulator_at(tmp.path().display().to_string()).expect("simulator");
        assert_eq!(chain.kind(), "simulator");

        let artifact =
            load_artifact(counter_fixture_dir().display().to_string()).expect("load artifact");
        assert_eq!(artifact.name(), "counter");

        let counter = chain.deploy_artifact(&artifact).await.expect("deploy");
        assert_eq!(counter.name(), "counter");
        assert_eq!(
            counter.read("round".to_owned()).await.unwrap(),
            RuntimeValue::Int {
                value: "0".to_owned()
            }
        );

        counter
            .call("increment".to_owned(), vec![])
            .await
            .expect("increment");
        assert_eq!(
            counter.read("round".to_owned()).await.unwrap(),
            RuntimeValue::Int {
                value: "1".to_owned()
            }
        );

        let snap = chain.snapshot().await.expect("snapshot");
        counter
            .call("increment".to_owned(), vec![])
            .await
            .expect("inc 2");
        assert_eq!(
            counter.read("round".to_owned()).await.unwrap(),
            RuntimeValue::Int {
                value: "2".to_owned()
            }
        );
        chain.revert(snap).await.expect("revert");
        assert_eq!(
            counter.read("round".to_owned()).await.unwrap(),
            RuntimeValue::Int {
                value: "1".to_owned()
            }
        );

        let batch = chain.begin_batch().await.expect("begin batch");
        counter
            .call_in_batch(batch, "increment".to_owned(), vec![])
            .await
            .expect("call in batch");
        counter
            .call_in_batch(batch, "increment".to_owned(), vec![])
            .await
            .expect("call in batch 2");
        chain.commit_batch(batch).await.expect("commit batch");
        assert_eq!(
            counter.read("round".to_owned()).await.unwrap(),
            RuntimeValue::Int {
                value: "3".to_owned()
            }
        );
    }
}
