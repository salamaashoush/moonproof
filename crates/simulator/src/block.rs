//! Block-context construction + deterministic block hashing.
//!
//! Mirror of TS `blockHash` and `nextBlockContextFromBlock`. The hash
//! is purely a deterministic function of the block number — the
//! simulator doesn't need real block hashes since there's no consensus
//! layer.

use moonproof_ledger::base_crypto::hash::HashOutput;
use moonproof_ledger::base_crypto::time::Timestamp;
use moonproof_ledger::onchain_runtime::context::BlockContext;
use sha2::{Digest, Sha256};

use crate::state::Block;

/// Compute a deterministic 32-byte hash for the given block number.
/// Mirror of TS `blockHash` (which produces a hex-encoded SHA-256 of
/// the string `"block-N"`).
#[must_use]
pub fn block_hash(block_number: u64) -> HashOutput {
    let mut h = Sha256::new();
    h.update(format!("block-{block_number}").as_bytes());
    let digest = h.finalize();
    let mut out = [0u8; 32];
    out.copy_from_slice(&digest);
    HashOutput(out)
}

/// Compute the [`BlockContext`] that should accompany the *next* block
/// produced after `previous_block`. Mirror of TS
/// `nextBlockContextFromBlock`.
#[must_use]
pub fn next_block_context_from_block(
    previous_block: Option<&Block>,
    block_time: Timestamp,
) -> BlockContext {
    let next_number = previous_block.map_or(0, |b| b.number + 1);
    let parent_block_hash = block_hash(next_number);
    let last_block_time = previous_block.map_or(block_time, |b| b.timestamp);
    let tblock_err = 1u32;

    BlockContext {
        tblock: block_time,
        tblock_err,
        parent_block_hash,
        last_block_time,
    }
}
