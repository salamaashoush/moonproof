//! Unified contract testing and scripting environment for every host
//! language (`Python`, `Go`, `Kotlin`/`Java`, `Swift`, `C#`, `Ruby`).
//!
//! Mirrors `@moonproof/node`'s `Chain` / `Contract` / `Artifact` /
//! `Receipt` surface over [`moonproof_testkit`], so tests and scripts
//! written in any supported language share the exact same mental model
//! as TypeScript and Rust:
//!
//! - [`simulator`] / [`simulator_at`] — in-process chain executing
//!   circuits directly against ledger state (milliseconds, no proofs or
//!   Docker).
//! - [`connect`] / [`connect_at`] — live network chain signing through
//!   a configured wallet.
//! - [`chain_from_env`] — honors `MOONPROOF_CHAIN` (`simulator` by
//!   default, or any configured network) so one test suite runs on both
//!   the simulator and a live devnet without code changes.
//! - [`load_artifact`] / [`artifact_from_bytes`] — compiled contract
//!   artifacts from `.compact`, `managed/<name>/`, `runtime-ir.cbor`,
//!   or raw bytes.
//! - Automatic circuit coverage tracking when `MOONPROOF_COVERAGE_OUT`
//!   is set by `moonproof test --coverage`.
//!
//! Methods are synchronous across the FFI boundary (driven on a shared
//! multi-threaded Tokio runtime) so every host language — including
//! Ruby, Go, `pytest`, `JUnit`, `XCTest`, and `xUnit` — gets the exact
//! same clean API without async-runtime boilerplate.

use std::collections::HashMap;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

use moonproof_runtime_ir::RuntimeValue as IrValue;
use moonproof_testkit::expect::{EventMatch, Secret};
use moonproof_testkit::{
    Account as TkAccount, Artifact as TkArtifact, BalanceChange as TkBalanceChange,
    Batch as TkBatch, CallEffects as TkCallEffects, CallOutcome, CalleeOutcome,
    ClaimedCall as TkClaimedCall, ContractChain, ContractId, Coverage, Error as TkError,
    Event as TkEvent, Holder as TkHolder, Project, Snapshot as TkSnapshot, Submitted,
    Token as TkToken,
};

use crate::runtime_value::{into_ir_value, RuntimeValue};
use crate::witnesses::{rejecting_witnesses, Witnesses, WitnessesAdapter};

// =====================================================================
// Shared Tokio runtime + process-wide circuit coverage
// =====================================================================

fn runtime() -> &'static tokio::runtime::Runtime {
    static RT: OnceLock<tokio::runtime::Runtime> = OnceLock::new();
    RT.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .expect("moonproof testkit tokio runtime")
    })
}

fn block_on<F>(fut: F) -> F::Output
where
    F: Future + Send,
    F::Output: Send,
{
    if tokio::runtime::Handle::try_current().is_ok() {
        std::thread::scope(|s| {
            s.spawn(|| runtime().block_on(fut))
                .join()
                .expect("testkit worker thread")
        })
    } else {
        runtime().block_on(fut)
    }
}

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

// =====================================================================
// Error enum — preserves moonproof_testkit::Error variants cleanly.
// Uses `details` instead of `message` to avoid Kotlin Throwable clashes.
// =====================================================================

#[derive(Debug, thiserror::Error, uniffi::Error)]
pub enum TestkitError {
    #[error("no contract named `{name}` in this project (declared: {declared})")]
    UnknownContract { name: String, declared: String },
    #[error("contract artifact not found at {path}: run `moonproof build` first")]
    MissingArtifact { path: String },
    #[error("loading contract `{name}`: {details}")]
    Load { name: String, details: String },
    #[error("account `{name}`: {details}")]
    Account { name: String, details: String },
    #[error("`{contract}` has no circuit `{circuit}` (circuits: {available})")]
    UnknownCircuit {
        contract: String,
        circuit: String,
        available: String,
    },
    #[error("`{contract}` has no ledger field `{field}` (fields: {available})")]
    UnknownField {
        contract: String,
        field: String,
        available: String,
    },
    #[error("deploying `{contract}`: {details}")]
    Deploy { contract: String, details: String },
    #[error("verifying `{contract}`: {details}")]
    Verify { contract: String, details: String },
    #[error("maintaining `{contract}`: {details}")]
    Maintenance { contract: String, details: String },
    #[error("joining `{contract}` at {address}: {details}")]
    Join {
        contract: String,
        address: String,
        details: String,
    },
    #[error("{contract}.{circuit} reverted: {reason}")]
    Reverted {
        contract: String,
        circuit: String,
        reason: String,
    },
    #[error("{contract}.{circuit} failed: {details}")]
    Call {
        contract: String,
        circuit: String,
        details: String,
    },
    #[error("reading `{contract}.{field}`: {details}")]
    Ledger {
        contract: String,
        field: String,
        details: String,
    },
    #[error("no contract {id} on this chain")]
    UnknownContractId { id: String },
    #[error("no batch {id} is open on this chain")]
    UnknownBatch { id: u64 },
    #[error("committing the batch: {details}")]
    Batch { details: String },
    #[error("no snapshot {id} on this chain")]
    UnknownSnapshot { id: u64 },
    #[error("{operation} is only available on the simulator; this chain is {chain_kind}")]
    Unsupported {
        operation: String,
        chain_kind: String,
    },
    #[error("configuration: {details}")]
    Config { details: String },
    #[error("network {network}: {details}")]
    Network { network: String, details: String },
    #[error("invalid argument: {details}")]
    InvalidArgument { details: String },
}

