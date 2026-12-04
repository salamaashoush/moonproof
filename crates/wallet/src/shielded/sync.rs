//! Chain-state replay for the shielded (zswap) sub-wallet.
//!
//! Port of `@midnight-ntwrk/wallet-sdk-shielded-wallet/v1/Sync.ts`'s
//! `applyUpdate` slice, adapted to the moonproof indexer subscription
//! shape (`shieldedTransactions` yielding `RelevantTransaction` /
//! `ShieldedTransactionsProgress` ticks).
//!
//! # What this does
//!
//! For each [`ShieldedTxRaw`] tick:
//!
//! - **Progress sentinel** → updates [`crate::abstractions::SyncProgress`]
//!   via [`ShieldedState::with_progress_update`] (the highest / checked
//!   / relevant indices + `is_connected = true`).
//! - **Relevant transaction** →
//!   1. If a `zswapCollapsedUpdate` is present, apply it via
//!      [`ShieldedState::apply_collapsed_update`] to fill the merkle-tree
//!      gap between the last processed index and this tx's start.
//!   2. Decode each `zswapLedgerEvent.raw` (hex → tagged
//!      `Event<InMemoryDB>`) and replay them via
//!      [`moonproof_ledger::ledger::semantics::ZswapLocalStateExt::replay_events`].
//!      Successful replays update `state.coins`, `pending_spends`,
//!      and `pending_outputs`; FAILURE transactions are no-ops (we
//!      don't emit events for them, and the wallet keeps its local
//!      view so the pending spend/output can be explicitly reverted by
//!      the caller via [`ShieldedState::apply_failed`] on the submitted
//!      offer).
//!
//! # What this does NOT do (yet)
//!
//! - Track transaction history (the TS reference fork-runs
//!   `transactionHistoryService.put` — moonproof's equivalent lands
//!   with the wallet facade).
//! - Handle `is_connected` flips on non-progress events (the TS
//!   reference sets it on every tick; we set it only on progress
//!   ticks, which is the correct signal).

use moonproof_indexer_client::{
    MerkleTreeCollapsedUpdate as IndexerMerkleUpdate, ShieldedTxRaw, ZswapLedgerEventRaw,
};
use moonproof_ledger::ledger::events::Event;
use moonproof_ledger::ledger::semantics::ZswapLocalStateExt;
use moonproof_ledger::serialize::tagged_deserialize;
use moonproof_ledger::zswap::keys::SecretKeys as ZswapSecretKeys;

use crate::error::{Result, WalletError};
use crate::shielded::ledger_adapter::Db;
use crate::shielded::state::ShieldedState;

/// Decode a hex-encoded, tagged-serialized [`Event<InMemoryDB>`]. The
/// optional `0x` prefix is tolerated.
pub fn decode_zswap_event(hex_event: &str) -> Result<Event<Db>> {
    let bytes = moonproof_utils::parse_hex(hex_event)
        .map_err(|e| WalletError::ShieldedSync(format!("hex decode: {e}")))?;
    tagged_deserialize::<Event<Db>>(&mut bytes.as_slice())
        .map_err(|e| WalletError::ShieldedSync(format!("tagged_deserialize(Event): {e}")))
}

/// Decode a [`IndexerMerkleUpdate`]'s hex `update` field into a ledger
/// [`moonproof_ledger::transient_crypto::merkle_tree::MerkleTreeCollapsedUpdate`].
fn decode_collapsed_update(
    raw: &IndexerMerkleUpdate,
) -> Result<moonproof_ledger::transient_crypto::merkle_tree::MerkleTreeCollapsedUpdate> {
    let bytes = moonproof_utils::parse_hex(&raw.update).map_err(|e| {
        WalletError::ShieldedSync(format!("zswap collapsed update hex decode: {e}"))
    })?;
    tagged_deserialize::<moonproof_ledger::transient_crypto::merkle_tree::MerkleTreeCollapsedUpdate>(
        &mut bytes.as_slice(),
    )
    .map_err(|e| {
        WalletError::ShieldedSync(format!(
            "tagged_deserialize(MerkleTreeCollapsedUpdate): {e}"
        ))
    })
}

