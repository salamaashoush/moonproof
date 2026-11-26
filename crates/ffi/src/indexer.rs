//! HTTP indexer client + the offset enums and record types for blocks /
//! transactions / contract actions / merkle tree updates.
//!
//! Every async method runs on the Tokio runtime
//! (`#[uniffi::export(async_runtime = "tokio")]`) so reqwest gets a real
//! reactor without the per-call `runtime.spawn(...)` workaround we
//! needed under UDL.

use std::sync::Arc;

use moonproof_indexer_client::{
    Block as RustBlock, BlockOffset as RustBlockOffset, BlockRef as RustBlockRef,
    BridgeClaimTransactionData as RustBridgeClaimTransactionData,
    ContractAction as RustContractAction, ContractActionKind as RustContractActionKind,
    ContractActionOffset as RustContractActionOffset, ContractBalance as RustContractBalance,
    DustLedgerEventRaw as RustDustLedgerEventRaw, HttpIndexerClient as RustHttpIndexerClient,
    MerkleTreeCollapsedUpdate as RustMerkleTreeCollapsedUpdate, PublicDataProvider,
    RegularTransactionData as RustRegularTransactionData, Transaction as RustTransaction,
    TransactionKind as RustTransactionKind, TransactionOffset as RustTransactionOffset,
};

use crate::error::IndexerError;

#[derive(Debug, Clone, uniffi::Enum)]
pub enum BlockOffset {
    Hash { hash: String },
    Height { height: i64 },
}

impl From<BlockOffset> for RustBlockOffset {
    fn from(o: BlockOffset) -> Self {
        match o {
            BlockOffset::Hash { hash } => Self::Hash(hash),
            BlockOffset::Height { height } => Self::Height(height),
        }
    }
}

#[derive(Debug, Clone, uniffi::Enum)]
pub enum TransactionOffset {
    Hash { hash: String },
    Identifier { identifier: String },
}

impl From<TransactionOffset> for RustTransactionOffset {
    fn from(o: TransactionOffset) -> Self {
        match o {
            TransactionOffset::Hash { hash } => Self::Hash(hash),
            TransactionOffset::Identifier { identifier } => Self::Identifier(identifier),
        }
    }
}

#[derive(Debug, Clone, uniffi::Enum)]
pub enum ContractActionOffset {
    Block { block: BlockOffset },
    Transaction { transaction: TransactionOffset },
}