impl From<TkError> for TestkitError {
    fn from(err: TkError) -> Self {
        match err {
            TkError::UnknownContract { name, declared } => {
                Self::UnknownContract { name, declared }
            }
            TkError::MissingArtifact(path) => Self::MissingArtifact {
                path: path.display().to_string(),
            },
            TkError::Load { name, message } => Self::Load {
                name,
                details: message,
            },
            TkError::Account { name, message } => Self::Account {
                name,
                details: message,
            },
            TkError::UnknownCircuit {
                contract,
                circuit,
                available,
            } => Self::UnknownCircuit {
                contract,
                circuit,
                available,
            },
            TkError::UnknownField {
                contract,
                field,
                available,
            } => Self::UnknownField {
                contract,
                field,
                available,
            },
            TkError::Deploy { contract, message } => Self::Deploy {
                contract,
                details: message,
            },
            TkError::Verify { contract, message } => Self::Verify {
                contract,
                details: message,
            },
            TkError::Maintenance { contract, message } => Self::Maintenance {
                contract,
                details: message,
            },
            TkError::Join {
                contract,
                address,
                message,
            } => Self::Join {
                contract,
                address,
                details: message,
            },
            TkError::Reverted {
                contract,
                circuit,
                reason,
            } => Self::Reverted {
                contract,
                circuit,
                reason,
            },
            TkError::Call {
                contract,
                circuit,
                message,
            } => Self::Call {
                contract,
                circuit,
                details: message,
            },
            TkError::Ledger {
                contract,
                field,
                message,
            } => Self::Ledger {
                contract,
                field,
                details: message,
            },
            TkError::UnknownContractId(id) => Self::UnknownContractId { id },
            TkError::UnknownBatch(id) => Self::UnknownBatch { id },
            TkError::Batch(details) => Self::Batch { details },
            TkError::UnknownSnapshot(id) => Self::UnknownSnapshot { id },
            TkError::Unsupported { operation, chain } => Self::Unsupported {
                operation: operation.to_owned(),
                chain_kind: chain,
            },
            TkError::Config(details) => Self::Config { details },
            TkError::Network { network, message } => Self::Network {
                network,
                details: message,
            },
        }
    }
}

fn invalid_arg(details: impl Into<String>) -> TestkitError {
    TestkitError::InvalidArgument {
        details: details.into(),
    }
}

// =====================================================================
// Records and enums
// =====================================================================

/// A named party on a chain: public keys and bech32m address.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct ChainAccount {
    pub name: String,
    pub address: String,
    pub coin_public_key_hex: String,
    pub user_address_hex: String,
}

impl From<&TkAccount> for ChainAccount {
    fn from(account: &TkAccount) -> Self {
        Self {
            name: account.name().to_owned(),
            address: account.address().to_owned(),
            coin_public_key_hex: hex::encode(account.coin_public_key().0),
            user_address_hex: hex::encode(account.user_address()),
        }
    }
}

/// Who holds a balance: a user or a contract, identified by 64-char hex address.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum HolderRef {
    User { address: String },
    Contract { address: String },
}

impl From<TkHolder> for HolderRef {
    fn from(h: TkHolder) -> Self {
        match h {
            TkHolder::User(a) => Self::User {
                address: hex::encode(a),
            },
            TkHolder::Contract(a) => Self::Contract {
                address: hex::encode(a),
            },
        }
    }
}

impl TryFrom<HolderRef> for TkHolder {
    type Error = TestkitError;

    fn try_from(value: HolderRef) -> Result<Self, Self::Error> {
        match value {
            HolderRef::User { address } => {
                let bytes = moonproof_testkit::bytes32(&address).map_err(invalid_arg)?;
                Ok(Self::User(bytes))
            }
            HolderRef::Contract { address } => {
                let bytes = moonproof_testkit::bytes32(&address).map_err(invalid_arg)?;
                Ok(Self::Contract(bytes))
            }
        }
    }
}

/// A cross-contract call claimed in a circuit's effects.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct ClaimedCall {
    pub sequence: u64,
    pub address: String,
    pub entry_point: String,
}

/// Shielded or unshielded tokens minted under a domain separator.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct MintedAmount {
    pub domain_sep: String,
    pub amount: u64,
}

/// An unshielded input or output amount (decimal `u128` string).
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct TokenAmount {
    pub token: String,
    pub amount: String,
}

/// An unshielded payout to a user or contract (decimal `u128` string).
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct ClaimedSpend {
    pub token: String,
    pub recipient: HolderRef,
    pub amount: String,
}

/// What a call claimed and moved, as the ledger checks it.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct CallEffects {
    pub claimed_nullifiers: Vec<String>,
    pub claimed_shielded_receives: Vec<String>,
    pub claimed_shielded_spends: Vec<String>,
    pub claimed_contract_calls: Vec<ClaimedCall>,
    pub shielded_mints: Vec<MintedAmount>,
    pub unshielded_mints: Vec<MintedAmount>,
    pub unshielded_inputs: Vec<TokenAmount>,
    pub unshielded_outputs: Vec<TokenAmount>,
    pub claimed_unshielded_spends: Vec<ClaimedSpend>,
}

impl From<&TkCallEffects> for CallEffects {
    fn from(e: &TkCallEffects) -> Self {
        Self {
            claimed_nullifiers: e.claimed_nullifiers.iter().map(hex::encode).collect(),
            claimed_shielded_receives: e
                .claimed_shielded_receives
                .iter()
                .map(hex::encode)
                .collect(),
            claimed_shielded_spends: e.claimed_shielded_spends.iter().map(hex::encode).collect(),
            claimed_contract_calls: e
                .claimed_contract_calls
                .iter()
                .map(|c: &TkClaimedCall| ClaimedCall {
                    sequence: c.sequence,
                    address: hex::encode(c.address),
                    entry_point: hex::encode(c.entry_point),
                })
                .collect(),
            shielded_mints: e
                .shielded_mints
                .iter()
                .map(|(sep, amount)| MintedAmount {
                    domain_sep: hex::encode(sep),
                    amount: *amount,
                })
                .collect(),
            unshielded_mints: e
                .unshielded_mints
                .iter()
                .map(|(sep, amount)| MintedAmount {
                    domain_sep: hex::encode(sep),
                    amount: *amount,
                })
                .collect(),
            unshielded_inputs: e
                .unshielded_inputs
                .iter()
                .map(|(token, amount)| TokenAmount {
                    token: token.to_string(),
                    amount: amount.to_string(),
                })
                .collect(),
            unshielded_outputs: e
                .unshielded_outputs
                .iter()
                .map(|(token, amount)| TokenAmount {
                    token: token.to_string(),
                    amount: amount.to_string(),
                })
                .collect(),
            claimed_unshielded_spends: e
                .claimed_unshielded_spends
                .iter()
                .map(|(token, holder, amount)| ClaimedSpend {
                    token: token.to_string(),
                    recipient: (*holder).into(),
                    amount: amount.to_string(),
                })
                .collect(),
        }
    }
}

