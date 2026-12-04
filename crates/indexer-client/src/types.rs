//! Domain types mirroring the indexer GraphQL schema.
//!
//! These are the shapes consumers hold — deliberately distinct from the codegen'd
//! `graphql_client` response types so the public API stays stable across schema revisions.
//!
//! Numeric schema fields declared as `Int` use `i64` (`graphql_client`'s default for
//! GraphQL `Int`). String-amount fields (NIGHT/DUST balances, stake lovelace) stay as
//! `String` to preserve precision — these can exceed the i64 range on mainnet scales.

use serde::{Deserialize, Serialize};

// --- Blocks ----------------------------------------------------------------

/// A block offset — either a block hash (hex) or a block height.
///
/// Matches the `BlockOffset` input union in the indexer schema. At most one
/// variant should be populated per request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub enum BlockOffset {
    Hash(String),
    Height(i64),
}

/// A minimal reference to a block (hash + height only).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct BlockRef {
    pub hash: String,
    pub height: i64,
}

/// Full block metadata as returned by the indexer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct Block {
    pub hash: String,
    pub height: i64,
    pub protocol_version: i64,
    pub timestamp: i64,
    pub author: Option<String>,
    pub ledger_parameters: String,
    /// The dust commitment tree's root after this block, in the ledger's
    /// untagged serialization, hex-encoded. Absent when the indexer does
    /// not report it.
    pub dust_commitment_merkle_tree_root: Option<String>,
    /// The dust generation tree's root after this block, encoded like
    /// [`Self::dust_commitment_merkle_tree_root`].
    pub dust_generation_merkle_tree_root: Option<String>,
    pub parent: Option<BlockRef>,
}

// --- Contract actions ------------------------------------------------------

/// Which concrete variant of `ContractAction` this is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub enum ContractActionKind {
    Deploy,
    Call,
    Update,
}

/// A contract balance entry (unshielded token).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct ContractBalance {
    pub token_type: String,
    pub amount: String,
}

/// A contract action (deploy, call, or update) at a specific chain position.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct ContractAction {
    pub kind: ContractActionKind,
    pub address: String,
    pub state: String,
    pub zswap_state: String,
    pub transaction_hash: String,
    pub unshielded_balances: Vec<ContractBalance>,
    /// Populated only when `kind == Call`.
    pub entry_point: Option<String>,
}

/// Offset locating a specific contract action — by block or by transaction.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub enum ContractActionOffset {
    Block(BlockOffset),
    Transaction(TransactionOffset),
}

// --- Transactions ----------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub enum TransactionOffset {
    Hash(String),
    Identifier(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub enum TransactionKind {
    Regular,
    System,
    /// A `ClaimRewards` transaction whose `ClaimKind` is `CardanoBridge`.
    BridgeClaim,
}

/// Fields exclusive to `RegularTransaction`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct RegularTransactionData {
    pub fee: String,
    pub zswap_merkle_tree_root: String,
    pub zswap_start_index: i64,
    pub zswap_end_index: i64,
    pub identifiers: Vec<String>,
    pub transaction_result: TransactionResult,
}

/// What applying a regular transaction did to the ledger.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct TransactionResult {
    pub status: TransactionResultStatus,
    /// Each segment the ledger reported, with whether it applied. The
    /// indexer lists them only for a partial success; empty otherwise.
    pub segments: Vec<TransactionSegment>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub enum TransactionResultStatus {
    Success,
    PartialSuccess,
    Failure,
}

/// One segment of a [`TransactionResult`]. Segment 0 is the guaranteed
/// segment; every other id is a fallible one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct TransactionSegment {
    pub id: u16,
    pub success: bool,
}

/// Fields exclusive to `BridgeClaimTransaction`. `amount` is a
/// 16-byte big-endian u128.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct BridgeClaimTransactionData {
    pub recipient: String,
    pub amount: String,
}

