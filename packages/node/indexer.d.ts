// Generated from crates/indexer-client/src/types.rs by
// `MOONPROOF_UPDATE_TS=1 cargo test -p moonproof-indexer-client --test typescript`.

export type BlockOffset = { "Hash": string } | { "Height": number };

export type BlockRef = { hash: string, height: number, };

export type Block = { hash: string, height: number, protocolVersion: number, timestamp: number, author: string | null, ledgerParameters: string, 
/**
 * The dust commitment tree's root after this block, in the ledger's
 * untagged serialization, hex-encoded. Absent when the indexer does
 * not report it.
 */
dustCommitmentMerkleTreeRoot: string | null, 
/**
 * The dust generation tree's root after this block, encoded like
 * [`Self::dust_commitment_merkle_tree_root`].
 */
dustGenerationMerkleTreeRoot: string | null, parent: BlockRef | null, };

export type ContractActionKind = "Deploy" | "Call" | "Update";

export type ContractBalance = { tokenType: string, amount: string, };

export type ContractAction = { kind: ContractActionKind, address: string, state: string, zswapState: string, transactionHash: string, unshieldedBalances: Array<ContractBalance>, 
/**
 * Populated only when `kind == Call`.
 */
entryPoint: string | null, };

export type ContractActionOffset = { "Block": BlockOffset } | { "Transaction": TransactionOffset };

export type TransactionOffset = { "Hash": string } | { "Identifier": string };

export type TransactionKind = "Regular" | "System" | "BridgeClaim";

export type RegularTransactionData = { fee: string, zswapMerkleTreeRoot: string, zswapStartIndex: number, zswapEndIndex: number, identifiers: Array<string>, transactionResult: TransactionResult, };

export type TransactionResult = { status: TransactionResultStatus, 
/**
 * Each segment the ledger reported, with whether it applied. The
 * indexer lists them only for a partial success; empty otherwise.
 */
segments: Array<TransactionSegment>, };

export type TransactionResultStatus = "Success" | "PartialSuccess" | "Failure";

export type TransactionSegment = { id: number, success: boolean, };

export type BridgeClaimTransactionData = { recipient: string, amount: string, };

export type DustLedgerEventRaw = { 
/**
 * GraphQL `__typename` — one of `DustInitialUtxo`,
 * `DustSpendProcessed`, `DustGenerationDtimeUpdate`. We propagate it
 * for diagnostics; the deserialized event carries the same info.
 */
kind: string, 
/**
 * Per-source-stream sequence id; used for resumable subscription.
 */
id: number, 
/**
 * Hex-encoded `moonproof_ledger::ledger::events::Event<InMemoryDB>`.
 */
raw: string, 
/**
 * The maximum event id seen by the indexer at the time of this query.
 */
maxId: number, };

export type Transaction = { kind: TransactionKind, id: number, hash: string, protocolVersion: number, raw: string, block: BlockRef, regular: RegularTransactionData | null, bridgeClaim: BridgeClaimTransactionData | null, dustLedgerEvents: Array<DustLedgerEventRaw>, };

export type UnshieldedUtxoRaw = { owner: string, tokenType: string, value: string, intentHash: string, outputIndex: number, ctime: number | null, initialNonce: string, registeredForDustGeneration: boolean, };

export type UnshieldedTxRaw = { 
/**
 * GraphQL `__typename` — `"UnshieldedTransaction"` or
 * `"UnshieldedTransactionsProgress"`.
 */
kind: string, 
/**
 * `"SUCCESS"`, `"FAILURE"`, or `"PARTIAL_SUCCESS"` for a
 * [`RegularTransaction`]; `"SUCCESS"` for a system transaction
 * (which carries no `transactionResult`); `None` for progress
 * sentinels.
 */
status: string | null, 
/**
 * Id of the containing transaction. `None` on progress sentinels.
 */
transactionId: number | null, 
/**
 * Hex-encoded transaction hash. `None` on progress sentinels.
 */
transactionHash: string | null, 
/**
 * Block that the transaction landed in. `None` on progress sentinels.
 */
block: BlockRef | null, 
/**
 * Block timestamp in **seconds** since the UNIX epoch. The indexer's
 * `Block.timestamp` field is in milliseconds; this field is the
 * divided value for direct use as `UtxoMeta.ctime`. `None` on
 * progress sentinels.
 */
blockTimeSecs: number | null, 
/**
 * UTXOs created by this transaction that belong to the subscribed
 * address. Empty on progress sentinels.
 */
createdUtxos: Array<UnshieldedUtxoRaw>, 
/**
 * UTXOs spent by this transaction that belong to the subscribed
 * address. Empty on progress sentinels.
 */
spentUtxos: Array<UnshieldedUtxoRaw>, 
/**
 * On `UnshieldedTransactionsProgress` ticks: the highest transaction
 * id the indexer has seen so far. `None` on real transactions — we
 * don't echo the transaction id into this field, to keep progress
 * detection unambiguous.
 */
highestTransactionId: number | null, };