/// One holder's balance delta for a token (signed decimal `i128` string).
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct BalanceChange {
    pub holder: HolderRef,
    pub token: String,
    pub delta: String,
}

impl From<&TkBalanceChange> for BalanceChange {
    fn from(c: &TkBalanceChange) -> Self {
        Self {
            holder: c.holder.into(),
            token: c.token.to_string(),
            delta: c.delta.to_string(),
        }
    }
}

/// One event emitted by a circuit.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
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

/// One cross-contract call recorded in a receipt.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct CalleeCall {
    pub contract: String,
    pub circuit: String,
    pub effects: CallEffects,
}

impl From<&CalleeOutcome> for CalleeCall {
    fn from(c: &CalleeOutcome) -> Self {
        Self {
            contract: hex::encode(c.contract),
            circuit: c.circuit.clone(),
            effects: (&c.effects).into(),
        }
    }
}

/// Where a network transaction landed.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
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

/// Optional parameters when deploying a contract on a [`Chain`].
#[derive(Clone, Debug, Default, uniffi::Record)]
pub struct ChainDeployOptions {
    /// Named account to deploy as; defaults to `alice` on the simulator
    /// or the signing wallet on a network.
    pub account: Option<String>,
    /// Constructor arguments (`Null` when omitted).
    pub args: Option<RuntimeValue>,
    /// Initial private state for witnesses (`Null` when omitted).
    pub private_state: Option<RuntimeValue>,
}

// =====================================================================
// Artifact object
// =====================================================================

/// A compiled contract loaded from disk or raw bytes.
#[derive(uniffi::Object)]
pub struct Artifact {
    inner: TkArtifact,
}

#[uniffi::export]
impl Artifact {
    pub fn name(&self) -> String {
        self.inner.name().to_owned()
    }

    pub fn contract_dir(&self) -> String {
        self.inner.dir().display().to_string()
    }

    /// Exported circuit names.
    pub fn circuits(&self) -> Vec<String> {
        self.inner
            .circuits()
            .iter()
            .filter(|c| c.exported)
            .map(|c| c.name.clone())
            .collect()
    }

    /// Exported, proof-bearing circuit names.
    pub fn provable_circuits(&self) -> Vec<String> {
        self.inner
            .circuits()
            .iter()
            .filter(|c| c.exported && c.proof)
            .map(|c| c.name.clone())
            .collect()
    }

    /// Ledger field names in declaration order.
    pub fn ledger_fields(&self) -> Vec<String> {
        self.inner
            .ledger_fields()
            .iter()
            .map(|f| f.name.clone())
            .collect()
    }

    /// Witness names declared by the contract.
    pub fn witnesses(&self) -> Vec<String> {
        self.inner
            .witnesses()
            .iter()
            .map(|w| w.name.clone())
            .collect()
    }
}

// =====================================================================
// Receipt object
// =====================================================================

/// What a circuit call returned and did.
#[derive(uniffi::Object)]
pub struct Receipt {
    inner: CallOutcome,
}

#[uniffi::export]
impl Receipt {
    pub fn result(&self) -> RuntimeValue {
        self.inner.result.clone().into()
    }

    pub fn effects(&self) -> CallEffects {
        (&self.inner.effects).into()
    }

    pub fn events(&self) -> Vec<ContractEvent> {
        self.inner.events.iter().map(Into::into).collect()
    }

    pub fn balance_changes(&self) -> Vec<BalanceChange> {
        self.inner.balance_changes.iter().map(Into::into).collect()
    }

    pub fn calls(&self) -> Vec<CalleeCall> {
        self.inner.calls.iter().map(Into::into).collect()
    }

    pub fn public_data(&self) -> Vec<u8> {
        self.inner.public_data.clone()
    }

    pub fn tx_hash(&self) -> Option<String> {
        self.inner.submitted.as_ref().map(|s| s.tx_hash.clone())
    }

    pub fn block_height(&self) -> Option<u64> {
        self.inner.submitted.as_ref().map(|s| s.block_height)
    }

    /// Signed balance delta (decimal `i128` string) for `holder` and
    /// `token` (NIGHT when `None`).
    pub fn balance_change(
        &self,
        holder: HolderRef,
        #[expect(
            clippy::needless_pass_by_value,
            reason = "UniFFI passes exported arguments by value"
        )]
        token: Option<String>,
    ) -> Result<String, TestkitError> {
        let holder: TkHolder = holder.try_into()?;
        let token = parse_token(token.as_deref())?;
        Ok(self.inner.balance_change(holder, token).to_string())
    }

    /// Whether the call emitted an event with this standard-library kind.
    pub fn emitted_kind(&self, kind: String) -> bool {
        self.inner.emitted(&EventMatch::Kind(kind))
    }

    /// Whether the call emitted an event with this numeric tag.
    pub fn emitted_tag(&self, tag: u32) -> bool {
        self.inner.emitted(&EventMatch::Tag(tag))
    }

    /// Whether `secret` bytes appear in the call's public transcript.
    pub fn exposes_bytes(&self, secret: Vec<u8>) -> Result<bool, TestkitError> {
        self.inner
            .exposes(&Secret::Bytes(secret))
            .map_err(invalid_arg)
    }

    /// Whether `secret` UTF-8 text appears in the call's public transcript.
    pub fn exposes_string(&self, secret: String) -> Result<bool, TestkitError> {
        self.inner
            .exposes(&Secret::Text(secret))
            .map_err(invalid_arg)
    }

    /// Whether `secret` (decimal `u128`) appears in the call's public transcript.
    pub fn exposes_int(
        &self,
        #[expect(
            clippy::needless_pass_by_value,
            reason = "UniFFI passes exported arguments by value"
        )]
        secret: String,
    ) -> Result<bool, TestkitError> {
        let n = parse_u128(&secret, "secret")?;
        self.inner
            .exposes(&Secret::Integer(n))
            .map_err(invalid_arg)
    }
}