/// One element of `Transaction.dustLedgerEvents`. The `raw` field is a
/// hex-encoded, tagged-serialized `moonproof_ledger::ledger::events::Event<InMemoryDB>` —
/// downstream wallet code (the dust sub-wallet) can deserialize it via
/// `tagged_deserialize` and replay into a `DustLocalState`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct DustLedgerEventRaw {
    /// GraphQL `__typename` — one of `DustInitialUtxo`,
    /// `DustSpendProcessed`, `DustGenerationDtimeUpdate`. We propagate it
    /// for diagnostics; the deserialized event carries the same info.
    pub kind: String,
    /// Per-source-stream sequence id; used for resumable subscription.
    pub id: i64,
    /// Hex-encoded `moonproof_ledger::ledger::events::Event<InMemoryDB>`.
    pub raw: String,
    /// The maximum event id seen by the indexer at the time of this query.
    pub max_id: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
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

// --- Unshielded transactions subscription ---------------------------------

/// One unshielded UTXO as returned by the `unshieldedTransactions`
/// subscription — the indexer's own view of a transparent UTXO.
///
/// Fields mirror the GraphQL `UnshieldedUtxo` type verbatim:
/// - `owner`: Bech32m-encoded unshielded address
/// - `token_type`: hex-encoded serialized ledger token type (32 bytes; the
///   all-zero hash is `NIGHT`)
/// - `value`: u128 quantity, sent as a string by the indexer to avoid
///   JS precision loss — parse via `u128::from_str`
/// - `intent_hash`: 32-byte intent hash (hex)
/// - `output_index`: 0-based index within the producing offer
/// - `ctime`: creation time in seconds since the UNIX epoch (optional on
///   UTXOs that haven't yet been stamped — genesis `ClaimRewards` outputs
///   get a ctime once the block applies)
/// - `initial_nonce`: hex-encoded nonce used for DUST generation tracking
/// - `registered_for_dust_generation`: whether this UTXO is currently
///   registered as a dust-generating input
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct UnshieldedUtxoRaw {
    pub owner: String,
    pub token_type: String,
    pub value: String,
    pub intent_hash: String,
    pub output_index: i64,
    pub ctime: Option<i64>,
    pub initial_nonce: String,
    pub registered_for_dust_generation: bool,
}

/// One tick of the `unshieldedTransactions` subscription. The union
/// resolves to either a concrete transaction (with created/spent UTXO
/// lists) or a progress sentinel that carries the current `max` id.
///
/// We flatten the union into a single type rather than a Rust enum so
/// callers can inspect `highest_transaction_id` cheaply without needing
/// to match on every tick — progress events set
/// `highest_transaction_id = Some(max)` and leave the created/spent
/// vectors empty.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct UnshieldedTxRaw {
    /// GraphQL `__typename` — `"UnshieldedTransaction"` or
    /// `"UnshieldedTransactionsProgress"`.
    pub kind: String,
    /// `"SUCCESS"`, `"FAILURE"`, or `"PARTIAL_SUCCESS"` for a
    /// [`RegularTransaction`]; `"SUCCESS"` for a system transaction
    /// (which carries no `transactionResult`); `None` for progress
    /// sentinels.
    pub status: Option<String>,
    /// Id of the containing transaction. `None` on progress sentinels.
    pub transaction_id: Option<i64>,
    /// Hex-encoded transaction hash. `None` on progress sentinels.
    pub transaction_hash: Option<String>,
    /// Block that the transaction landed in. `None` on progress sentinels.
    pub block: Option<BlockRef>,
    /// Block timestamp in **seconds** since the UNIX epoch. The indexer's
    /// `Block.timestamp` field is in milliseconds; this field is the
    /// divided value for direct use as `UtxoMeta.ctime`. `None` on
    /// progress sentinels.
    pub block_time_secs: Option<i64>,
    /// UTXOs created by this transaction that belong to the subscribed
    /// address. Empty on progress sentinels.
    pub created_utxos: Vec<UnshieldedUtxoRaw>,
    /// UTXOs spent by this transaction that belong to the subscribed
    /// address. Empty on progress sentinels.
    pub spent_utxos: Vec<UnshieldedUtxoRaw>,
    /// On `UnshieldedTransactionsProgress` ticks: the highest transaction
    /// id the indexer has seen so far. `None` on real transactions — we
    /// don't echo the transaction id into this field, to keep progress
    /// detection unambiguous.
    pub highest_transaction_id: Option<i64>,
}

