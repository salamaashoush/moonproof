//! Unified contract testing and scripting environment for every host
//! language (`Python`, `Go`, `Kotlin`/`Java`, `Swift`, `C#`, `Ruby`).
//!
//! Mirrors `@moonproof/node`'s `Chain` / `Contract` / `Artifact` /
//! `Receipt` / `Account` / `DeployOptions` surface over
//! [`moonproof_testkit`], exposing both:
//!
//! - **Async methods** (`#[uniffi::export(async_runtime = "tokio")]`) so
//!   async-first ecosystems (Swift, Kotlin, C#, Python `AsyncChain`) never
//!   block UI or event-loop threads on network calls.
//! - **Sync counterparts (`*_sync`)** backed by the single shared Tokio
//!   runtime in [`crate::rt`] so synchronous ecosystems (Go, Ruby, sync
//!   Python `Chain` / `pytest`) work with zero async boilerplate.
//!
//! Performance notes:
//! - Immutable contract metadata (`name`, `address`, `holder`, `account`)
//!   is cached on [`Contract`] for zero-lock O(1) reads.
//! - Circuit coverage (`MOONPROOF_COVERAGE_OUT`) is flushed on `Chain::drop`
//!   and explicit [`flush_coverage`] rather than per-call, keeping hot
//!   simulator loops allocation- and syscall-light.

use std::collections::HashMap;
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

use crate::rt::block_on;
use crate::runtime_value::{into_ir_value, RuntimeValue};
use crate::witnesses::{rejecting_witnesses, Witnesses, WitnessesAdapter};

// =====================================================================
// Process-wide circuit coverage (flushed on Drop / explicit flush)
// =====================================================================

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
            TkError::UnknownContract { name, declared } => Self::UnknownContract { name, declared },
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
// Records and enums — canonical names matching @moonproof/node
// =====================================================================

/// A named party on a chain: public keys and bech32m address.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct Account {
    pub name: String,
    pub address: String,
    pub coin_public_key_hex: String,
    pub user_address_hex: String,
}

impl From<&TkAccount> for Account {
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
pub struct DeployOptions {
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
        self.inner.exposes(&Secret::Integer(n)).map_err(invalid_arg)
    }
}

// =====================================================================
// Chain object — async-first with sync `*_sync` counterparts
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
    async fn deploy_impl(
        &self,
        artifact: TkArtifact,
        options: DeployOptions,
        witnesses: Option<Arc<dyn Witnesses>>,
    ) -> Result<Arc<Contract>, TestkitError> {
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
        let id = self
            .inner
            .deploy(&artifact, args, witnesses, private_state, &account)
            .await?;
        let address = self.inner.address(id).await?;
        let holder = self.inner.holder(id).await?.into();
        Ok(Arc::new(Contract {
            project: Arc::clone(&self.project),
            chain: Arc::clone(&self.inner),
            id,
            name: artifact.name().to_owned(),
            address,
            holder,
            account,
        }))
    }

    async fn join_impl(
        &self,
        artifact: TkArtifact,
        address_hex: String,
        private_state: Option<RuntimeValue>,
        witnesses: Option<Arc<dyn Witnesses>>,
    ) -> Result<Arc<Contract>, TestkitError> {
        let address = moonproof_testkit::bytes32(&address_hex).map_err(invalid_arg)?;
        let private_state = match private_state {
            Some(v) => into_ir_value(v).map_err(|e| invalid_arg(e.to_string()))?,
            None => IrValue::Null,
        };
        let witnesses = make_witnesses(witnesses);
        let id = self
            .inner
            .join(&artifact, address, witnesses, private_state)
            .await?;
        let addr_str = self.inner.address(id).await?;
        let holder = self.inner.holder(id).await?.into();
        let account = self.project.default_account(self.inner.as_ref())?;
        Ok(Arc::new(Contract {
            project: Arc::clone(&self.project),
            chain: Arc::clone(&self.inner),
            id,
            name: artifact.name().to_owned(),
            address: addr_str,
            holder,
            account,
        }))
    }
}