// =====================================================================
// Chain object
// =====================================================================

/// An in-process simulator or live network chain.
#[derive(uniffi::Object)]
pub struct Chain {
    project: Arc<Project>,
    inner: Arc<dyn ContractChain>,
}

impl Drop for Chain {
    fn drop(&mut self) {
        maybe_flush_env_coverage();
    }
}

impl Chain {
    fn deploy_impl(
        &self,
        artifact: &TkArtifact,
        options: ChainDeployOptions,
        witnesses: Option<Arc<dyn Witnesses>>,
    ) -> Result<Arc<ChainContract>, TestkitError> {
        let account = match options.account.as_deref() {
            Some(name) => self.project.account_on(self.inner.as_ref(), name)?,
            None => self.project.default_account(self.inner.as_ref())?,
        };
        let args = match options.args {
            Some(v) => into_ir_value(v).map_err(|e| invalid_arg(e.to_string()))?,
            None => IrValue::Null,
        };
        let private_state = match options.private_state {
            Some(v) => into_ir_value(v).map_err(|e| invalid_arg(e.to_string()))?,
            None => IrValue::Null,
        };
        let witnesses = make_witnesses(witnesses);
        let chain = Arc::clone(&self.inner);
        let (id, address) = block_on(async move {
            let id = chain
                .deploy(artifact, args, witnesses, private_state, &account)
                .await?;
            let address = chain.address(id).await?;
            Ok::<_, TkError>((id, address))
        })?;
        maybe_flush_env_coverage();
        let account = match options.account.as_deref() {
            Some(name) => self.project.account_on(self.inner.as_ref(), name)?,
            None => self.project.default_account(self.inner.as_ref())?,
        };
        Ok(Arc::new(ChainContract {
            project: Arc::clone(&self.project),
            chain: Arc::clone(&self.inner),
            id,
            name: artifact.name().to_owned(),
            address,
            account,
        }))
    }

    fn join_impl(
        &self,
        artifact: &TkArtifact,
        address_hex: &str,
        private_state: Option<RuntimeValue>,
        witnesses: Option<Arc<dyn Witnesses>>,
    ) -> Result<Arc<ChainContract>, TestkitError> {
        let address = moonproof_testkit::bytes32(address_hex).map_err(invalid_arg)?;
        let private_state = match private_state {
            Some(v) => into_ir_value(v).map_err(|e| invalid_arg(e.to_string()))?,
            None => IrValue::Null,
        };
        let witnesses = make_witnesses(witnesses);
        let chain = Arc::clone(&self.inner);
        let (id, addr_str) = block_on(async move {
            let id = chain
                .join(artifact, address, witnesses, private_state)
                .await?;
            let addr_str = chain.address(id).await?;
            Ok::<_, TkError>((id, addr_str))
        })?;
        let account = self.project.default_account(self.inner.as_ref())?;
        Ok(Arc::new(ChainContract {
            project: Arc::clone(&self.project),
            chain: Arc::clone(&self.inner),
            id,
            name: artifact.name().to_owned(),
            address: addr_str,
            account,
        }))
    }
}

#[uniffi::export]
impl Chain {
    /// `"simulator"`, or the connected network's name.
    pub fn kind(&self) -> String {
        self.inner.kind().to_owned()
    }