impl UnshieldedTxRaw {
    /// True when this tick is a `UnshieldedTransactionsProgress` sentinel
    /// (carries no transaction payload, only `highest_transaction_id`).
    #[inline]
    #[must_use]
    pub fn is_progress(&self) -> bool {
        self.kind == "UnshieldedTransactionsProgress"
    }

    /// True when this tick is a concrete `UnshieldedTransaction`.
    #[inline]
    #[must_use]
    pub fn is_transaction(&self) -> bool {
        self.kind == "UnshieldedTransaction"
    }
}

// --- Shielded transactions subscription ----------------------------------

/// One tick of the `shieldedTransactions` subscription. The union
/// resolves to either a [`RelevantTransaction`] (a regular transaction
/// relevant for the subscribing wallet, with optional zswap-tree
/// collapsed update) or a [`ShieldedTransactionsProgress`] sentinel.
///
/// Flattened into a single type so callers don't have to match on
/// every tick; progress entries leave `transaction_id` / `block` etc.
/// empty and populate the `highest_*_zswap_end_index` fields.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct ShieldedTxRaw {
    /// GraphQL `__typename` — `"RelevantTransaction"` or
    /// `"ShieldedTransactionsProgress"`.
    pub kind: String,
    /// `"SUCCESS"`, `"FAILURE"`, or `"PARTIAL_SUCCESS"` for a
    /// [`RegularTransaction`]. `None` on progress sentinels.
    pub status: Option<String>,
    /// Transaction id — `None` on progress sentinels.
    pub transaction_id: Option<i64>,
    /// Transaction hash — `None` on progress sentinels.
    pub transaction_hash: Option<String>,
    /// Block that the transaction landed in. `None` on progress sentinels.
    pub block: Option<BlockRef>,
    /// Block timestamp in **seconds** since the UNIX epoch. Indexer's
    /// `Block.timestamp` is milliseconds; this field is pre-divided so
    /// callers can feed it into ledger `Timestamp::from_secs` directly.
    /// `None` on progress sentinels.
    pub block_time_secs: Option<i64>,
    /// Protocol version the transaction was applied under, which names
    /// the ledger generation its raw events are encoded for. `None` on
    /// progress sentinels.
    pub protocol_version: Option<u32>,
    /// Exclusive zswap end index — the next free slot in the zswap
    /// commitment tree after applying this tx. `None` on progress.
    pub zswap_end_index: Option<i64>,
    /// Hex-encoded, tagged-serialized zswap ledger events for this
    /// transaction. Empty on progress sentinels.
    pub zswap_ledger_events: Vec<ZswapLedgerEventRaw>,
    /// Collapsed zswap-tree update filling in the gap between the
    /// subscription's current index and this transaction's start
    /// index. `None` if there was no gap. Always `None` on progress.
    pub zswap_collapsed_update: Option<MerkleTreeCollapsedUpdate>,
    /// On progress ticks: the highest zswap end index the indexer has
    /// seen. Drives `SyncProgress::highest_index`. `None` on real
    /// transactions.
    pub highest_zswap_end_index: Option<i64>,
    /// On progress ticks: the highest zswap end index checked for
    /// relevance (== `highest_*` eventually). `None` on real
    /// transactions.
    pub highest_checked_zswap_end_index: Option<i64>,
    /// On progress ticks: the highest zswap end index for all
    /// transactions that proved relevant for the subscribing wallet.
    /// Drives `SyncProgress::highest_relevant_wallet_index`.
    pub highest_relevant_zswap_end_index: Option<i64>,
}