#[uniffi::export(async_runtime = "tokio")]
impl Chain {
    /// `"simulator"`, or the connected network's name.
    pub fn kind(&self) -> String {
        self.inner.kind().to_owned()
    }

    /// Resolve a named account on this chain.
    pub fn account(
        &self,
        #[expect(
            clippy::needless_pass_by_value,
            reason = "UniFFI passes exported arguments by value"
        )]
        name: String,
    ) -> Result<Account, TestkitError> {
        let acc = self.project.account_on(self.inner.as_ref(), &name)?;
        Ok((&acc).into())
    }

    /// Convenience helper returning [`HolderRef::User`] for a named account.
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

    // ---- Async API (Swift, Kotlin, C#, Python AsyncChain) ----

    /// Deploy a project contract declared in `moonproof.toml`.
    pub async fn deploy(&self, contract: String) -> Result<Arc<Contract>, TestkitError> {
        let artifact = self.project.artifact(&contract)?;
        self.deploy_impl(artifact, DeployOptions::default(), None)
            .await
    }

    /// Deploy a project contract with custom options and/or witnesses.
    pub async fn deploy_with(
        &self,
        contract: String,
        options: DeployOptions,
        witnesses: Option<Arc<dyn Witnesses>>,
    ) -> Result<Arc<Contract>, TestkitError> {
        let artifact = self.project.artifact(&contract)?;
        self.deploy_impl(artifact, options, witnesses).await
    }

    /// Deploy a loaded [`Artifact`] with default options.
    pub async fn deploy_artifact(
        &self,
        artifact: Arc<Artifact>,
    ) -> Result<Arc<Contract>, TestkitError> {
        self.deploy_impl(artifact.inner.clone(), DeployOptions::default(), None)
            .await
    }

    /// Deploy a loaded [`Artifact`] with custom options and/or witnesses.
    pub async fn deploy_artifact_with(
        &self,
        artifact: Arc<Artifact>,
        options: DeployOptions,
        witnesses: Option<Arc<dyn Witnesses>>,
    ) -> Result<Arc<Contract>, TestkitError> {
        self.deploy_impl(artifact.inner.clone(), options, witnesses)
            .await
    }

    /// Join a deployed project contract at `address` (64-char hex).
    pub async fn join(
        &self,
        contract: String,
        address: String,
    ) -> Result<Arc<Contract>, TestkitError> {
        let artifact = self.project.artifact(&contract)?;
        self.join_impl(artifact, address, None, None).await
    }

    /// Join a deployed project contract at `address` with private state and witnesses.
    pub async fn join_with(
        &self,
        contract: String,
        address: String,
        private_state: Option<RuntimeValue>,
        witnesses: Option<Arc<dyn Witnesses>>,
    ) -> Result<Arc<Contract>, TestkitError> {
        let artifact = self.project.artifact(&contract)?;
        self.join_impl(artifact, address, private_state, witnesses)
            .await
    }

    /// Join a deployed contract described by `artifact` at `address`.
    pub async fn join_artifact(
        &self,
        artifact: Arc<Artifact>,
        address: String,
    ) -> Result<Arc<Contract>, TestkitError> {
        self.join_impl(artifact.inner.clone(), address, None, None)
            .await
    }

    /// Join a deployed contract described by `artifact` with private state and witnesses.
    pub async fn join_artifact_with(
        &self,
        artifact: Arc<Artifact>,
        address: String,
        private_state: Option<RuntimeValue>,
        witnesses: Option<Arc<dyn Witnesses>>,
    ) -> Result<Arc<Contract>, TestkitError> {
        self.join_impl(artifact.inner.clone(), address, private_state, witnesses)
            .await
    }

    /// Add `amount` (decimal `u128`) of `token` (NIGHT when `None`) to `holder`. Simulator only.
    pub async fn fund(
        &self,
        holder: HolderRef,
        amount: String,
        token: Option<String>,
    ) -> Result<(), TestkitError> {
        let holder: TkHolder = holder.try_into()?;
        let amount = parse_u128(&amount, "amount")?;
        let token = parse_token(token.as_deref())?;
        self.inner.fund(holder, token, amount).await?;
        Ok(())
    }

    /// Current balance (decimal `u128`) of `holder` for `token` (NIGHT when `None`). Simulator only.
    pub async fn balance(
        &self,
        holder: HolderRef,
        token: Option<String>,
    ) -> Result<String, TestkitError> {
        let holder: TkHolder = holder.try_into()?;
        let token = parse_token(token.as_deref())?;
        let value = self.inner.balance(holder, token).await?;
        Ok(value.to_string())
    }

    /// Block time in seconds since the Unix epoch. Simulator only.
    pub async fn now(&self) -> Result<u64, TestkitError> {
        Ok(self.inner.now().await?)
    }

    /// Advance the chain clock by `seconds`. Simulator only.
    pub async fn advance(&self, seconds: u64) -> Result<(), TestkitError> {
        self.inner.advance(seconds).await?;
        Ok(())
    }

    /// Save a snapshot of the entire chain state. Simulator only.
    pub async fn snapshot(&self) -> Result<u64, TestkitError> {
        Ok(self.inner.snapshot().await?.id())
    }

    /// Revert the chain back to `snapshot_id`. Simulator only.
    pub async fn revert(&self, snapshot_id: u64) -> Result<(), TestkitError> {
        self.inner.revert(TkSnapshot::from_id(snapshot_id)).await?;
        Ok(())
    }

    /// Start an atomic batch of calls.
    pub async fn begin_batch(&self) -> Result<u64, TestkitError> {
        Ok(self.inner.begin_batch().await?.id())
    }

    /// Commit an open batch.
    pub async fn commit_batch(&self, batch_id: u64) -> Result<Option<LandedTx>, TestkitError> {
        let landed = self.inner.commit_batch(TkBatch::from_id(batch_id)).await?;
        Ok(landed.map(Into::into))
    }

    /// Abort an open batch; none of its calls land.
    pub async fn abort_batch(&self, batch_id: u64) -> Result<(), TestkitError> {
        self.inner.abort_batch(TkBatch::from_id(batch_id)).await?;
        Ok(())
    }

    // ---- Synchronous counterparts (Go, Ruby, sync Python) ----

    pub fn deploy_sync(&self, contract: String) -> Result<Arc<Contract>, TestkitError> {
        block_on(self.deploy(contract))
    }

    pub fn deploy_with_sync(
        &self,
        contract: String,
        options: DeployOptions,
        witnesses: Option<Arc<dyn Witnesses>>,
    ) -> Result<Arc<Contract>, TestkitError> {
        block_on(self.deploy_with(contract, options, witnesses))
    }

    pub fn deploy_artifact_sync(
        &self,
        artifact: Arc<Artifact>,
    ) -> Result<Arc<Contract>, TestkitError> {
        block_on(self.deploy_artifact(artifact))
    }

    pub fn deploy_artifact_with_sync(
        &self,
        artifact: Arc<Artifact>,
        options: DeployOptions,
        witnesses: Option<Arc<dyn Witnesses>>,
    ) -> Result<Arc<Contract>, TestkitError> {
        block_on(self.deploy_artifact_with(artifact, options, witnesses))
    }

    pub fn join_sync(
        &self,
        contract: String,
        address: String,
    ) -> Result<Arc<Contract>, TestkitError> {
        block_on(self.join(contract, address))
    }

    pub fn join_with_sync(
        &self,
        contract: String,
        address: String,
        private_state: Option<RuntimeValue>,
        witnesses: Option<Arc<dyn Witnesses>>,
    ) -> Result<Arc<Contract>, TestkitError> {
        block_on(self.join_with(contract, address, private_state, witnesses))
    }

    pub fn join_artifact_sync(
        &self,
        artifact: Arc<Artifact>,
        address: String,
    ) -> Result<Arc<Contract>, TestkitError> {
        block_on(self.join_artifact(artifact, address))
    }

    pub fn join_artifact_with_sync(
        &self,
        artifact: Arc<Artifact>,
        address: String,
        private_state: Option<RuntimeValue>,
        witnesses: Option<Arc<dyn Witnesses>>,
    ) -> Result<Arc<Contract>, TestkitError> {
        block_on(self.join_artifact_with(artifact, address, private_state, witnesses))
    }

    pub fn fund_sync(
        &self,
        holder: HolderRef,
        amount: String,
        token: Option<String>,
    ) -> Result<(), TestkitError> {
        block_on(self.fund(holder, amount, token))
    }

    pub fn balance_sync(
        &self,
        holder: HolderRef,
        token: Option<String>,
    ) -> Result<String, TestkitError> {
        block_on(self.balance(holder, token))
    }

    pub fn now_sync(&self) -> Result<u64, TestkitError> {
        block_on(self.now())
    }

    pub fn advance_sync(&self, seconds: u64) -> Result<(), TestkitError> {
        block_on(self.advance(seconds))
    }

    pub fn snapshot_sync(&self) -> Result<u64, TestkitError> {
        block_on(self.snapshot())
    }

    pub fn revert_sync(&self, snapshot_id: u64) -> Result<(), TestkitError> {
        block_on(self.revert(snapshot_id))
    }

    pub fn begin_batch_sync(&self) -> Result<u64, TestkitError> {
        block_on(self.begin_batch())
    }

    pub fn commit_batch_sync(&self, batch_id: u64) -> Result<Option<LandedTx>, TestkitError> {
        block_on(self.commit_batch(batch_id))
    }

    pub fn abort_batch_sync(&self, batch_id: u64) -> Result<(), TestkitError> {
        block_on(self.abort_batch(batch_id))
    }
}

