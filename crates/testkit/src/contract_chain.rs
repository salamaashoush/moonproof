//! The one interface every chain a host drives answers: the in-process
//! [`Chain`](crate::Chain) and, with the `network` feature, a configured
//! network. A test, a script or a binding written against it runs on
//! either.

use std::collections::BTreeMap;

use moonproof_macros::async_trait;
use moonproof_simulator::{
    CircuitProfile, ContractAuditReport, LedgerValue, WitnessCall, WitnessSnapshot,
};

use crate::account::Account;
use crate::artifact::Artifact;
use crate::chain::{
    Batch, CallOutcome, ContractId, ContractStateDiff, Snapshot, Submitted, Witnesses,
};
use crate::effects::{Holder, Token};
use crate::error::Result;
use crate::RuntimeValue;

#[async_trait]
pub trait ContractChain: Send + Sync {
    /// `"simulator"`, or the network's name.
    fn kind(&self) -> &str;

    /// The account every call is signed with, on a chain where one wallet
    /// signs; `None` where any account can act.
    fn signer(&self) -> Option<&Account>;

    /// Deploy `artifact`, running its constructor with `args` as
    /// `deployer`, its witnesses served by `witnesses` from
    /// `private_state`.
    async fn deploy(
        &self,
        artifact: &Artifact,
        args: RuntimeValue,
        witnesses: Witnesses,
        private_state: RuntimeValue,
        deployer: &Account,
    ) -> Result<ContractId>;

    /// Join the contract deployed at `address` as compiled into
    /// `artifact`, its witnesses served by `witnesses` from
    /// `private_state`.
    async fn join(
        &self,
        artifact: &Artifact,
        address: [u8; 32],
        witnesses: Witnesses,
        private_state: RuntimeValue,
    ) -> Result<ContractId>;

    /// Call `circuit` of contract `id` with `args` as `caller`.
    async fn call(
        &self,
        id: ContractId,
        circuit: &str,
        args: RuntimeValue,
        caller: &Account,
    ) -> Result<CallOutcome>;

    /// Generate an unbalanced, ZK-proven transaction (`ProvenTx` tagged bytes)
    /// for `circuit` without fee balancing or submission. Supported on network
    /// chains; simulator chains return [`crate::Error::Unsupported`].
    async fn prove_unbalanced(
        &self,
        _id: ContractId,
        _circuit: &str,
        _args: RuntimeValue,
        _caller: &Account,
    ) -> Result<Vec<u8>> {
        Err(crate::Error::Unsupported {
            operation: "prove_unbalanced",
            chain: self.kind().to_owned(),
        })
    }

    /// Start a batch: calls made in it with [`Self::call_in`] see each
    /// other's effects and land together when it is committed (on a
    /// network, as one transaction), or not at all. Where one wallet
    /// signs, the batch holds its turn until committed or aborted, so
    /// every call it makes in the meantime goes through `call_in`.
    async fn begin_batch(&self) -> Result<Batch>;

    /// Call `circuit` of contract `id` within `batch`.
    async fn call_in(
        &self,
        batch: &Batch,
        id: ContractId,
        circuit: &str,
        args: RuntimeValue,
        caller: &Account,
    ) -> Result<CallOutcome>;

    /// Land `batch`'s calls; `None` when it made none, or on a chain
    /// without transactions.
    async fn commit_batch(&self, batch: Batch) -> Result<Option<Submitted>>;

    /// Drop `batch`: none of its calls land.
    async fn abort_batch(&self, batch: Batch) -> Result<()>;

    async fn artifact(&self, id: ContractId) -> Result<Artifact>;

    /// Remove contract `id`'s circuit `circuit`'s verifier key, as its
    /// maintenance authority; calls to it are rejected until one is
    /// inserted.
    async fn remove_verifier_key(&self, id: ContractId, circuit: &str)
        -> Result<Option<Submitted>>;

    /// Insert `key`, tagged-serialized as compactc writes it, as contract
    /// `id`'s circuit `circuit`'s verifier key.
    async fn insert_verifier_key(
        &self,
        id: ContractId,
        circuit: &str,
        key: &[u8],
    ) -> Result<Option<Submitted>>;

    /// Make the holder of `signing_key` contract `id`'s sole maintenance
    /// authority, signing its maintenance from now on.
    async fn replace_authority(
        &self,
        id: ContractId,
        signing_key: [u8; 32],
    ) -> Result<Option<Submitted>>;

