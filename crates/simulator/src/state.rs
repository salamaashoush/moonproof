//! Port of midnight-wallet/packages/capabilities/src/simulation/SimulatorState.ts
//!
//! Carries the in-memory ledger plus block history and a mempool. All
//! transformations are pure functions (immutable inputs, new state
//! returned) so test code can fork and replay deterministically.
//!
//! The TS version takes `ProofErasedTransaction`. The Rust simulator
//! takes the post-prove sealed shape (`Transaction<Signature, ProofMarker,
//! PureGeneratorPedersen, InMemoryDB>` — the same shape moonproof's
//! [`crate::FinalizedTx`] wraps), since that's what the runtime hands
//! to the wallet's submission step. Proof verification is gated by
//! [`crate::strictness::StrictnessConfig`] so test code can disable it.

use std::sync::Arc;

use moonproof_ledger::base_crypto::hash::HashOutput;
use moonproof_ledger::base_crypto::time::Timestamp;
use moonproof_ledger::ledger::semantics::TransactionResult;
use moonproof_ledger::ledger::structure::{LedgerState, ProofMarker, Transaction};
use moonproof_ledger::signatures::Signature;
use moonproof_ledger::storage::db::InMemoryDB;
use moonproof_ledger::transient_crypto::commitment::PureGeneratorPedersen;

use crate::strictness::StrictnessConfig;

/// Sealed, wire-format transaction shape the simulator processes.
/// Matches `moonproof_runtime::FinalizedTx`'s inner type.
pub type SimTransaction = Transaction<Signature, ProofMarker, PureGeneratorPedersen, InMemoryDB>;

/// Per-transaction execution outcome, paired with the tx for replay.
/// Mirror of TS `BlockTransaction`.
#[derive(Debug)]
pub struct BlockTransaction {
    pub tx: Arc<SimTransaction>,
    pub result: TransactionResult<InMemoryDB>,
}

/// Produced block. Mirror of TS `Block`.
///
/// `transactions` is `Vec<Arc<BlockTransaction>>` so the block (and
/// the surrounding [`SimulatorState`]) is cheaply cloneable —
/// [`TransactionResult`] from `midnight-ledger` is not `Clone`, so
/// we share the per-tx outcome via `Arc` instead. Cheatcode snapshot
/// / revert depends on this.
#[derive(Debug, Clone)]
pub struct Block {
    pub number: u64,
    pub hash: HashOutput,
    pub timestamp: Timestamp,
    pub transactions: Vec<Arc<BlockTransaction>>,
}

/// Mempool entry — strictness is optional so the block producer can
/// override per-block. Mirror of TS `PendingTransaction`.
#[derive(Debug, Clone)]
pub struct PendingTransaction {
    pub tx: Arc<SimTransaction>,
    pub strictness: Option<StrictnessConfig>,
}

/// Ready-to-process tx with strictness assigned. Mirror of TS
/// `ReadyTransaction`.
#[derive(Debug, Clone)]
pub struct ReadyTransaction {
    pub tx: Arc<SimTransaction>,
    pub strictness: StrictnessConfig,
}

impl PendingTransaction {
    /// Resolve to a [`ReadyTransaction`], using `default` if this entry
    /// has no per-tx override. Mirror of TS `assignStrictness`.
    #[must_use]
    pub fn assign_strictness(self, default: StrictnessConfig) -> ReadyTransaction {
        ReadyTransaction {
            tx: self.tx,
            strictness: self.strictness.unwrap_or(default),
        }
    }
}

/// Block-production request shape. Mirror of TS
/// `BlockProductionRequest`. `fullness` is the 0..=1 ratio used for
/// fee calculation.
#[derive(Debug, Clone)]
pub struct BlockProductionRequest {
    pub transactions: Vec<ReadyTransaction>,
    pub fullness: f64,
}

/// Result of a successful block production. Mirror of TS `BlockInfo`.
#[derive(Debug, Clone, Copy)]
pub struct BlockInfo {
    pub block_number: u64,
    pub block_hash: HashOutput,
}

/// Top-level simulator state. Mirror of TS `SimulatorState`.
///
/// `Clone` is derived so cheatcodes can snapshot and restore the full
/// state cheaply — `LedgerState<InMemoryDB>` shares its storage via
/// `Arc` internally, so a clone here only duplicates the surrounding
/// metadata.
#[derive(Debug, Clone)]
pub struct SimulatorState {
    pub network_id: String,
    pub ledger: LedgerState<InMemoryDB>,
    /// All produced blocks in number order. Always non-empty — index 0
    /// is the genesis block produced by [`SimulatorState::blank`].
    pub blocks: Vec<Block>,
    pub mempool: Vec<PendingTransaction>,
    pub current_time: Timestamp,
}

impl SimulatorState {
    /// Create a blank state at block 0 with the given network id.
    /// Mirror of TS `blankState`.
    #[must_use]
    pub fn blank(network_id: impl Into<String>) -> Self {
        let network_id = network_id.into();
        let ledger = LedgerState::<InMemoryDB>::new(network_id.clone());
        let genesis = Block {
            number: 0,
            hash: crate::block::block_hash(0),
            timestamp: Timestamp::from_secs(0),
            transactions: Vec::new(),
        };
        Self {
            network_id,
            ledger,
            blocks: vec![genesis],
            mempool: Vec::new(),
            current_time: Timestamp::from_secs(0),
        }
    }
}