impl ShieldedTxRaw {
    #[inline]
    #[must_use]
    pub fn is_progress(&self) -> bool {
        self.kind == "ShieldedTransactionsProgress"
    }

    #[inline]
    #[must_use]
    pub fn is_transaction(&self) -> bool {
        self.kind == "RelevantTransaction"
    }
}

/// One zswap ledger event as delivered by the indexer. The `raw` field
/// is a hex-encoded, tagged-serialized
/// `moonproof_ledger::ledger::events::Event<InMemoryDB>` — downstream wallet
/// code can deserialize it via `tagged_deserialize` and replay into a
/// `ZswapLocalState`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct ZswapLedgerEventRaw {
    /// Per-source-stream sequence id.
    pub id: i64,
    /// Hex-encoded `moonproof_ledger::ledger::events::Event<InMemoryDB>`.
    pub raw: String,
    /// Highest event id the indexer has seen.
    pub max_id: i64,
}

// --- Zswap / merkle --------------------------------------------------------

/// A collapsed Merkle tree update between two indices.
///
/// Used for zswap state, dust commitment tree, and dust generation tree —
/// all three expose the same shape.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct MerkleTreeCollapsedUpdate {
    pub start_index: i64,
    pub end_index: i64,
    pub update: String,
    pub protocol_version: i64,
}

// --- Dust ------------------------------------------------------------------

/// Dust-generation snapshot for one Cardano reward address.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct DustGenerationStatus {
    pub cardano_reward_address: String,
    pub dust_address: Option<String>,
    pub registered: bool,
    pub night_balance: String,
    pub generation_rate: String,
    pub max_capacity: String,
    pub current_capacity: String,
    pub utxo_tx_hash: Option<String>,
    pub utxo_output_index: Option<i64>,
}

/// All active dust registrations for a Cardano reward address.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct DustGenerations {
    pub cardano_reward_address: String,
    pub registrations: Vec<DustRegistration>,
}

/// A single dust registration with aggregated generation stats.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct DustRegistration {
    pub dust_address: String,
    pub valid: bool,
    pub night_balance: String,
    pub generation_rate: String,
    pub max_capacity: String,
    pub current_capacity: String,
    pub utxo_tx_hash: Option<String>,
    pub utxo_output_index: Option<i64>,
}

// --- Block subscription ---------------------------------------------------

/// One tick from the `blocks` subscription — the full
/// [`Block`]-equivalent metadata plus a list of the transactions that
/// landed in this block (by id + hash). The raw transaction bytes are
/// not fetched here; callers that need them can issue a
/// [`PublicDataProvider::transaction`](crate::PublicDataProvider)
/// lookup keyed by id or hash.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct BlockTickRaw {
    pub hash: String,
    pub height: i64,
    pub protocol_version: i64,
    /// Milliseconds since the UNIX epoch — the indexer's native unit
    /// (see VISION.md "Lessons learned"). Callers that care about
    /// seconds should divide by 1000.
    pub timestamp_ms: i64,
    pub author: Option<String>,
    pub zswap_merkle_tree_root: String,
    pub ledger_parameters: String,
    pub parent_hash: Option<String>,
    pub parent_height: Option<i64>,
    pub transactions: Vec<BlockTickTransactionRef>,
}

/// Minimal transaction descriptor returned inside [`BlockTickRaw::transactions`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct BlockTickTransactionRef {
    pub kind: TransactionKind,
    pub id: i64,
    pub hash: String,
}

// --- Contract actions subscription ----------------------------------------

/// One tick from the `contractActions(address)` subscription. Carries the
/// action kind (Deploy / Call / Update), its serialized state blobs, its
/// unshielded balance list, and the parent transaction descriptor.
///
/// This mirrors [`ContractAction`] but is sourced from the subscription
/// stream — callers that need the full transaction body should issue a
/// [`PublicDataProvider::transaction`](crate::PublicDataProvider) lookup
/// keyed by the returned `transaction_hash`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct ContractActionTickRaw {
    pub kind: ContractActionKind,
    pub address: String,
    pub state: String,
    pub zswap_state: String,
    pub unshielded_balances: Vec<ContractBalance>,
    /// Populated only for [`ContractActionKind::Call`].
    pub entry_point: Option<String>,
    pub transaction_id: i64,
    pub transaction_hash: String,
    pub block: BlockRef,
}