    /// Contract `id`'s ledger field `field`, decoded by its declared type.
    async fn read(&self, id: ContractId, field: &str) -> Result<RuntimeValue>;

    /// Every ledger field of contract `id`, keyed by name.
    async fn ledger(&self, id: ContractId) -> Result<RuntimeValue>;

    async fn private_state(&self, id: ContractId) -> Result<RuntimeValue>;

    /// Contract `id`'s address, hex-encoded.
    async fn address(&self, id: ContractId) -> Result<String>;

    async fn holder(&self, id: ContractId) -> Result<Holder>;

    /// The unshielded token contract `id` mints under `domain_sep`.
    async fn minted_token(&self, id: ContractId, domain_sep: [u8; 32]) -> Result<Token>;

    async fn merkle_path(
        &self,
        id: ContractId,
        field: &str,
        leaf: &RuntimeValue,
        index: Option<u64>,
    ) -> Result<Option<RuntimeValue>>;

    /// Contract `id`'s public state, serialized as the ledger holds it.
    async fn public_state(&self, id: ContractId) -> Result<Vec<u8>>;

    async fn balance(&self, holder: Holder, token: Token) -> Result<u128>;

    async fn fund(&self, holder: Holder, token: Token, amount: u128) -> Result<()>;

    /// Block time, in seconds since the Unix epoch.
    async fn now(&self) -> Result<u64>;

    async fn advance(&self, seconds: u64) -> Result<()>;

    async fn snapshot(&self) -> Result<Snapshot>;

    async fn revert(&self, snapshot: Snapshot) -> Result<()>;

    /// Enable or disable live ZKIR v3.2 verification on subsequent calls.
    fn set_zkir_check(&self, _enabled: bool) -> Result<()> {
        Err(crate::Error::Unsupported {
            operation: "set_zkir_check",
            chain: self.kind().to_owned(),
        })
    }

    /// Whether live ZKIR v3.2 verification is currently enabled on this chain.
    fn zkir_check_enabled(&self) -> bool {
        false
    }

    /// Set the chain's block timestamp to `timestamp_secs` seconds since the
    /// Unix epoch.
    async fn warp(&self, _timestamp_secs: u64) -> Result<()> {
        Err(crate::Error::Unsupported {
            operation: "warp",
            chain: self.kind().to_owned(),
        })
    }

    /// Set `holder`'s exact balance of `token` to `amount`.
    async fn deal(&self, _holder: Holder, _token: Token, _amount: u128) -> Result<()> {
        Err(crate::Error::Unsupported {
            operation: "deal",
            chain: self.kind().to_owned(),
        })
    }

    /// Override the caller account for the next call only.
    async fn prank(&self, _account: Account) -> Result<()> {
        Err(crate::Error::Unsupported {
            operation: "prank",
            chain: self.kind().to_owned(),
        })
    }

    /// Override the caller account persistently until [`Self::stop_prank`].
    async fn start_prank(&self, _account: Account) -> Result<()> {
        Err(crate::Error::Unsupported {
            operation: "start_prank",
            chain: self.kind().to_owned(),
        })
    }

    /// Clear any active one-shot or persistent caller prank.
    async fn stop_prank(&self) -> Result<()> {
        Err(crate::Error::Unsupported {
            operation: "stop_prank",
            chain: self.kind().to_owned(),
        })
    }

    /// Configure a dynamic constant witness override on contract handle `id`.
    async fn set_witness(&self, _id: ContractId, _name: &str, _value: RuntimeValue) -> Result<()> {
        Err(crate::Error::Unsupported {
            operation: "set_witness",
            chain: self.kind().to_owned(),
        })
    }

    /// Configure a dynamic constant witness override with private state
    /// rotation on contract handle `id`.
    async fn set_witness_with_state(
        &self,
        _id: ContractId,
        _name: &str,
        _value: RuntimeValue,
        _next_private_state: RuntimeValue,
    ) -> Result<()> {
        Err(crate::Error::Unsupported {
            operation: "set_witness_with_state",
            chain: self.kind().to_owned(),
        })
    }