    /// Deploy a project contract declared in `moonproof.toml` with default options.
    pub fn deploy(
        &self,
        #[expect(
            clippy::needless_pass_by_value,
            reason = "UniFFI passes exported arguments by value"
        )]
        contract: String,
    ) -> Result<Arc<ChainContract>, TestkitError> {
        let artifact = self.project.artifact(&contract)?;
        self.deploy_impl(&artifact, ChainDeployOptions::default(), None)
    }

    /// Deploy a project contract with custom account, constructor args,
    /// initial private state, and/or witnesses.
    pub fn deploy_with(
        &self,
        #[expect(
            clippy::needless_pass_by_value,
            reason = "UniFFI passes exported arguments by value"
        )]
        contract: String,
        options: ChainDeployOptions,
        witnesses: Option<Arc<dyn Witnesses>>,
    ) -> Result<Arc<ChainContract>, TestkitError> {
        let artifact = self.project.artifact(&contract)?;
        self.deploy_impl(&artifact, options, witnesses)
    }

    /// Deploy a loaded [`Artifact`] with default options.
    pub fn deploy_artifact(
        &self,
        #[expect(
            clippy::needless_pass_by_value,
            reason = "UniFFI passes exported arguments by value"
        )]
        artifact: Arc<Artifact>,
    ) -> Result<Arc<ChainContract>, TestkitError> {
        self.deploy_impl(&artifact.inner, ChainDeployOptions::default(), None)
    }

    /// Deploy a loaded [`Artifact`] with custom options and/or witnesses.
    pub fn deploy_artifact_with(
        &self,
        #[expect(
            clippy::needless_pass_by_value,
            reason = "UniFFI passes exported arguments by value"
        )]
        artifact: Arc<Artifact>,
        options: ChainDeployOptions,
        witnesses: Option<Arc<dyn Witnesses>>,
    ) -> Result<Arc<ChainContract>, TestkitError> {
        self.deploy_impl(&artifact.inner, options, witnesses)
    }

    /// Join a deployed project contract at `address` (64-char hex).
    pub fn join(
        &self,
        #[expect(
            clippy::needless_pass_by_value,
            reason = "UniFFI passes exported arguments by value"
        )]
        contract: String,
        #[expect(
            clippy::needless_pass_by_value,
            reason = "UniFFI passes exported arguments by value"
        )]
        address: String,
    ) -> Result<Arc<ChainContract>, TestkitError> {
        let artifact = self.project.artifact(&contract)?;
        self.join_impl(&artifact, &address, None, None)
    }

    /// Join a deployed project contract at `address` with private state and witnesses.
    pub fn join_with(
        &self,
        #[expect(
            clippy::needless_pass_by_value,
            reason = "UniFFI passes exported arguments by value"
        )]
        contract: String,
        #[expect(
            clippy::needless_pass_by_value,
            reason = "UniFFI passes exported arguments by value"
        )]
        address: String,
        private_state: Option<RuntimeValue>,
        witnesses: Option<Arc<dyn Witnesses>>,
    ) -> Result<Arc<ChainContract>, TestkitError> {
        let artifact = self.project.artifact(&contract)?;
        self.join_impl(&artifact, &address, private_state, witnesses)
    }

    /// Join a deployed contract described by `artifact` at `address`.
    pub fn join_artifact(
        &self,
        #[expect(
            clippy::needless_pass_by_value,
            reason = "UniFFI passes exported arguments by value"
        )]
        artifact: Arc<Artifact>,
        #[expect(
            clippy::needless_pass_by_value,
            reason = "UniFFI passes exported arguments by value"
        )]
        address: String,
    ) -> Result<Arc<ChainContract>, TestkitError> {
        self.join_impl(&artifact.inner, &address, None, None)
    }

    /// Join a deployed contract described by `artifact` at `address` with
    /// private state and witnesses.
    pub fn join_artifact_with(
        &self,
        #[expect(
            clippy::needless_pass_by_value,
            reason = "UniFFI passes exported arguments by value"
        )]
        artifact: Arc<Artifact>,
        #[expect(
            clippy::needless_pass_by_value,
            reason = "UniFFI passes exported arguments by value"
        )]
        address: String,
        private_state: Option<RuntimeValue>,
        witnesses: Option<Arc<dyn Witnesses>>,
    ) -> Result<Arc<ChainContract>, TestkitError> {
        self.join_impl(&artifact.inner, &address, private_state, witnesses)
    }

    /// Resolve a named account on this chain.
    pub fn account(
        &self,
        #[expect(
            clippy::needless_pass_by_value,
            reason = "UniFFI passes exported arguments by value"
        )]
        name: String,
    ) -> Result<ChainAccount, TestkitError> {
        let acc = self.project.account_on(self.inner.as_ref(), &name)?;
        Ok((&acc).into())
    }

    /// Convenience helper returning the [`HolderRef::User`] for a named account.
    pub fn holder_for_account(
        &self,
        #[expect(
            clippy::needless_pass_by_value,
            reason = "UniFFI passes exported arguments by value"
        )]
        name: String,
    ) -> Result<HolderRef, TestkitError> {
        let acc = self.project.account_on(self.inner.as_ref(), &name)?;
        Ok(HolderRef::User {
            address: hex::encode(acc.user_address()),
        })
    }

    /// Add `amount` (decimal `u128`) of `token` (NIGHT when `None`) to
    /// `holder`'s balance. Simulator only.
    pub fn fund(
        &self,
        holder: HolderRef,
        #[expect(
            clippy::needless_pass_by_value,
            reason = "UniFFI passes exported arguments by value"
        )]
        amount: String,
        #[expect(
            clippy::needless_pass_by_value,
            reason = "UniFFI passes exported arguments by value"
        )]
        token: Option<String>,
    ) -> Result<(), TestkitError> {
        let holder: TkHolder = holder.try_into()?;
        let amount = parse_u128(&amount, "amount")?;
        let token = parse_token(token.as_deref())?;
        let chain = Arc::clone(&self.inner);
        block_on(async move { chain.fund(holder, token, amount).await })?;
        Ok(())
    }

    /// Current balance (decimal `u128`) of `holder` for `token` (NIGHT when `None`).
    /// Simulator only.
    pub fn balance(
        &self,
        holder: HolderRef,
        #[expect(
            clippy::needless_pass_by_value,
            reason = "UniFFI passes exported arguments by value"
        )]
        token: Option<String>,
    ) -> Result<String, TestkitError> {
        let holder: TkHolder = holder.try_into()?;
        let token = parse_token(token.as_deref())?;
        let chain = Arc::clone(&self.inner);
        let value = block_on(async move { chain.balance(holder, token).await })?;
        Ok(value.to_string())
    }

    /// Block time in seconds since the Unix epoch. Simulator only.
    pub fn now(&self) -> Result<u64, TestkitError> {
        let chain = Arc::clone(&self.inner);
        let ts = block_on(async move { chain.now().await })?;
        Ok(ts)
    }

    /// Advance the chain clock by `seconds`. Simulator only.
    pub fn advance(&self, seconds: u64) -> Result<(), TestkitError> {
        let chain = Arc::clone(&self.inner);
        block_on(async move { chain.advance(seconds).await })?;
        Ok(())
    }

    /// Save a snapshot of the entire chain state. Simulator only.
    pub fn snapshot(&self) -> Result<u64, TestkitError> {
        let chain = Arc::clone(&self.inner);
        let snap = block_on(async move { chain.snapshot().await })?;
        Ok(snap.id())
    }

    /// Revert the chain back to `snapshot_id`. Simulator only.
    pub fn revert(&self, snapshot_id: u64) -> Result<(), TestkitError> {
        let chain = Arc::clone(&self.inner);
        block_on(async move { chain.revert(TkSnapshot::from_id(snapshot_id)).await })?;
        Ok(())
    }

    /// Start an atomic batch of calls.
    pub fn begin_batch(&self) -> Result<u64, TestkitError> {
        let chain = Arc::clone(&self.inner);
        let batch = block_on(async move { chain.begin_batch().await })?;
        Ok(batch.id())
    }

    /// Commit an open batch. Returns `Some(LandedTx)` on a network when
    /// the batch made at least one call, or `None` on the simulator.
    pub fn commit_batch(&self, batch_id: u64) -> Result<Option<LandedTx>, TestkitError> {
        let chain = Arc::clone(&self.inner);
        let landed =
            block_on(async move { chain.commit_batch(TkBatch::from_id(batch_id)).await })?;
        Ok(landed.map(Into::into))
    }

    /// Abort an open batch; none of its calls land.
    pub fn abort_batch(&self, batch_id: u64) -> Result<(), TestkitError> {
        let chain = Arc::clone(&self.inner);
        block_on(async move { chain.abort_batch(TkBatch::from_id(batch_id)).await })?;
        Ok(())
    }
}

