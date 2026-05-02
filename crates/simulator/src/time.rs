//! Simulator clock advancement. Mirror of TS `advanceTime`.

use midnight_base_crypto::time::{Duration, Timestamp};

use crate::state::SimulatorState;

/// Advance the simulator clock by `seconds`. Block timestamps stay
/// untouched — only [`SimulatorState::current_time`] moves. The next
/// produced block's timestamp is taken from this clock.
#[must_use]
pub fn advance_time(mut state: SimulatorState, seconds: i64) -> SimulatorState {
    let prev_secs = state.current_time.to_secs();
    let new_secs = if seconds >= 0 {
        prev_secs.saturating_add(seconds as u64)
    } else {
        prev_secs.saturating_sub(seconds.unsigned_abs())
    };
    state.current_time = Timestamp::from_secs(new_secs);
    state
}

/// Advance using the ledger crate's [`Duration`] type. Prefer this in
/// code that already has a `Duration` value.
#[must_use]
pub fn advance_time_by(mut state: SimulatorState, dur: Duration) -> SimulatorState {
    state.current_time = state.current_time + dur;
    state
}