// --- Dust generations subscription ----------------------------------------

/// One tick from the
/// `dustGenerations(dustAddress, blockHash, dtimeCutoffHeight)`
/// subscription — a [`DustGenerationsItemRaw`] entry, a
/// [`DustGenerationDtimeUpdateRaw`] delta, or a
/// [`DustGenerationsProgressRaw`] sentinel.
///
/// Items and the progress sentinel carry an optional
/// [`MerkleTreeCollapsedUpdate`] that fills the gap between the previous
/// entry and this one (for items) or covers the remaining range (for the
/// terminal progress tick). Dtime updates are emitted first, ahead of
/// the snapshot, and carry no tree update.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct DustGenerationsTickRaw {
    pub kind: String,
    pub item: Option<DustGenerationsItemRaw>,
    pub dtime_update: Option<DustGenerationDtimeUpdateRaw>,
    pub progress: Option<DustGenerationsProgressRaw>,
}

impl DustGenerationsTickRaw {
    #[inline]
    #[must_use]
    pub fn is_item(&self) -> bool {
        self.item.is_some()
    }

    #[inline]
    #[must_use]
    pub fn is_dtime_update(&self) -> bool {
        self.dtime_update.is_some()
    }

    #[inline]
    #[must_use]
    pub fn is_progress(&self) -> bool {
        self.progress.is_some()
    }
}

/// The `DustGenerationDtimeUpdateItem` payload — the dtime a generation
/// was stamped with when its backing NIGHT UTXO was spent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct DustGenerationDtimeUpdateRaw {
    pub generation_mt_index: i64,
    pub owner: String,
    pub night_utxo_hash: String,
    /// Destruction time, seconds since the UNIX epoch.
    pub new_dtime: i64,
    pub transaction_id: i64,
    pub transaction_hash: String,
    pub tree_insertion_path: String,
}

/// The `DustGenerationsItem` payload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct DustGenerationsItemRaw {
    pub commitment_mt_index: i64,
    pub generation_mt_index: i64,
    pub owner: String,
    /// String-encoded `u128` — STAR value backing the generation.
    pub value: String,
    /// String-encoded `u128` — DUST at creation (SPECK).
    pub initial_value: String,
    pub backing_night: String,
    /// Creation timestamp, seconds since the UNIX epoch.
    pub ctime: i64,
    pub transaction_id: i64,
    pub transaction_hash: String,
    pub collapsed_merkle_tree: Option<MerkleTreeCollapsedUpdate>,
}

/// The `DustGenerationsProgress` payload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct DustGenerationsProgressRaw {
    pub highest_index: i64,
    pub collapsed_merkle_tree: Option<MerkleTreeCollapsedUpdate>,
}

// --- Nullifier match subscriptions ----------------------------------------

/// One tick from the
/// `dustNullifierTransactions(nullifierLeBytesPrefixes)` subscription —
/// a block-context reference to a transaction that contains a matching
/// dust nullifier.
///
/// Callers use this to know WHICH transactions they need to fetch and
/// replay without the indexer learning the full nullifier.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct DustNullifierMatchRaw {
    pub nullifier_le_bytes: String,
    pub commitment_le_bytes: String,
    pub transaction_id: i64,
    pub transaction_hash: String,
    pub block_hash: String,
    pub block_height: i64,
}

/// One tick from the `shieldedNullifierTransactions(nullifierPrefixes)`
/// subscription — the zswap equivalent of [`DustNullifierMatchRaw`].
///
/// The schema exposes fewer fields than the dust variant (no
/// `commitment`), matching the TS reference.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct ShieldedNullifierMatchRaw {
    pub nullifier: String,
    pub transaction_id: i64,
    pub block_hash: String,
    pub block_height: i64,
}