// =====================================================================
// Contract object — zero-lock metadata + async/sync circuit operations
// =====================================================================

/// A contract deployed or joined on a [`Chain`], calling its circuits as
/// one [`Account`].
#[derive(uniffi::Object)]
pub struct Contract {
    project: Arc<Project>,
    chain: Arc<dyn ContractChain>,
    id: ContractId,
    name: String,
    address: String,
    holder: HolderRef,
    account: TkAccount,
}

#[uniffi::export(async_runtime = "tokio")]
impl Contract {
    /// Contract name (zero-lock O(1)).
    pub fn name(&self) -> String {
        self.name.clone()
    }

    /// Hex-encoded 32-byte contract address (zero-lock O(1)).
    pub fn address(&self) -> String {
        self.address.clone()
    }

    /// This contract as a [`HolderRef::Contract`] (zero-lock O(1)).
    pub fn holder(&self) -> HolderRef {
        self.holder.clone()
    }

    /// The account circuits are currently called as (zero-lock O(1)).
    pub fn account(&self) -> Account {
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
    ) -> Result<Arc<Contract>, TestkitError> {
        let account = self.project.account_on(self.chain.as_ref(), &name)?;
        Ok(Arc::new(Contract {
            project: Arc::clone(&self.project),
            chain: Arc::clone(&self.chain),
            id: self.id,
            name: self.name.clone(),
            address: self.address.clone(),
            holder: self.holder.clone(),
            account,
        }))
    }