// =====================================================================
// ChainContract object
// =====================================================================

/// A contract deployed or joined on a [`Chain`], calling its circuits as
/// one [`ChainAccount`].
#[derive(uniffi::Object)]
pub struct ChainContract {
    project: Arc<Project>,
    chain: Arc<dyn ContractChain>,
    id: ContractId,
    name: String,
    address: String,
    account: TkAccount,
}

#[uniffi::export]
impl ChainContract {
    pub fn name(&self) -> String {
        self.name.clone()
    }

    /// Hex-encoded 32-byte contract address.
    pub fn address(&self) -> String {
        self.address.clone()
    }

    /// This contract as a [`HolderRef::Contract`] for balance/funding queries.
    pub fn holder(&self) -> Result<HolderRef, TestkitError> {
        let chain = Arc::clone(&self.chain);
        let id = self.id;
        let holder = block_on(async move { chain.holder(id).await })?;
        Ok(holder.into())
    }

    /// The account circuits are currently called as.
    pub fn account(&self) -> ChainAccount {
        (&self.account).into()
    }

    /// Return a handle to the same deployed contract that calls as `name`.
    pub fn as_account(
        &self,
        #[expect(
            clippy::needless_pass_by_value,
            reason = "UniFFI passes exported arguments by value"
        )]
        name: String,
    ) -> Result<Arc<ChainContract>, TestkitError> {
        let account = self.project.account_on(self.chain.as_ref(), &name)?;
        Ok(Arc::new(ChainContract {
            project: Arc::clone(&self.project),
            chain: Arc::clone(&self.chain),
            id: self.id,
            name: self.name.clone(),
            address: self.address.clone(),
            account,
        }))
    }

    /// Call `circuit` with `args` and return the circuit's result value.
    pub fn call(
        &self,
        circuit: String,
        args: Vec<RuntimeValue>,
    ) -> Result<RuntimeValue, TestkitError> {
        let receipt = self.tx(circuit, args)?;
        Ok(receipt.result())
    }

    /// Call `circuit` with `args` and return the full [`Receipt`].
    pub fn tx(
        &self,
        circuit: String,
        args: Vec<RuntimeValue>,
    ) -> Result<Arc<Receipt>, TestkitError> {
        let ir_args = pack_args(args)?;
        let chain = Arc::clone(&self.chain);
        let id = self.id;
        let caller = self.account.clone();
        let outcome = block_on(async move { chain.call(id, &circuit, ir_args, &caller).await })?;
        maybe_flush_env_coverage();
        Ok(Arc::new(Receipt { inner: outcome }))
    }

    /// Call `circuit` within an open batch (`Chain::begin_batch`).
    pub fn call_in_batch(
        &self,
        batch_id: u64,
        circuit: String,
        args: Vec<RuntimeValue>,
    ) -> Result<Arc<Receipt>, TestkitError> {
        let ir_args = pack_args(args)?;
        let chain = Arc::clone(&self.chain);
        let id = self.id;
        let caller = self.account.clone();
        let batch = TkBatch::from_id(batch_id);
        let outcome =
            block_on(async move { chain.call_in(&batch, id, &circuit, ir_args, &caller).await })?;
        maybe_flush_env_coverage();
        Ok(Arc::new(Receipt { inner: outcome }))
    }

    /// Read a single ledger field by name.
    pub fn read(&self, field: String) -> Result<RuntimeValue, TestkitError> {
        let chain = Arc::clone(&self.chain);
        let id = self.id;
        let value = block_on(async move { chain.read(id, &field).await })?;
        Ok(value.into())
    }

    /// Read all ledger fields as a `RuntimeValue::Object`.
    pub fn state(&self) -> Result<RuntimeValue, TestkitError> {
        let chain = Arc::clone(&self.chain);
        let id = self.id;
        let value = block_on(async move { chain.ledger(id).await })?;
        Ok(value.into())
    }

    /// Read the contract handle's current private state.
    pub fn private_state(&self) -> Result<RuntimeValue, TestkitError> {
        let chain = Arc::clone(&self.chain);
        let id = self.id;
        let value = block_on(async move { chain.private_state(id).await })?;
        Ok(value.into())
    }

    /// Serialized public ledger state bytes.
    pub fn public_state(&self) -> Result<Vec<u8>, TestkitError> {
        let chain = Arc::clone(&self.chain);
        let id = self.id;
        let bytes = block_on(async move { chain.public_state(id).await })?;
        Ok(bytes)
    }

    /// Token string minted by this contract under the 32-byte `domain_sep`.
    pub fn minted_token(
        &self,
        #[expect(
            clippy::needless_pass_by_value,
            reason = "UniFFI passes exported arguments by value"
        )]
        domain_sep: Vec<u8>,
    ) -> Result<String, TestkitError> {
        let sep: [u8; 32] = domain_sep.as_slice().try_into().map_err(|_| {
            invalid_arg(format!(
                "domain_sep must be 32 bytes, got {}",
                domain_sep.len()
            ))
        })?;
        let chain = Arc::clone(&self.chain);
        let id = self.id;
        let token = block_on(async move { chain.minted_token(id, sep).await })?;
        Ok(token.to_string())
    }

    /// Merkle path to `leaf` in Merkle-tree ledger field `field`.
    pub fn merkle_path(
        &self,
        field: String,
        leaf: RuntimeValue,
        index: Option<u64>,
    ) -> Result<Option<RuntimeValue>, TestkitError> {
        let ir_leaf = into_ir_value(leaf).map_err(|e| invalid_arg(e.to_string()))?;
        let chain = Arc::clone(&self.chain);
        let id = self.id;
        let path = block_on(async move { chain.merkle_path(id, &field, &ir_leaf, index).await })?;
        Ok(path.map(Into::into))
    }

    /// Whether `secret` bytes appear in this contract's serialized public state.
    pub fn exposes_bytes(&self, secret: Vec<u8>) -> Result<bool, TestkitError> {
        let state = self.public_state()?;
        moonproof_testkit::expect::exposes(&state, &Secret::Bytes(secret)).map_err(invalid_arg)
    }

    /// Whether `secret` UTF-8 text appears in this contract's serialized public state.
    pub fn exposes_string(&self, secret: String) -> Result<bool, TestkitError> {
        let state = self.public_state()?;
        moonproof_testkit::expect::exposes(&state, &Secret::Text(secret)).map_err(invalid_arg)
    }

    /// Whether `secret` (decimal `u128`) appears in this contract's serialized public state.
    pub fn exposes_int(
        &self,
        #[expect(
            clippy::needless_pass_by_value,
            reason = "UniFFI passes exported arguments by value"
        )]
        secret: String,
    ) -> Result<bool, TestkitError> {
        let n = parse_u128(&secret, "secret")?;
        let state = self.public_state()?;
        moonproof_testkit::expect::exposes(&state, &Secret::Integer(n)).map_err(invalid_arg)
    }

    /// Remove `circuit`'s verifier key as the contract's maintenance authority.
    pub fn remove_verifier_key(&self, circuit: String) -> Result<Option<LandedTx>, TestkitError> {
        let chain = Arc::clone(&self.chain);
        let id = self.id;
        let landed = block_on(async move { chain.remove_verifier_key(id, &circuit).await })?;
        Ok(landed.map(Into::into))
    }

    /// Insert a tagged-serialized verifier key for `circuit`.
    pub fn insert_verifier_key(
        &self,
        circuit: String,
        verifier_key: Vec<u8>,
    ) -> Result<Option<LandedTx>, TestkitError> {
        let chain = Arc::clone(&self.chain);
        let id = self.id;
        let landed =
            block_on(async move { chain.insert_verifier_key(id, &circuit, &verifier_key).await })?;
        Ok(landed.map(Into::into))
    }

    /// Replace the contract's maintenance authority with the 32-byte `signing_key`.
    pub fn replace_authority(
        &self,
        #[expect(
            clippy::needless_pass_by_value,
            reason = "UniFFI passes exported arguments by value"
        )]
        signing_key: Vec<u8>,
    ) -> Result<Option<LandedTx>, TestkitError> {
        let key: [u8; 32] = signing_key.as_slice().try_into().map_err(|_| {
            invalid_arg(format!(
                "signing_key must be 32 bytes, got {}",
                signing_key.len()
            ))
        })?;
        let chain = Arc::clone(&self.chain);
        let id = self.id;
        let landed = block_on(async move { chain.replace_authority(id, key).await })?;
        Ok(landed.map(Into::into))
    }
}