/// Replay a list of hex-encoded zswap events into a [`ShieldedState`].
/// Mirrors [`crate::dust::sync::replay_hex_events`].
pub fn replay_hex_zswap_events(
    state: ShieldedState,
    secret_keys: &ZswapSecretKeys,
    hex_events: impl IntoIterator<Item = impl AsRef<str>>,
) -> Result<ShieldedState> {
    let events: Vec<Event<Db>> = hex_events
        .into_iter()
        .map(|h| decode_zswap_event(h.as_ref()))
        .collect::<Result<_>>()?;
    if events.is_empty() {
        return Ok(state);
    }
    let new_local = state
        .local()
        .replay_events(secret_keys, events.iter())
        .map_err(|e| WalletError::ShieldedSync(format!("replay_events: {e}")))?;
    // Rebuild the wrapping `ShieldedState` around the new local state,
    // preserving keys / network / progress.
    Ok(
        ShieldedState::init(new_local, secret_keys, state.network_id().clone())
            .with_protocol_version(state.protocol_version())
            .with_progress_update(
                Some(state.progress().applied_index),
                Some(state.progress().highest_relevant_wallet_index),
                Some(state.progress().highest_index),
                Some(state.progress().highest_relevant_index),
                Some(state.progress().is_connected),
            ),
    )
}

/// Apply the raw events carried by one indexer
/// [`ZswapLedgerEventRaw`] list, returning the updated state.
fn replay_raw_events(
    state: ShieldedState,
    secret_keys: &ZswapSecretKeys,
    events: &[ZswapLedgerEventRaw],
) -> Result<ShieldedState> {
    replay_hex_zswap_events(state, secret_keys, events.iter().map(|e| e.raw.as_str()))
}