    // ---- Async API ----

    /// Call `circuit` with `args` and return the circuit's result value.
    pub async fn call(
        &self,
        circuit: String,
        args: Vec<RuntimeValue>,
    ) -> Result<RuntimeValue, TestkitError> {
        let receipt = self.tx(circuit, args).await?;
        Ok(receipt.result())
    }

    /// Call `circuit` with `args` and return the full [`Receipt`].
    pub async fn tx(
        &self,
        circuit: String,
        args: Vec<RuntimeValue>,
    ) -> Result<Arc<Receipt>, TestkitError> {
        let ir_args = pack_args(args)?;
        let outcome = self
            .chain
            .call(self.id, &circuit, ir_args, &self.account)
            .await?;
        Ok(Arc::new(Receipt { inner: outcome }))
    }

    /// Generate an unbalanced, ZK-proven transaction (`ProvenTx` tagged bytes)
    /// for `circuit` without balancing DUST fees or submitting to the node.
    pub async fn prove(
        &self,
        circuit: String,
        args: Vec<RuntimeValue>,
    ) -> Result<Vec<u8>, TestkitError> {
        let ir_args = pack_args(args)?;
        let bytes = self
            .chain
            .prove_unbalanced(self.id, &circuit, ir_args, &self.account)
            .await?;
        Ok(bytes)
    }