// =====================================================================
// Free functions
// =====================================================================

fn build_project(dir: Option<&Path>) -> Result<Arc<Project>, TestkitError> {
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

/// A fresh in-process simulator resolved from the working directory (or
/// `MOONPROOF_PROJECT_ROOT`).
#[uniffi::export]
pub fn simulator() -> Result<Arc<Chain>, TestkitError> {
    let project = build_project(None)?;
    let inner: Arc<dyn ContractChain> = Arc::new(project.simulator());
    Ok(Arc::new(Chain { project, inner }))
}

/// A fresh in-process simulator rooted at `project_root`.
#[uniffi::export]
pub fn simulator_at(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    project_root: String,
) -> Result<Arc<Chain>, TestkitError> {
    let project = build_project(Some(Path::new(&project_root)))?;
    let inner: Arc<dyn ContractChain> = Arc::new(project.simulator());
    Ok(Arc::new(Chain { project, inner }))
}

/// Connect to a configured network (`MOONPROOF_NETWORK` / `[dev] default_network`
/// when `None`), signing with `wallet` (`MOONPROOF_WALLET` / `[wallet] default_wallet`
/// when `None`).
#[uniffi::export]
pub fn connect(
    network: Option<String>,
    wallet: Option<String>,
) -> Result<Arc<Chain>, TestkitError> {
    let project = build_project(None)?;
    let project_ref = Arc::clone(&project);
    let inner: Arc<dyn ContractChain> = block_on(async move {
        project_ref
            .connect(network.as_deref(), wallet.as_deref(), None)
            .await
    })?;
    Ok(Arc::new(Chain { project, inner }))
}

/// Connect to a configured network using the project at `project_root`.
#[uniffi::export]
pub fn connect_at(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    project_root: String,
    network: Option<String>,
    wallet: Option<String>,
) -> Result<Arc<Chain>, TestkitError> {
    let project = build_project(Some(Path::new(&project_root)))?;
    let project_ref = Arc::clone(&project);
    let inner: Arc<dyn ContractChain> = block_on(async move {
        project_ref
            .connect(network.as_deref(), wallet.as_deref(), None)
            .await
    })?;
    Ok(Arc::new(Chain { project, inner }))
}

/// Open the chain configured for the current test/script run: honors
/// `MOONPROOF_CHAIN` (`"simulator"` or unset -> [`simulator`]; any
/// network name -> [`connect`]).
#[uniffi::export]
pub fn chain_from_env() -> Result<Arc<Chain>, TestkitError> {
    let chain = std::env::var("MOONPROOF_CHAIN")
        .ok()
        .filter(|v| !v.is_empty());
    match chain.as_deref() {
        None | Some("simulator") => simulator(),
        Some(network) => connect(Some(network.to_owned()), None),
    }
}

/// Load a compiled contract artifact from a `.compact` source, its
/// output directory (`managed/<name>/`), or `runtime-ir.cbor`.
#[uniffi::export]
pub fn load_artifact(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    path: String,
) -> Result<Arc<Artifact>, TestkitError> {
    let inner = TkArtifact::load(Path::new(&path))?;
    Ok(Arc::new(Artifact { inner }))
}

/// Construct an [`Artifact`] directly from raw `runtime-ir.cbor` bytes
/// and per-circuit verifier keys.
#[uniffi::export]
#[expect(
    clippy::implicit_hasher,
    reason = "UniFFI cannot export a function generic over the hasher"
)]
pub fn artifact_from_bytes(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    name: String,
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    runtime_ir: Vec<u8>,
    verifier_keys: HashMap<String, Vec<u8>>,
) -> Result<Arc<Artifact>, TestkitError> {
    let inner = TkArtifact::from_bytes(&name, &runtime_ir, verifier_keys)?;
    Ok(Arc::new(Artifact { inner }))
}