    /// Configure a scripted witness sequence on contract handle `id`.
    async fn set_witness_sequence(
        &self,
        _id: ContractId,
        _name: &str,
        _values: Vec<RuntimeValue>,
    ) -> Result<()> {
        Err(crate::Error::Unsupported {
            operation: "set_witness_sequence",
            chain: self.kind().to_owned(),
        })
    }

    /// Remove any dynamic witness override for `name` on contract handle `id`.
    async fn remove_witness(&self, _id: ContractId, _name: &str) -> Result<()> {
        Err(crate::Error::Unsupported {
            operation: "remove_witness",
            chain: self.kind().to_owned(),
        })
    }

    /// Remove all dynamic witness overrides on contract handle `id`.
    async fn clear_witnesses(&self, _id: ContractId) -> Result<()> {
        Err(crate::Error::Unsupported {
            operation: "clear_witnesses",
            chain: self.kind().to_owned(),
        })
    }

    /// Return all recorded witness invocations on contract handle `id`.
    async fn witness_calls(&self, _id: ContractId) -> Result<Vec<WitnessCall>> {
        Err(crate::Error::Unsupported {
            operation: "witness_calls",
            chain: self.kind().to_owned(),
        })
    }

    /// Clear the recorded witness invocation log on contract handle `id`.
    async fn clear_witness_log(&self, _id: ContractId) -> Result<()> {
        Err(crate::Error::Unsupported {
            operation: "clear_witness_log",
            chain: self.kind().to_owned(),
        })
    }

    /// Snapshot dynamic witness overrides, sequence cursors, and call log on
    /// contract handle `id`.
    async fn snapshot_witnesses(&self, _id: ContractId) -> Result<WitnessSnapshot> {
        Err(crate::Error::Unsupported {
            operation: "snapshot_witnesses",
            chain: self.kind().to_owned(),
        })
    }

    /// Restore dynamic witness overrides, sequence cursors, and call log on
    /// contract handle `id`.
    async fn revert_witnesses(&self, _id: ContractId, _snapshot: WitnessSnapshot) -> Result<()> {
        Err(crate::Error::Unsupported {
            operation: "revert_witnesses",
            chain: self.kind().to_owned(),
        })
    }

    /// Call `circuit` on contract `id` and return both the [`CallOutcome`] and
    /// structured per-contract [`ContractStateDiff`]s.
    async fn call_with_diff(
        &self,
        _id: ContractId,
        _circuit: &str,
        _args: RuntimeValue,
        _caller: &Account,
    ) -> Result<(CallOutcome, Vec<ContractStateDiff>)> {
        Err(crate::Error::Unsupported {
            operation: "call_with_diff",
            chain: self.kind().to_owned(),
        })
    }

    /// Compute structured per-contract [`ContractStateDiff`]s between
    /// `snapshot` and current chain state.
    async fn diff_since(&self, _snapshot: Snapshot) -> Result<Vec<ContractStateDiff>> {
        Err(crate::Error::Unsupported {
            operation: "diff_since",
            chain: self.kind().to_owned(),
        })
    }

    /// Run the static `MP001`–`MP005` privacy auditor over contract `id`'s
    /// artifact (available on every chain).
    async fn static_audit(&self, id: ContractId) -> Result<ContractAuditReport> {
        Ok(self.artifact(id).await?.static_audit())
    }

    /// Run the static `MP001`–`MP005` privacy auditor over contract `id` and
    /// fail if any warning (`Medium`) or error (`High`) finding is present
    /// (available on every chain).
    async fn assert_privacy_clean(&self, id: ContractId) -> Result<ContractAuditReport> {
        self.artifact(id).await?.assert_privacy_clean()
    }

    /// Aggregated 5D circuit execution profile rows.
    async fn profiler_summary(&self) -> Result<Vec<CircuitProfile>> {
        Err(crate::Error::Unsupported {
            operation: "profiler_summary",
            chain: self.kind().to_owned(),
        })
    }

    /// Render the 5D circuit execution profile as a Markdown/ASCII table.
    async fn profiler_table(&self) -> Result<String> {
        Err(crate::Error::Unsupported {
            operation: "profiler_table",
            chain: self.kind().to_owned(),
        })
    }

    /// Render the 5D circuit execution profile as JSON.
    async fn profiler_json(&self) -> Result<String> {
        Err(crate::Error::Unsupported {
            operation: "profiler_json",
            chain: self.kind().to_owned(),
        })
    }