export type ShieldedTxRaw = { 
/**
 * GraphQL `__typename` — `"RelevantTransaction"` or
 * `"ShieldedTransactionsProgress"`.
 */
kind: string, 
/**
 * `"SUCCESS"`, `"FAILURE"`, or `"PARTIAL_SUCCESS"` for a
 * [`RegularTransaction`]. `None` on progress sentinels.
 */
status: string | null, 
/**
 * Transaction id — `None` on progress sentinels.
 */
transactionId: number | null, 
/**
 * Transaction hash — `None` on progress sentinels.
 */
transactionHash: string | null, 
/**
 * Block that the transaction landed in. `None` on progress sentinels.
 */
block: BlockRef | null, 
/**
 * Block timestamp in **seconds** since the UNIX epoch. Indexer's
 * `Block.timestamp` is milliseconds; this field is pre-divided so
 * callers can feed it into ledger `Timestamp::from_secs` directly.
 * `None` on progress sentinels.
 */
blockTimeSecs: number | null, 
/**
 * Protocol version the transaction was applied under, which names
 * the ledger generation its raw events are encoded for. `None` on
 * progress sentinels.
 */
protocolVersion: number | null, 
/**
 * Exclusive zswap end index — the next free slot in the zswap
 * commitment tree after applying this tx. `None` on progress.
 */
zswapEndIndex: number | null, 
/**
 * Hex-encoded, tagged-serialized zswap ledger events for this
 * transaction. Empty on progress sentinels.
 */
zswapLedgerEvents: Array<ZswapLedgerEventRaw>, 
/**
 * Collapsed zswap-tree update filling in the gap between the
 * subscription's current index and this transaction's start
 * index. `None` if there was no gap. Always `None` on progress.
 */
zswapCollapsedUpdate: MerkleTreeCollapsedUpdate | null, 
/**
 * On progress ticks: the highest zswap end index the indexer has
 * seen. Drives `SyncProgress::highest_index`. `None` on real
 * transactions.
 */
highestZswapEndIndex: number | null, 
/**
 * On progress ticks: the highest zswap end index checked for
 * relevance (== `highest_*` eventually). `None` on real
 * transactions.
 */
highestCheckedZswapEndIndex: number | null, 
/**
 * On progress ticks: the highest zswap end index for all
 * transactions that proved relevant for the subscribing wallet.
 * Drives `SyncProgress::highest_relevant_wallet_index`.
 */
highestRelevantZswapEndIndex: number | null, };

export type ZswapLedgerEventRaw = { 
/**
 * Per-source-stream sequence id.
 */
id: number, 
/**
 * Hex-encoded `moonproof_ledger::ledger::events::Event<InMemoryDB>`.
 */
raw: string, 
/**
 * Highest event id the indexer has seen.
 */
maxId: number, };

export type MerkleTreeCollapsedUpdate = { startIndex: number, endIndex: number, update: string, protocolVersion: number, };

export type DustGenerationStatus = { cardanoRewardAddress: string, dustAddress: string | null, registered: boolean, nightBalance: string, generationRate: string, maxCapacity: string, currentCapacity: string, utxoTxHash: string | null, utxoOutputIndex: number | null, };

export type DustGenerations = { cardanoRewardAddress: string, registrations: Array<DustRegistration>, };

export type DustRegistration = { dustAddress: string, valid: boolean, nightBalance: string, generationRate: string, maxCapacity: string, currentCapacity: string, utxoTxHash: string | null, utxoOutputIndex: number | null, };

export type BlockTickRaw = { hash: string, height: number, protocolVersion: number, 
/**
 * Milliseconds since the UNIX epoch — the indexer's native unit
 * (see VISION.md "Lessons learned"). Callers that care about
 * seconds should divide by 1000.
 */
timestampMs: number, author: string | null, zswapMerkleTreeRoot: string, ledgerParameters: string, parentHash: string | null, parentHeight: number | null, transactions: Array<BlockTickTransactionRef>, };