/// NIGHT, the native unshielded token string (64 zero hex digits).
#[uniffi::export]
pub fn night_token() -> String {
    TkToken::NIGHT.to_string()
}

/// Flush accumulated circuit coverage to `dir` (or `MOONPROOF_COVERAGE_OUT`
/// when `None`). No-op if neither is set.
#[uniffi::export]
pub fn flush_coverage(dir: Option<String>) -> Result<(), TestkitError> {
    let target = dir.map(PathBuf::from).or_else(coverage_dir_from_env);
    if let Some(dir) = target {
        process_coverage()
            .write_to(&dir)
            .map_err(|e| TestkitError::Config {
                details: format!("writing circuit coverage to {}: {e}", dir.display()),
            })?;
    }
    Ok(())
}

// =====================================================================
// Internal marshaling helpers
// =====================================================================

fn make_witnesses(witnesses: Option<Arc<dyn Witnesses>>) -> moonproof_testkit::Witnesses {
    let w = witnesses.unwrap_or_else(rejecting_witnesses);
    Arc::new(WitnessesAdapter::new(w))
}

fn pack_args(args: Vec<RuntimeValue>) -> Result<IrValue, TestkitError> {
    match args.len() {
        0 => Ok(IrValue::Null),
        1 => {
            let single = args.into_iter().next().expect("len == 1");
            into_ir_value(single).map_err(|e| invalid_arg(e.to_string()))
        }
        _ => {
            let mut out = Vec::with_capacity(args.len());
            for item in args {
                out.push(into_ir_value(item).map_err(|e| invalid_arg(e.to_string()))?);
            }
            Ok(IrValue::Array(out))
        }
    }
}

fn parse_token(token: Option<&str>) -> Result<TkToken, TestkitError> {
    match token {
        None | Some("") => Ok(TkToken::NIGHT),
        Some(s) => s.parse().map_err(invalid_arg),
    }
}

fn parse_u128(text: &str, label: &str) -> Result<u128, TestkitError> {
    text.parse::<u128>()
        .map_err(|e| invalid_arg(format!("{label} `{text}` is not a valid u128: {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn counter_fixture() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("runtime-ir")
            .join("tests")
            .join("fixtures")
            .join("counter.cbor")
    }

    #[test]
    fn simulator_deploy_call_snapshot_and_batch_round_trip() {
        let ir = std::fs::read(counter_fixture()).expect("read counter.cbor");
        let artifact = artifact_from_bytes("counter".into(), ir, HashMap::new()).expect("artifact");
        assert_eq!(artifact.name(), "counter");
        assert!(artifact.circuits().contains(&"increment".to_owned()));
        assert!(artifact.ledger_fields().contains(&"round".to_owned()));

        let chain = simulator().expect("simulator");
        assert_eq!(chain.kind(), "simulator");

        let counter = chain.deploy_artifact(artifact).expect("deploy");
        assert_eq!(counter.name(), "counter");
        assert_eq!(counter.address().len(), 64);
        assert_eq!(
            counter.read("round".into()).expect("read"),
            RuntimeValue::Int { value: "0".into() }
        );

        let receipt = counter.tx("increment".into(), vec![]).expect("increment");
        assert_eq!(receipt.tx_hash(), None);
        assert_eq!(
            counter.read("round".into()).expect("read"),
            RuntimeValue::Int { value: "1".into() }
        );

        let snap = chain.snapshot().expect("snapshot");
        let bob_counter = counter.as_account("bob".into()).expect("as bob");
        assert_eq!(bob_counter.account().name, "bob");
        bob_counter.call("increment".into(), vec![]).expect("bob");
        assert_eq!(
            counter.read("round".into()).expect("read"),
            RuntimeValue::Int { value: "2".into() }
        );

        chain.revert(snap).expect("revert");
        assert_eq!(
            counter.read("round".into()).expect("read"),
            RuntimeValue::Int { value: "1".into() }
        );

        let batch = chain.begin_batch().expect("batch");
        counter
            .call_in_batch(batch, "increment".into(), vec![])
            .expect("call in batch");
        assert_eq!(
            counter.read("round".into()).expect("live unchanged"),
            RuntimeValue::Int { value: "1".into() }
        );
        assert!(chain.commit_batch(batch).expect("commit").is_none());
        assert_eq!(
            counter.read("round".into()).expect("committed"),
            RuntimeValue::Int { value: "2".into() }
        );

        let alice_holder = chain.holder_for_account("alice".into()).expect("holder");
        chain
            .fund(alice_holder.clone(), "500".into(), None)
            .expect("fund");
        assert_eq!(
            chain.balance(alice_holder, None).expect("balance"),
            "500"
        );

        let t0 = chain.now().expect("now");
        chain.advance(60).expect("advance");
        assert_eq!(chain.now().expect("now after"), t0 + 60);
    }

    #[test]
    fn night_token_is_sixty_four_zeros() {
        assert_eq!(night_token(), "0".repeat(64));
    }
}