// --- Governance history ----------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct DParameterChange {
    pub block_height: i64,
    pub block_hash: String,
    pub timestamp: i64,
    pub num_permissioned_candidates: i64,
    pub num_registered_candidates: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct TermsAndConditionsChange {
    pub block_height: i64,
    pub block_hash: String,
    pub timestamp: i64,
    pub hash: String,
    pub url: String,
}

// --- SPO identity / metadata ----------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct SpoIdentity {
    pub pool_id_hex: String,
    pub mainchain_pubkey_hex: String,
    pub sidechain_pubkey_hex: String,
    pub aura_pubkey_hex: Option<String>,
    pub validator_class: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct PoolMetadata {
    pub pool_id_hex: String,
    pub hex_id: Option<String>,
    pub name: Option<String>,
    pub ticker: Option<String>,
    pub homepage_url: Option<String>,
    pub logo_url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct Spo {
    pub pool_id_hex: String,
    pub validator_class: String,
    pub sidechain_pubkey_hex: String,
    pub aura_pubkey_hex: Option<String>,
    pub name: Option<String>,
    pub ticker: Option<String>,
    pub homepage_url: Option<String>,
    pub logo_url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct SpoComposite {
    pub identity: Option<SpoIdentity>,
    pub metadata: Option<PoolMetadata>,
    pub performance: Vec<EpochPerf>,
}

// --- Epoch / committee -----------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct EpochInfo {
    pub epoch_no: i64,
    pub duration_seconds: i64,
    pub elapsed_seconds: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct EpochPerf {
    pub epoch_no: i64,
    pub spo_sk_hex: String,
    pub produced: i64,
    pub expected: i64,
    pub identity_label: Option<String>,
    pub stake_snapshot: Option<String>,
    pub pool_id_hex: Option<String>,
    pub validator_class: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct CommitteeMember {
    pub epoch_no: i64,
    pub position: i64,
    pub sidechain_pubkey_hex: String,
    pub expected_slots: i64,
    pub aura_pubkey_hex: Option<String>,
    pub pool_id_hex: Option<String>,
    pub spo_sk_hex: Option<String>,
}

// --- Registration stats ----------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct RegisteredTotals {
    pub epoch_no: i64,
    pub total_registered: i64,
    pub newly_registered: i64,
}

/// Registration statistics for an epoch.
///
/// `dparam` is a `Float` in schema and is therefore not `Eq`-comparable; omitted
/// from the `Eq` derive. We still keep `PartialEq` for convenience.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct RegisteredStat {
    pub epoch_no: i64,
    pub federated_valid_count: i64,
    pub federated_invalid_count: i64,
    pub registered_valid_count: i64,
    pub registered_invalid_count: i64,
    pub dparam: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct PresenceEvent {
    pub epoch_no: i64,
    pub id_key: String,
    pub source: String,
    pub status: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct FirstValidEpoch {
    pub id_key: String,
    pub first_valid_epoch: i64,
}

// --- Stake distribution ----------------------------------------------------

/// Stake share information for an SPO (mainchain-sourced, e.g. Blockfrost).
///
/// `Float` fields are not `Eq`-comparable.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct StakeShare {
    pub pool_id_hex: String,
    pub name: Option<String>,
    pub ticker: Option<String>,
    pub homepage_url: Option<String>,
    pub logo_url: Option<String>,
    pub live_stake: Option<String>,
    pub active_stake: Option<String>,
    pub live_delegators: Option<i64>,
    pub live_saturation: Option<f64>,
    pub declared_pledge: Option<String>,
    pub live_pledge: Option<String>,
    pub stake_share: Option<f64>,
}

// --- Session ---------------------------------------------------------------

/// Options passed to the `connect` mutation to seed wallet-session scanning.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct ConnectOptions {
    /// Transaction index to start searching for relevant transactions (inclusive).
    pub start_index: Option<i64>,
}
