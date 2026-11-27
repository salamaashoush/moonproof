//! The one interface every chain a host drives answers: the in-process
//! [`Chain`](crate::Chain) and, with the `network` feature, a configured
//! network. A test, a script or a binding written against it runs on
//! either.

use moonproof_macros::async_trait;

use crate::account::Account;
use crate::artifact::Artifact;
use crate::chain::{Batch, CallOutcome, ContractId, Snapshot, Submitted, Witnesses};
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
}