    /// Call `circuit` within an open batch (`Chain::begin_batch`).
    pub async fn call_in_batch(
        &self,
        batch_id: u64,
        circuit: String,
        args: Vec<RuntimeValue>,
    ) -> Result<Arc<Receipt>, TestkitError> {
        let ir_args = pack_args(args)?;
        let batch = TkBatch::from_id(batch_id);
        let outcome = self
            .chain
            .call_in(&batch, self.id, &circuit, ir_args, &self.account)
            .await?;
        Ok(Arc::new(Receipt { inner: outcome }))
    }

    /// Read a single ledger field by name.
    pub async fn read(&self, field: String) -> Result<RuntimeValue, TestkitError> {
        let value = self.chain.read(self.id, &field).await?;
        Ok(value.into())
    }

    /// Read all ledger fields as a `RuntimeValue::Object`.
    pub async fn state(&self) -> Result<RuntimeValue, TestkitError> {
        let value = self.chain.ledger(self.id).await?;
        Ok(value.into())
    }

    /// Read the contract handle's current private state.
    pub async fn private_state(&self) -> Result<RuntimeValue, TestkitError> {
        let value = self.chain.private_state(self.id).await?;
        Ok(value.into())
    }

    /// Serialized public ledger state bytes.
    pub async fn public_state(&self) -> Result<Vec<u8>, TestkitError> {
        Ok(self.chain.public_state(self.id).await?)
    }

    /// Token string minted by this contract under the 32-byte `domain_sep`.
    pub async fn minted_token(&self, domain_sep: Vec<u8>) -> Result<String, TestkitError> {
        let sep: [u8; 32] = domain_sep.as_slice().try_into().map_err(|_| {
            invalid_arg(format!(
                "domain_sep must be 32 bytes, got {}",
                domain_sep.len()
            ))
        })?;
        Ok(self.chain.minted_token(self.id, sep).await?.to_string())
    }

    /// Merkle path to `leaf` in Merkle-tree ledger field `field`.
    pub async fn merkle_path(
        &self,
        field: String,
        leaf: RuntimeValue,
        index: Option<u64>,
    ) -> Result<Option<RuntimeValue>, TestkitError> {
        let ir_leaf = into_ir_value(leaf).map_err(|e| invalid_arg(e.to_string()))?;
        let path = self
            .chain
            .merkle_path(self.id, &field, &ir_leaf, index)
            .await?;
        Ok(path.map(Into::into))
    }

    /// Whether `secret` bytes appear in this contract's serialized public state.
    pub async fn exposes_bytes(&self, secret: Vec<u8>) -> Result<bool, TestkitError> {
        let state = self.public_state().await?;
        moonproof_testkit::expect::exposes(&state, &Secret::Bytes(secret)).map_err(invalid_arg)
    }

    /// Whether `secret` UTF-8 text appears in this contract's serialized public state.
    pub async fn exposes_string(&self, secret: String) -> Result<bool, TestkitError> {
        let state = self.public_state().await?;
        moonproof_testkit::expect::exposes(&state, &Secret::Text(secret)).map_err(invalid_arg)
    }

    /// Whether `secret` (decimal `u128`) appears in this contract's serialized public state.
    pub async fn exposes_int(&self, secret: String) -> Result<bool, TestkitError> {
        let n = parse_u128(&secret, "secret")?;
        let state = self.public_state().await?;
        moonproof_testkit::expect::exposes(&state, &Secret::Integer(n)).map_err(invalid_arg)
    }