export type BlockTickTransactionRef = { kind: TransactionKind, id: number, hash: string, };

export type ContractActionTickRaw = { kind: ContractActionKind, address: string, state: string, zswapState: string, unshieldedBalances: Array<ContractBalance>, 
/**
 * Populated only for [`ContractActionKind::Call`].
 */
entryPoint: string | null, transactionId: number, transactionHash: string, block: BlockRef, };

export type DustGenerationsTickRaw = { kind: string, item: DustGenerationsItemRaw | null, dtimeUpdate: DustGenerationDtimeUpdateRaw | null, progress: DustGenerationsProgressRaw | null, };

export type DustGenerationDtimeUpdateRaw = { generationMtIndex: number, owner: string, nightUtxoHash: string, 
/**
 * Destruction time, seconds since the UNIX epoch.
 */
newDtime: number, transactionId: number, transactionHash: string, treeInsertionPath: string, };

export type DustGenerationsItemRaw = { commitmentMtIndex: number, generationMtIndex: number, owner: string, 
/**
 * String-encoded `u128` — STAR value backing the generation.
 */
value: string, 
/**
 * String-encoded `u128` — DUST at creation (SPECK).
 */
initialValue: string, backingNight: string, 
/**
 * Creation timestamp, seconds since the UNIX epoch.
 */
ctime: number, transactionId: number, transactionHash: string, collapsedMerkleTree: MerkleTreeCollapsedUpdate | null, };

export type DustGenerationsProgressRaw = { highestIndex: number, collapsedMerkleTree: MerkleTreeCollapsedUpdate | null, };

export type DustNullifierMatchRaw = { nullifierLeBytes: string, commitmentLeBytes: string, transactionId: number, transactionHash: string, blockHash: string, blockHeight: number, };

export type ShieldedNullifierMatchRaw = { nullifier: string, transactionId: number, blockHash: string, blockHeight: number, };

export type DParameterChange = { blockHeight: number, blockHash: string, timestamp: number, numPermissionedCandidates: number, numRegisteredCandidates: number, };

export type TermsAndConditionsChange = { blockHeight: number, blockHash: string, timestamp: number, hash: string, url: string, };

export type SpoIdentity = { poolIdHex: string, mainchainPubkeyHex: string, sidechainPubkeyHex: string, auraPubkeyHex: string | null, validatorClass: string, };

export type PoolMetadata = { poolIdHex: string, hexId: string | null, name: string | null, ticker: string | null, homepageUrl: string | null, logoUrl: string | null, };

export type Spo = { poolIdHex: string, validatorClass: string, sidechainPubkeyHex: string, auraPubkeyHex: string | null, name: string | null, ticker: string | null, homepageUrl: string | null, logoUrl: string | null, };

export type SpoComposite = { identity: SpoIdentity | null, metadata: PoolMetadata | null, performance: Array<EpochPerf>, };

export type EpochInfo = { epochNo: number, durationSeconds: number, elapsedSeconds: number, };

export type EpochPerf = { epochNo: number, spoSkHex: string, produced: number, expected: number, identityLabel: string | null, stakeSnapshot: string | null, poolIdHex: string | null, validatorClass: string | null, };

export type CommitteeMember = { epochNo: number, position: number, sidechainPubkeyHex: string, expectedSlots: number, auraPubkeyHex: string | null, poolIdHex: string | null, spoSkHex: string | null, };

export type RegisteredTotals = { epochNo: number, totalRegistered: number, newlyRegistered: number, };

export type RegisteredStat = { epochNo: number, federatedValidCount: number, federatedInvalidCount: number, registeredValidCount: number, registeredInvalidCount: number, dparam: number | null, };

export type PresenceEvent = { epochNo: number, idKey: string, source: string, status: string | null, };

export type FirstValidEpoch = { idKey: string, firstValidEpoch: number, };

export type StakeShare = { poolIdHex: string, name: string | null, ticker: string | null, homepageUrl: string | null, logoUrl: string | null, liveStake: string | null, activeStake: string | null, liveDelegators: number | null, liveSaturation: number | null, declaredPledge: string | null, livePledge: string | null, stakeShare: number | null, };

export type ConnectOptions = { 
/**
 * Transaction index to start searching for relevant transactions (inclusive).
 */
startIndex: number | null, };