impl From<ContractActionOffset> for RustContractActionOffset {
    fn from(o: ContractActionOffset) -> Self {
        match o {
            ContractActionOffset::Block { block } => Self::Block(block.into()),
            ContractActionOffset::Transaction { transaction } => {
                Self::Transaction(transaction.into())
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum ContractActionKind {
    Deploy,
    Call,
    Update,
}

impl From<RustContractActionKind> for ContractActionKind {
    fn from(k: RustContractActionKind) -> Self {
        match k {
            RustContractActionKind::Deploy => Self::Deploy,
            RustContractActionKind::Call => Self::Call,
            RustContractActionKind::Update => Self::Update,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum TransactionKind {
    Regular,
    System,
    BridgeClaim,
}

impl From<RustTransactionKind> for TransactionKind {
    fn from(k: RustTransactionKind) -> Self {
        match k {
            RustTransactionKind::Regular => Self::Regular,
            RustTransactionKind::System => Self::System,
            RustTransactionKind::BridgeClaim => Self::BridgeClaim,
        }
    }
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct BlockRef {
    pub hash: String,
    pub height: i64,
}

impl From<RustBlockRef> for BlockRef {
    fn from(b: RustBlockRef) -> Self {
        Self {
            hash: b.hash,
            height: b.height,
        }
    }
}

impl From<BlockRef> for RustBlockRef {
    fn from(b: BlockRef) -> Self {
        Self {
            hash: b.hash,
            height: b.height,
        }
    }
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct Block {
    pub hash: String,
    pub height: i64,
    pub protocol_version: i64,
    pub timestamp: i64,
    pub author: Option<String>,
    pub ledger_parameters: String,
    pub parent: Option<BlockRef>,
}

impl From<RustBlock> for Block {
    fn from(b: RustBlock) -> Self {
        Self {
            hash: b.hash,
            height: b.height,
            protocol_version: b.protocol_version,
            timestamp: b.timestamp,
            author: b.author,
            ledger_parameters: b.ledger_parameters,
            parent: b.parent.map(Into::into),
        }
    }
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct ContractBalance {
    pub token_type: String,
    pub amount: String,
}

impl From<RustContractBalance> for ContractBalance {
    fn from(b: RustContractBalance) -> Self {
        Self {
            token_type: b.token_type,
            amount: b.amount,
        }
    }
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct ContractAction {
    pub kind: ContractActionKind,
    pub address: String,
    pub state: String,
    pub zswap_state: String,
    pub transaction_hash: String,
    pub unshielded_balances: Vec<ContractBalance>,
    pub entry_point: Option<String>,
}

impl From<RustContractAction> for ContractAction {
    fn from(a: RustContractAction) -> Self {
        Self {
            kind: a.kind.into(),
            address: a.address,
            state: a.state,
            zswap_state: a.zswap_state,
            transaction_hash: a.transaction_hash,
            unshielded_balances: a.unshielded_balances.into_iter().map(Into::into).collect(),
            entry_point: a.entry_point,
        }
    }
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct RegularTransactionData {
    pub fee: String,
    pub zswap_merkle_tree_root: String,
    pub zswap_start_index: i64,
    pub zswap_end_index: i64,
    pub identifiers: Vec<String>,
}

impl From<RustRegularTransactionData> for RegularTransactionData {
    fn from(r: RustRegularTransactionData) -> Self {
        Self {
            fee: r.fee,
            zswap_merkle_tree_root: r.zswap_merkle_tree_root,
            zswap_start_index: r.zswap_start_index,
            zswap_end_index: r.zswap_end_index,
            identifiers: r.identifiers,
        }
    }
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct BridgeClaimTransactionData {
    pub recipient: String,
    pub amount: String,
}

impl From<RustBridgeClaimTransactionData> for BridgeClaimTransactionData {
    fn from(b: RustBridgeClaimTransactionData) -> Self {
        Self {
            recipient: b.recipient,
            amount: b.amount,
        }
    }
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct DustLedgerEventRaw {
    pub kind: String,
    pub id: i64,
    pub raw: String,
    pub max_id: i64,
}

impl From<RustDustLedgerEventRaw> for DustLedgerEventRaw {
    fn from(e: RustDustLedgerEventRaw) -> Self {
        Self {
            kind: e.kind,
            id: e.id,
            raw: e.raw,
            max_id: e.max_id,
        }
    }
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct Transaction {
    pub kind: TransactionKind,
    pub id: i64,
    pub hash: String,
    pub protocol_version: i64,
    pub raw: String,
    pub block: BlockRef,
    pub regular: Option<RegularTransactionData>,
    pub bridge_claim: Option<BridgeClaimTransactionData>,
    pub dust_ledger_events: Vec<DustLedgerEventRaw>,
}

impl From<RustTransaction> for Transaction {
    fn from(t: RustTransaction) -> Self {
        Self {
            kind: t.kind.into(),
            id: t.id,
            hash: t.hash,
            protocol_version: t.protocol_version,
            raw: t.raw,
            block: t.block.into(),
            regular: t.regular.map(Into::into),
            bridge_claim: t.bridge_claim.map(Into::into),
            dust_ledger_events: t.dust_ledger_events.into_iter().map(Into::into).collect(),
        }
    }
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct MerkleTreeCollapsedUpdate {
    pub start_index: i64,
    pub end_index: i64,
    pub update: String,
    pub protocol_version: i64,
}

impl From<RustMerkleTreeCollapsedUpdate> for MerkleTreeCollapsedUpdate {
    fn from(m: RustMerkleTreeCollapsedUpdate) -> Self {
        Self {
            start_index: m.start_index,
            end_index: m.end_index,
            update: m.update,
            protocol_version: m.protocol_version,
        }
    }
}

impl From<MerkleTreeCollapsedUpdate> for RustMerkleTreeCollapsedUpdate {
    fn from(m: MerkleTreeCollapsedUpdate) -> Self {
        Self {
            start_index: m.start_index,
            end_index: m.end_index,
            update: m.update,
            protocol_version: m.protocol_version,
        }
    }
}

#[derive(uniffi::Object)]
pub struct IndexerClient {
    inner: Arc<RustHttpIndexerClient>,
}

impl IndexerClient {
    /// Borrow the wrapped HTTP client. Used by sibling modules
    /// (e.g. [`crate::indexer_queries`]) that re-export
    /// [`PublicDataProvider`](moonproof_indexer_client::PublicDataProvider)
    /// methods as free FFI functions.
    pub(crate) fn inner(&self) -> Arc<RustHttpIndexerClient> {
        self.inner.clone()
    }
}

#[uniffi::export(async_runtime = "tokio")]
impl IndexerClient {
    #[uniffi::constructor]
    pub fn new(
        #[expect(
            clippy::needless_pass_by_value,
            reason = "UniFFI passes exported arguments by value"
        )]
        base_url: String,
    ) -> Result<Arc<Self>, IndexerError> {
        let inner = RustHttpIndexerClient::new(&base_url).map_err(IndexerError::from)?;
        Ok(Arc::new(Self {
            inner: Arc::new(inner),
        }))
    }

    /// Fetch a block by hash or height. With `offset = None`, returns
    /// the latest block.
    pub async fn block(&self, offset: Option<BlockOffset>) -> Result<Option<Block>, IndexerError> {
        let result = self
            .inner
            .block(offset.map(Into::into))
            .await
            .map_err(IndexerError::from)?;
        Ok(result.map(Into::into))
    }

    /// Fetch transactions matching the offset.
    pub async fn transactions(
        &self,
        offset: TransactionOffset,
    ) -> Result<Vec<Transaction>, IndexerError> {
        let result = self
            .inner
            .transactions(offset.into())
            .await
            .map_err(IndexerError::from)?;
        Ok(result.into_iter().map(Into::into).collect())
    }

    /// Fetch the latest contract action at `address`.
    pub async fn contract_action(
        &self,
        address: String,
        offset: Option<ContractActionOffset>,
    ) -> Result<Option<ContractAction>, IndexerError> {
        let result = self
            .inner
            .contract_action(&address, offset.map(Into::into))
            .await
            .map_err(IndexerError::from)?;
        Ok(result.map(Into::into))
    }

    /// Fetch a collapsed Merkle tree update for the zswap state tree.
    pub async fn zswap_merkle_tree_collapsed_update(
        &self,
        start_index: i64,
        end_index: i64,
    ) -> Result<MerkleTreeCollapsedUpdate, IndexerError> {
        let result = self
            .inner
            .zswap_merkle_tree_collapsed_update(start_index, end_index)
            .await
            .map_err(IndexerError::from)?;
        Ok(result.into())
    }

    /// Fetch a collapsed Merkle tree update for the dust commitment tree.
    pub async fn dust_commitment_merkle_tree_update(
        &self,
        start_index: i64,
        end_index: i64,
    ) -> Result<MerkleTreeCollapsedUpdate, IndexerError> {
        let result = self
            .inner
            .dust_commitment_merkle_tree_update(start_index, end_index)
            .await
            .map_err(IndexerError::from)?;
        Ok(result.into())
    }

    /// Fetch a collapsed Merkle tree update for the dust generation tree.
    pub async fn dust_generation_merkle_tree_update(
        &self,
        start_index: i64,
        end_index: i64,
    ) -> Result<MerkleTreeCollapsedUpdate, IndexerError> {
        let result = self
            .inner
            .dust_generation_merkle_tree_update(start_index, end_index)
            .await
            .map_err(IndexerError::from)?;
        Ok(result.into())
    }
}