    /// Remove `circuit`'s verifier key as the contract's maintenance authority.
    pub async fn remove_verifier_key(
        &self,
        circuit: String,
    ) -> Result<Option<LandedTx>, TestkitError> {
        let landed = self.chain.remove_verifier_key(self.id, &circuit).await?;
        Ok(landed.map(Into::into))
    }

    /// Insert a tagged-serialized verifier key for `circuit`.
    pub async fn insert_verifier_key(
        &self,
        circuit: String,
        verifier_key: Vec<u8>,
    ) -> Result<Option<LandedTx>, TestkitError> {
        let landed = self
            .chain
            .insert_verifier_key(self.id, &circuit, &verifier_key)
            .await?;
        Ok(landed.map(Into::into))
    }

    /// Replace the contract's maintenance authority with the 32-byte `signing_key`.
    pub async fn replace_authority(
        &self,
        signing_key: Vec<u8>,
    ) -> Result<Option<LandedTx>, TestkitError> {
        let key: [u8; 32] = signing_key.as_slice().try_into().map_err(|_| {
            invalid_arg(format!(
                "signing_key must be 32 bytes, got {}",
                signing_key.len()
            ))
        })?;
        let landed = self.chain.replace_authority(self.id, key).await?;
        Ok(landed.map(Into::into))
    }

    // ---- Synchronous counterparts (Go, Ruby, sync Python) ----

    pub fn call_sync(
        &self,
        circuit: String,
        args: Vec<RuntimeValue>,
    ) -> Result<RuntimeValue, TestkitError> {
        block_on(self.call(circuit, args))
    }

    pub fn tx_sync(
        &self,
        circuit: String,
        args: Vec<RuntimeValue>,
    ) -> Result<Arc<Receipt>, TestkitError> {
        block_on(self.tx(circuit, args))
    }

    pub fn prove_sync(
        &self,
        circuit: String,
        args: Vec<RuntimeValue>,
    ) -> Result<Vec<u8>, TestkitError> {
        block_on(self.prove(circuit, args))
    }

    pub fn call_in_batch_sync(
        &self,
        batch_id: u64,
        circuit: String,
        args: Vec<RuntimeValue>,
    ) -> Result<Arc<Receipt>, TestkitError> {
        block_on(self.call_in_batch(batch_id, circuit, args))
    }

    pub fn read_sync(&self, field: String) -> Result<RuntimeValue, TestkitError> {
        block_on(self.read(field))
    }

    pub fn state_sync(&self) -> Result<RuntimeValue, TestkitError> {
        block_on(self.state())
    }

    pub fn private_state_sync(&self) -> Result<RuntimeValue, TestkitError> {
        block_on(self.private_state())
    }

    pub fn public_state_sync(&self) -> Result<Vec<u8>, TestkitError> {
        block_on(self.public_state())
    }

    pub fn minted_token_sync(&self, domain_sep: Vec<u8>) -> Result<String, TestkitError> {
        block_on(self.minted_token(domain_sep))
    }

    pub fn merkle_path_sync(
        &self,
        field: String,
        leaf: RuntimeValue,
        index: Option<u64>,
    ) -> Result<Option<RuntimeValue>, TestkitError> {
        block_on(self.merkle_path(field, leaf, index))
    }

    pub fn exposes_bytes_sync(&self, secret: Vec<u8>) -> Result<bool, TestkitError> {
        block_on(self.exposes_bytes(secret))
    }

    pub fn exposes_string_sync(&self, secret: String) -> Result<bool, TestkitError> {
        block_on(self.exposes_string(secret))
    }

    pub fn exposes_int_sync(&self, secret: String) -> Result<bool, TestkitError> {
        block_on(self.exposes_int(secret))
    }

