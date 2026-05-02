//! Smoke test: blank state, mempool round-trip, time advancement.
//! Doesn't apply real transactions yet — that needs a fixture from
//! `crates/test-fixtures` once the simulator's tx-fixture path lands.

use moonproof_simulator::accessors::{
    get_current_block_number, get_current_time, get_last_block, has_pending_transactions,
};
use moonproof_simulator::block::{block_hash, next_block_context_from_block};
use moonproof_simulator::state::SimulatorState;
use moonproof_simulator::strictness::StrictnessConfig;
use moonproof_simulator::time::advance_time;

#[test]
fn blank_state_has_genesis_block() {
    let state = SimulatorState::blank("undeployed");
    assert_eq!(state.network_id, "undeployed");
    assert_eq!(state.blocks.len(), 1);
    assert_eq!(get_current_block_number(&state), 0);
    assert_eq!(get_last_block(&state).number, 0);
    assert!(!has_pending_transactions(&state));
}

#[test]
fn block_hash_is_deterministic() {
    let h0 = block_hash(0);
    let h0_again = block_hash(0);
    let h1 = block_hash(1);
    assert_eq!(h0, h0_again);
    assert_ne!(h0, h1);
}

#[test]
fn next_block_context_advances_number() {
    let state = SimulatorState::blank("undeployed");
    let ctx = next_block_context_from_block(state.blocks.last(), state.current_time);
    assert_eq!(ctx.parent_block_hash, block_hash(1));
}

#[test]
fn advance_time_moves_clock_only() {
    let state = SimulatorState::blank("undeployed");
    let before = get_current_time(&state).to_secs();
    let state = advance_time(state, 60);
    let after = get_current_time(&state).to_secs();
    assert_eq!(after - before, 60);
    // Block timestamps untouched
    assert_eq!(get_last_block(&state).timestamp.to_secs(), 0);
}

#[test]
fn strictness_presets_differ() {
    let g = StrictnessConfig::genesis();
    let d = StrictnessConfig::default_post_genesis();
    assert!(!g.enforce_balancing);
    assert!(d.enforce_balancing);
    assert!(d.verify_signatures);
    assert!(!g.verify_signatures);
}