    /// Clear all recorded profiler samples.
    async fn reset_profiler(&self) -> Result<()> {
        Err(crate::Error::Unsupported {
            operation: "reset_profiler",
            chain: self.kind().to_owned(),
        })
    }

    /// Inspect every declared ledger field across every deployed contract,
    /// returning `(contract_name, contract_address_hex, fields)`.
    async fn inspect_all_ledgers(
        &self,
    ) -> Result<Vec<(String, String, BTreeMap<String, LedgerValue>)>> {
        Err(crate::Error::Unsupported {
            operation: "inspect_all_ledgers",
            chain: self.kind().to_owned(),
        })
    }
}

#[async_trait]
impl ContractChain for crate::Chain {
    fn kind(&self) -> &'static str {
        "simulator"
    }

    fn signer(&self) -> Option<&Account> {
        None
    }

    async fn deploy(
        &self,
        artifact: &Artifact,
        args: RuntimeValue,
        witnesses: Witnesses,
        private_state: RuntimeValue,
        deployer: &Account,
    ) -> Result<ContractId> {
        Self::deploy(self, artifact, args, witnesses, private_state, deployer).await
    }

    async fn join(
        &self,
        artifact: &Artifact,
        address: [u8; 32],
        witnesses: Witnesses,
        private_state: RuntimeValue,
    ) -> Result<ContractId> {
        Self::join(self, artifact, address, witnesses, private_state).await
    }

    async fn call(
        &self,
        id: ContractId,
        circuit: &str,
        args: RuntimeValue,
        caller: &Account,
    ) -> Result<CallOutcome> {
        Self::call(self, id, circuit, args, caller).await
    }

    async fn begin_batch(&self) -> Result<Batch> {
        Ok(Self::begin_batch(self).await)
    }

    async fn call_in(
        &self,
        batch: &Batch,
        id: ContractId,
        circuit: &str,
        args: RuntimeValue,
        caller: &Account,
    ) -> Result<CallOutcome> {
        Self::call_in(self, batch, id, circuit, args, caller).await
    }

    async fn commit_batch(&self, batch: Batch) -> Result<Option<Submitted>> {
        Self::commit_batch(self, batch).await.map(|()| None)
    }

    async fn abort_batch(&self, batch: Batch) -> Result<()> {
        Self::abort_batch(self, batch).await
    }

    async fn artifact(&self, id: ContractId) -> Result<Artifact> {
        Self::artifact(self, id).await
    }

    async fn remove_verifier_key(
        &self,
        id: ContractId,
        circuit: &str,
    ) -> Result<Option<Submitted>> {
        Self::remove_verifier_key(self, id, circuit)
            .await
            .map(|()| None)
    }

    async fn insert_verifier_key(
        &self,
        id: ContractId,
        circuit: &str,
        key: &[u8],
    ) -> Result<Option<Submitted>> {
        Self::insert_verifier_key(self, id, circuit, key)
            .await
            .map(|()| None)
    }

    async fn replace_authority(
        &self,
        id: ContractId,
        signing_key: [u8; 32],
    ) -> Result<Option<Submitted>> {
        Self::replace_authority(self, id, signing_key)
            .await
            .map(|()| None)
    }

    async fn read(&self, id: ContractId, field: &str) -> Result<RuntimeValue> {
        Self::read(self, id, field).await
    }

    async fn ledger(&self, id: ContractId) -> Result<RuntimeValue> {
        Self::ledger(self, id).await
    }

    async fn private_state(&self, id: ContractId) -> Result<RuntimeValue> {
        Self::private_state(self, id).await
    }

    async fn address(&self, id: ContractId) -> Result<String> {
        Self::address(self, id).await
    }

    async fn holder(&self, id: ContractId) -> Result<Holder> {
        Self::holder(self, id).await
    }

    async fn minted_token(&self, id: ContractId, domain_sep: [u8; 32]) -> Result<Token> {
        Self::minted_token(self, id, domain_sep).await
    }

    async fn merkle_path(
        &self,
        id: ContractId,
        field: &str,
        leaf: &RuntimeValue,
        index: Option<u64>,
    ) -> Result<Option<RuntimeValue>> {
        Self::merkle_path(self, id, field, leaf, index).await
    }

    async fn public_state(&self, id: ContractId) -> Result<Vec<u8>> {
        Self::public_state(self, id).await
    }

    async fn balance(&self, holder: Holder, token: Token) -> Result<u128> {
        Ok(Self::balance(self, holder, token).await)
    }

    async fn fund(&self, holder: Holder, token: Token, amount: u128) -> Result<()> {
        Self::fund(self, holder, token, amount).await
    }

    async fn now(&self) -> Result<u64> {
        Ok(Self::now(self).await)
    }

    async fn advance(&self, seconds: u64) -> Result<()> {
        Self::advance(self, seconds).await;
        Ok(())
    }

    async fn snapshot(&self) -> Result<Snapshot> {
        Ok(Self::snapshot(self).await)
    }

    async fn revert(&self, snapshot: Snapshot) -> Result<()> {
        Self::revert(self, snapshot).await
    }

    fn set_zkir_check(&self, enabled: bool) -> Result<()> {
        Self::set_zkir_check(self, enabled)
    }

    fn zkir_check_enabled(&self) -> bool {
        Self::zkir_check_enabled(self)
    }

    async fn warp(&self, timestamp_secs: u64) -> Result<()> {
        Self::warp(self, timestamp_secs).await;
        Ok(())
    }

    async fn deal(&self, holder: Holder, token: Token, amount: u128) -> Result<()> {
        Self::deal(self, holder, token, amount).await
    }

    async fn prank(&self, account: Account) -> Result<()> {
        Self::prank(self, account).await;
        Ok(())
    }

    async fn start_prank(&self, account: Account) -> Result<()> {
        Self::start_prank(self, account).await;
        Ok(())
    }

    async fn stop_prank(&self) -> Result<()> {
        Self::stop_prank(self).await;
        Ok(())
    }

    async fn set_witness(&self, id: ContractId, name: &str, value: RuntimeValue) -> Result<()> {
        Self::set_witness(self, id, name, value).await
    }

    async fn set_witness_with_state(
        &self,
        id: ContractId,
        name: &str,
        value: RuntimeValue,
        next_private_state: RuntimeValue,
    ) -> Result<()> {
        Self::set_witness_with_state(self, id, name, value, next_private_state).await
    }

    async fn set_witness_sequence(
        &self,
        id: ContractId,
        name: &str,
        values: Vec<RuntimeValue>,
    ) -> Result<()> {
        Self::set_witness_sequence(self, id, name, values).await
    }

    async fn remove_witness(&self, id: ContractId, name: &str) -> Result<()> {
        Self::remove_witness(self, id, name).await
    }

    async fn clear_witnesses(&self, id: ContractId) -> Result<()> {
        Self::clear_witnesses(self, id).await
    }

    async fn witness_calls(&self, id: ContractId) -> Result<Vec<WitnessCall>> {
        Self::witness_calls(self, id).await
    }

    async fn clear_witness_log(&self, id: ContractId) -> Result<()> {
        Self::clear_witness_log(self, id).await
    }

    async fn snapshot_witnesses(&self, id: ContractId) -> Result<WitnessSnapshot> {
        Self::snapshot_witnesses(self, id).await
    }

    async fn revert_witnesses(&self, id: ContractId, snapshot: WitnessSnapshot) -> Result<()> {
        Self::revert_witnesses(self, id, snapshot).await
    }

    async fn call_with_diff(
        &self,
        id: ContractId,
        circuit: &str,
        args: RuntimeValue,
        caller: &Account,
    ) -> Result<(CallOutcome, Vec<ContractStateDiff>)> {
        Self::call_with_diff(self, id, circuit, args, caller).await
    }

    async fn diff_since(&self, snapshot: Snapshot) -> Result<Vec<ContractStateDiff>> {
        Self::diff_since(self, snapshot).await
    }

    async fn profiler_summary(&self) -> Result<Vec<CircuitProfile>> {
        Ok(Self::profiler_summary(self).await)
    }

    async fn profiler_table(&self) -> Result<String> {
        Ok(Self::profiler_table(self).await)
    }

    async fn profiler_json(&self) -> Result<String> {
        Ok(Self::profiler_json(self).await)
    }

    async fn reset_profiler(&self) -> Result<()> {
        Self::reset_profiler(self).await;
        Ok(())
    }

    async fn inspect_all_ledgers(
        &self,
    ) -> Result<Vec<(String, String, BTreeMap<String, LedgerValue>)>> {
        Self::inspect_all_ledgers(self).await
    }
}