    pub fn remove_verifier_key_sync(
        &self,
        circuit: String,
    ) -> Result<Option<LandedTx>, TestkitError> {
        block_on(self.remove_verifier_key(circuit))
    }

    pub fn insert_verifier_key_sync(
        &self,
        circuit: String,
        verifier_key: Vec<u8>,
    ) -> Result<Option<LandedTx>, TestkitError> {
        block_on(self.insert_verifier_key(circuit, verifier_key))
    }

    pub fn replace_authority_sync(
        &self,
        signing_key: Vec<u8>,
    ) -> Result<Option<LandedTx>, TestkitError> {
        block_on(self.replace_authority(signing_key))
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

/// Connect asynchronously to a configured network (`MOONPROOF_NETWORK` /
/// `[dev] default_network` when `None`), signing with `wallet`.
#[uniffi::export(async_runtime = "tokio")]
pub async fn connect(
    network: Option<String>,
    wallet: Option<String>,
) -> Result<Arc<Chain>, TestkitError> {
    let project = build_project(None)?;
    let inner: Arc<dyn ContractChain> = project
        .connect(network.as_deref(), wallet.as_deref(), None)
        .await?;
    Ok(Arc::new(Chain { project, inner }))
}

/// Connect asynchronously using the project at `project_root`.
#[uniffi::export(async_runtime = "tokio")]
pub async fn connect_at(
    project_root: String,
    network: Option<String>,
    wallet: Option<String>,
) -> Result<Arc<Chain>, TestkitError> {
    let project = build_project(Some(Path::new(&project_root)))?;
    let inner: Arc<dyn ContractChain> = project
        .connect(network.as_deref(), wallet.as_deref(), None)
        .await?;
    Ok(Arc::new(Chain { project, inner }))
}

/// Explicit Midnight network endpoints for programmatic connection without a
/// `moonproof.toml` or on-disk CLI keystore (for mobile, desktop, and server apps).
#[derive(Clone, PartialEq, Eq, uniffi::Record)]
pub struct NetworkEndpointConfig {
    /// GraphQL indexer HTTP URL (e.g. `http://127.0.0.1:8088/api/v4/graphql`).
    pub indexer_uri: String,
    /// Midnight node WebSocket URL (e.g. `ws://127.0.0.1:9944`).
    pub node_ws_url: String,
    /// Midnight network id (`undeployed`, `localdev`, `preview`, `preprod`, ...).
    pub network_id: String,
    /// Optional HTTP proof server URL (`None` proves in-process).
    pub proof_server_url: Option<String>,
    /// BIP39 wallet mnemonic phrase (mutually exclusive with `wallet_seed_hex`).
    pub wallet_mnemonic: Option<String>,
    /// Hex-encoded wallet seed (mutually exclusive with `wallet_mnemonic`).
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
#[uniffi::export(async_runtime = "tokio")]
pub async fn connect_endpoint(config: NetworkEndpointConfig) -> Result<Arc<Chain>, TestkitError> {
    let seed = if let Some(phrase) = config
        .wallet_mnemonic
        .as_deref()
        .filter(|s| !s.trim().is_empty())
    {
        moonproof_dapp::keystore::seed_from_mnemonic(phrase).map_err(|e| TestkitError::Config {
            details: format!("invalid wallet mnemonic: {e}"),
        })?
    } else if let Some(seed_hex) = config
        .wallet_seed_hex
        .as_deref()
        .filter(|s| !s.trim().is_empty())
    {
        moonproof_dapp::keystore::seed_from_hex(seed_hex).map_err(|e| TestkitError::Config {
            details: format!("invalid wallet seed hex: {e}"),
        })?
    } else {
        return Err(TestkitError::Config {
            details: "wallet_mnemonic or wallet_seed_hex is required to connect".to_owned(),
        });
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
    Ok(Arc::new(Chain { project, inner }))
}

/// Synchronous [`connect_endpoint`] for Go, Ruby, and sync Python.
#[uniffi::export]
pub fn connect_endpoint_sync(config: NetworkEndpointConfig) -> Result<Arc<Chain>, TestkitError> {
    block_on(connect_endpoint(config))
}

/// Open the chain configured for the current run asynchronously: honors
/// `MOONPROOF_CHAIN` (`"simulator"` or unset -> [`simulator`]; any
/// network name -> [`connect`]).
#[uniffi::export(async_runtime = "tokio")]
pub async fn chain_from_env() -> Result<Arc<Chain>, TestkitError> {
    let chain = std::env::var("MOONPROOF_CHAIN")
        .ok()
        .filter(|v| !v.is_empty());
    match chain.as_deref() {
        None | Some("simulator") => simulator(),
        Some(network) => connect(Some(network.to_owned()), None).await,
    }
}

/// Synchronous [`connect`] for Go, Ruby, and sync Python.
#[uniffi::export]
pub fn connect_sync(
    network: Option<String>,
    wallet: Option<String>,
) -> Result<Arc<Chain>, TestkitError> {
    block_on(connect(network, wallet))
}

/// Synchronous [`connect_at`] for Go, Ruby, and sync Python.
#[uniffi::export]
pub fn connect_at_sync(
    project_root: String,
    network: Option<String>,
    wallet: Option<String>,
) -> Result<Arc<Chain>, TestkitError> {
    block_on(connect_at(project_root, network, wallet))
}

/// Synchronous [`chain_from_env`] for Go, Ruby, and sync Python.
#[uniffi::export]
pub fn chain_from_env_sync() -> Result<Arc<Chain>, TestkitError> {
    block_on(chain_from_env())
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

        let counter = chain.deploy_artifact_sync(artifact).expect("deploy");
        assert_eq!(counter.name(), "counter");
        assert_eq!(counter.address().len(), 64);
        assert!(matches!(counter.holder(), HolderRef::Contract { .. }));
        assert_eq!(
            counter.read_sync("round".into()).expect("read"),
            RuntimeValue::Int { value: "0".into() }
        );

        let receipt = counter
            .tx_sync("increment".into(), vec![])
            .expect("increment");
        assert_eq!(receipt.tx_hash(), None);
        assert_eq!(
            counter.read_sync("round".into()).expect("read"),
            RuntimeValue::Int { value: "1".into() }
        );

        let snap = chain.snapshot_sync().expect("snapshot");
        let bob_counter = counter.as_account("bob".into()).expect("as bob");
        assert_eq!(bob_counter.account().name, "bob");
        bob_counter
            .call_sync("increment".into(), vec![])
            .expect("bob");
        assert_eq!(
            counter.read_sync("round".into()).expect("read"),
            RuntimeValue::Int { value: "2".into() }
        );

        chain.revert_sync(snap).expect("revert");
        assert_eq!(
            counter.read_sync("round".into()).expect("read"),
            RuntimeValue::Int { value: "1".into() }
        );

        let batch = chain.begin_batch_sync().expect("batch");
        counter
            .call_in_batch_sync(batch, "increment".into(), vec![])
            .expect("call in batch");
        assert_eq!(
            counter.read_sync("round".into()).expect("live unchanged"),
            RuntimeValue::Int { value: "1".into() }
        );
        assert!(chain.commit_batch_sync(batch).expect("commit").is_none());
        assert_eq!(
            counter.read_sync("round".into()).expect("committed"),
            RuntimeValue::Int { value: "2".into() }
        );

        let alice_holder = chain.holder_for_account("alice".into()).expect("holder");
        chain
            .fund_sync(alice_holder.clone(), "500".into(), None)
            .expect("fund");
        assert_eq!(
            chain.balance_sync(alice_holder, None).expect("balance"),
            "500"
        );

        let t0 = chain.now_sync().expect("now");
        chain.advance_sync(60).expect("advance");
        assert_eq!(chain.now_sync().expect("now after"), t0 + 60);
    }

    #[test]
    fn night_token_is_sixty_four_zeros() {
        assert_eq!(night_token(), "0".repeat(64));
    }
}