/// Fold a sequence of [`ShieldedTxRaw`] subscription ticks into a
/// [`ShieldedState`]. Matches the TS reference's `applyUpdate` slice:
///
/// - On a `RelevantTransaction`: optionally apply the collapsed merkle
///   update, then replay the tx's zswap events.
/// - On a `ShieldedTransactionsProgress`: update the wallet's
///   `SyncProgress` indices and set `is_connected = true`.
///
/// Errors on the first tick whose payload doesn't parse — partial
/// application is intentional, matching [`crate::unshielded::sync::replay_unshielded_subscription`].
pub fn replay_relevant_transactions(
    state: ShieldedState,
    secret_keys: &ZswapSecretKeys,
    ticks: impl IntoIterator<Item = ShieldedTxRaw>,
) -> Result<ShieldedState> {
    let mut s = state;
    for tick in ticks {
        if tick.is_progress() {
            s = s.with_progress_update(
                None,
                tick.highest_relevant_zswap_end_index
                    .and_then(|v| u64::try_from(v).ok()),
                tick.highest_zswap_end_index
                    .and_then(|v| u64::try_from(v).ok()),
                tick.highest_checked_zswap_end_index
                    .and_then(|v| u64::try_from(v).ok()),
                Some(true),
            );
            continue;
        }
        if let Some(protocol_version) = tick
            .protocol_version
            .filter(|v| *v < moonproof_ledger::LEDGER_9_PROTOCOL_VERSION)
        {
            return Err(WalletError::PreForkHistory {
                height: tick.block.as_ref().map_or(-1, |b| b.height),
                protocol_version,
            });
        }
        // FAILURE transactions don't emit zswap events that change our
        // state — the chain didn't apply them. Skip the event replay
        // but still let callers see the tick by advancing
        // applied_index below.
        let status_is_failure = tick.status.as_deref() == Some("FAILURE");

        if let Some(upd) = &tick.zswap_collapsed_update {
            let decoded = decode_collapsed_update(upd)?;
            s = s.apply_collapsed_update(&decoded).map_err(|e| {
                WalletError::ShieldedSync(format!(
                    "apply_collapsed_update [{},{}]: {e:?}",
                    upd.start_index, upd.end_index
                ))
            })?;
        }

        if !status_is_failure && !tick.zswap_ledger_events.is_empty() {
            s = replay_raw_events(s, secret_keys, &tick.zswap_ledger_events)?;
        }

        // Advance `applied_index` to this tx's zswap_end_index so
        // subsequent subscription resumes skip re-processing.
        if let Some(end) = tick.zswap_end_index {
            if let Ok(end_u64) = u64::try_from(end) {
                s = s.with_progress_update(Some(end_u64), None, None, None, None);
            }
        }
    }
    Ok(s)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::abstractions::NetworkId;
    use moonproof_indexer_client::BlockRef;
    use moonproof_ledger::zswap::keys::Seed as ZswapSeed;

    fn keys_from_byte(b: u8) -> ZswapSecretKeys {
        ZswapSecretKeys::from(ZswapSeed::from([b; 32]))
    }

    fn progress_tick(highest: i64, highest_checked: i64, highest_relevant: i64) -> ShieldedTxRaw {
        ShieldedTxRaw {
            kind: "ShieldedTransactionsProgress".to_owned(),
            status: None,
            transaction_id: None,
            transaction_hash: None,
            block: None,
            block_time_secs: None,
            protocol_version: None,
            zswap_end_index: None,
            zswap_ledger_events: Vec::new(),
            zswap_collapsed_update: None,
            highest_zswap_end_index: Some(highest),
            highest_checked_zswap_end_index: Some(highest_checked),
            highest_relevant_zswap_end_index: Some(highest_relevant),
        }
    }

    fn failure_tx_tick(id: i64, end: i64) -> ShieldedTxRaw {
        ShieldedTxRaw {
            kind: "RelevantTransaction".to_owned(),
            status: Some("FAILURE".to_owned()),
            transaction_id: Some(id),
            transaction_hash: Some(format!("{id:064x}")),
            block: Some(BlockRef {
                hash: "00".to_owned(),
                height: id,
            }),
            block_time_secs: Some(1_700_000_000),
            protocol_version: Some(2_001_100),
            zswap_end_index: Some(end),
            zswap_ledger_events: Vec::new(),
            zswap_collapsed_update: None,
            highest_zswap_end_index: None,
            highest_checked_zswap_end_index: None,
            highest_relevant_zswap_end_index: None,
        }
    }

    fn empty_success_tick(id: i64, end: i64) -> ShieldedTxRaw {
        ShieldedTxRaw {
            kind: "RelevantTransaction".to_owned(),
            status: Some("SUCCESS".to_owned()),
            transaction_id: Some(id),
            transaction_hash: Some(format!("{id:064x}")),
            block: Some(BlockRef {
                hash: "00".to_owned(),
                height: id,
            }),
            block_time_secs: Some(1_700_000_000),
            protocol_version: Some(2_001_100),
            zswap_end_index: Some(end),
            zswap_ledger_events: Vec::new(),
            zswap_collapsed_update: None,
            highest_zswap_end_index: None,
            highest_checked_zswap_end_index: None,
            highest_relevant_zswap_end_index: None,
        }
    }

    #[test]
    fn a_pre_fork_transaction_stops_sync_with_a_clear_error() {
        let mut tick = empty_success_tick(7, 3);
        tick.protocol_version = Some(1_000_300);
        let keys = keys_from_byte(0x01);
        let state = ShieldedState::init_empty(&keys, NetworkId::Undeployed);
        let err = replay_relevant_transactions(state, &keys, [tick]).unwrap_err();
        assert!(
            matches!(
                err,
                WalletError::PreForkHistory {
                    height: 7,
                    protocol_version: 1_000_300
                }
            ),
            "{err}"
        );
    }

    #[test]
    fn decode_rejects_invalid_hex() {
        let err = decode_zswap_event("not-hex!").unwrap_err();
        assert!(matches!(err, WalletError::ShieldedSync(_)));
    }

    #[test]
    fn decode_rejects_truncated_payload() {
        let err = decode_zswap_event("0xabcdef").unwrap_err();
        assert!(matches!(err, WalletError::ShieldedSync(_)));
    }

    #[test]
    fn replay_empty_event_list_is_a_noop() {
        let keys = keys_from_byte(0x01);
        let s = ShieldedState::init_empty(&keys, NetworkId::Undeployed);
        let out =
            replay_hex_zswap_events(s, &keys, std::iter::empty::<&str>()).expect("empty replay");
        assert_eq!(out.coin_count(), 0);
    }

    #[test]
    fn replay_empty_ticks_is_a_noop() {
        let keys = keys_from_byte(0x02);
        let s = ShieldedState::init_empty(&keys, NetworkId::Undeployed);
        let out = replay_relevant_transactions(s, &keys, std::iter::empty()).unwrap();
        assert_eq!(out.coin_count(), 0);
        assert!(!out.progress().is_connected);
    }

    #[test]
    fn progress_tick_updates_connected_and_indices() {
        let keys = keys_from_byte(0x03);
        let s = ShieldedState::init_empty(&keys, NetworkId::Undeployed);
        let out = replay_relevant_transactions(s, &keys, [progress_tick(100, 90, 42)]).unwrap();
        assert!(out.progress().is_connected);
        assert_eq!(out.progress().highest_index, 100);
        assert_eq!(out.progress().highest_relevant_index, 90);
        assert_eq!(out.progress().highest_relevant_wallet_index, 42);
    }

    #[test]
    fn failure_transaction_advances_applied_index_without_state_change() {
        let keys = keys_from_byte(0x04);
        let s = ShieldedState::init_empty(&keys, NetworkId::Undeployed);
        let out = replay_relevant_transactions(s, &keys, [failure_tx_tick(1, 17)]).unwrap();
        assert_eq!(out.coin_count(), 0);
        assert_eq!(out.progress().applied_index, 17);
    }

    #[test]
    fn success_transaction_with_no_events_still_advances_applied_index() {
        let keys = keys_from_byte(0x05);
        let s = ShieldedState::init_empty(&keys, NetworkId::Undeployed);
        let out = replay_relevant_transactions(s, &keys, [empty_success_tick(2, 22)]).unwrap();
        assert_eq!(out.progress().applied_index, 22);
    }

    #[test]
    fn bad_zswap_event_hex_aborts_replay() {
        let keys = keys_from_byte(0x06);
        let s = ShieldedState::init_empty(&keys, NetworkId::Undeployed);
        let mut tick = empty_success_tick(3, 30);
        tick.zswap_ledger_events.push(ZswapLedgerEventRaw {
            id: 1,
            raw: "not-hex!".to_owned(),
            max_id: 1,
        });
        let err = replay_relevant_transactions(s, &keys, [tick]).unwrap_err();
        assert!(matches!(err, WalletError::ShieldedSync(_)));
    }

    #[test]
    fn bad_collapsed_update_aborts_replay() {
        let keys = keys_from_byte(0x07);
        let s = ShieldedState::init_empty(&keys, NetworkId::Undeployed);
        let mut tick = empty_success_tick(4, 44);
        tick.zswap_collapsed_update = Some(IndexerMerkleUpdate {
            start_index: 0,
            end_index: 10,
            update: "deadbeef".to_owned(),
            protocol_version: 1,
        });
        let err = replay_relevant_transactions(s, &keys, [tick]).unwrap_err();
        assert!(matches!(err, WalletError::ShieldedSync(_)));
    }

    #[test]
    fn mixed_progress_and_transactions_replay_in_order() {
        let keys = keys_from_byte(0x08);
        let s = ShieldedState::init_empty(&keys, NetworkId::Undeployed);
        let ticks = [
            progress_tick(10, 5, 0),
            empty_success_tick(1, 5),
            progress_tick(20, 15, 0),
            empty_success_tick(2, 15),
        ];
        let out = replay_relevant_transactions(s, &keys, ticks).unwrap();
        assert_eq!(out.progress().applied_index, 15);
        assert_eq!(out.progress().highest_index, 20);
        assert!(out.progress().is_connected);
    }
}
