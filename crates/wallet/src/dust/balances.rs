//! Balance and coin-info read-only views over a [`DustState`].
//!
//! Port of `wallet-sdk-dust-wallet/CoinsAndBalances.ts`. All functions
//! here are pure projections — they do not mutate the state. Time enters
//! the API explicitly so callers can ask "what would the balance be at
//! time T?" without rolling the underlying [`DustLocalState::sync_time`].

use moonproof_ledger::base_crypto::time::Timestamp;
use moonproof_ledger::ledger::dust::{
    DustGenerationInfo, DustOutput, DustParameters, DustPublicKey, QualifiedDustOutput,
};

use crate::dust::state::DustState;

/// Snapshot of a dust UTXO's generation curve at a given moment.
///
/// `dtime` is `None` if the backing NIGHT UTXO has not been spent yet —
/// the dust is still actively generating (phase 1 or 2 of the curve).
/// Once `dtime` is set, decay has begun.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DustGenerationDetails {
    /// When the backing NIGHT UTXO was spent — `Some` iff decay has begun.
    pub dtime: Option<Timestamp>,
    /// Maximum value this UTXO can ever hold, in Specks: `gen.value * night_dust_ratio`.
    pub max_cap: u128,
    /// `ctime + time_to_cap`. Decay begins after this point if `dtime` hits first.
    pub max_cap_reached_at: Timestamp,
    /// Generated value at the queried time.
    pub generated_now: u128,
    /// Per-second generation/decay slope: `gen.value * generation_decay_rate`.
    pub rate: u128,
}

/// A dust UTXO together with its generation snapshot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DustFullInfo {
    pub token: QualifiedDustOutput,
    pub details: DustGenerationDetails,
}

/// A NIGHT UTXO's "expected dust" projection — what dust generation would
/// look like if the UTXO were registered at its ctime. Used by callers
/// that want to pre-compute fee headroom for a registration transaction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UtxoWithDustEstimate<U> {
    pub utxo: U,
    pub dust: DustGenerationDetails,
}

/// A NIGHT UTXO carrying the wallet-side metadata required for dust
/// estimation: when it was created on chain (`ctime`) and whether the
/// wallet has already registered it for dust generation.
///
/// Mirrors TS `UtxoWithMeta` from the dust-wallet types module.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NightUtxoForDust {
    pub value: u128,
    pub ctime: Timestamp,
    pub registered_for_dust_generation: bool,
}

impl NightUtxoForDust {
    #[inline]
    #[must_use]
    pub const fn new(value: u128, ctime: Timestamp, registered_for_dust_generation: bool) -> Self {
        Self {
            value,
            ctime,
            registered_for_dust_generation,
        }
    }
}

/// Sum the wallet's dust balance evaluated at `time`. Available coins
/// only — pending spends are excluded. Mirrors TS `getWalletBalance`.
#[must_use]
pub fn wallet_balance(state: &DustState, time: Timestamp) -> u128 {
    state.local().wallet_balance(time)
}

/// Snapshot of every available dust coin (non-pending) at the given time
/// (or the local sync time if `time` is `None`). Order is the underlying
/// `dust_utxos` map's iteration order — deterministic across runs.
#[must_use]
pub fn available_coins(state: &DustState, time: Option<Timestamp>) -> Vec<DustFullInfo> {
    let now = resolve_time(state, time);
    available_dust_coins(state)
        .filter_map(|coin| build_full_info(state, coin, now))
        .collect()
}

/// Snapshot of every pending dust coin at the given time (or local sync
/// time if `time` is `None`). Pending coins are tracked locally between
/// submission and chain confirmation.
#[must_use]
pub fn pending_coins(state: &DustState, time: Option<Timestamp>) -> Vec<DustFullInfo> {
    let now = resolve_time(state, time);
    state
        .pending()
        .filter_map(|p| build_full_info(state, p.utxo, now))
        .collect()
}

/// Concatenation of [`available_coins`] then [`pending_coins`].
#[must_use]
pub fn total_coins(state: &DustState, time: Option<Timestamp>) -> Vec<DustFullInfo> {
    let now = resolve_time(state, time);
    let mut out = available_coins(state, Some(now));
    out.extend(pending_coins(state, Some(now)));
    out
}

/// Available coins paired with the *generated* dust value at `time` (the
/// figure callers care about for fee balancing). Mirrors TS
/// `getAvailableCoinsWithGeneratedDust`.
#[must_use]
pub fn available_coins_with_generated_dust(
    state: &DustState,
    time: Timestamp,
) -> Vec<(QualifiedDustOutput, u128)> {
    available_coins(state, Some(time))
        .into_iter()
        .map(|info| (info.token, info.details.generated_now))
        .collect()
}

/// Look up the [`DustGenerationInfo`] (the backing NIGHT's generation
/// curve) for a given dust coin. `None` if the backing NIGHT isn't
/// tracked locally — typically because the wallet hasn't synced past the
/// registration that produced it.
#[must_use]
pub fn generation_info(
    state: &DustState,
    coin: &QualifiedDustOutput,
) -> Option<DustGenerationInfo> {
    state.local().generation_info(coin)
}

/// "What if I registered these NIGHT UTXOs for dust generation?" —
/// projected dust details for each, as if they had backed dust generation
/// from their ctime. Used by the registration transaction builder to
/// figure out how much dust will be available to cover its own fees.
///
/// Mirrors TS `estimateDustGeneration`.
#[must_use]
pub fn estimate_dust_generation(
    state: &DustState,
    night_utxos: &[NightUtxoForDust],
    current_time: Timestamp,
) -> Vec<UtxoWithDustEstimate<NightUtxoForDust>> {
    let dust_pk = state.public_key();
    let params = state.parameters();
    night_utxos
        .iter()
        .map(|utxo| {
            let gen_info = fake_generation_info(*utxo, dust_pk);
            let fake_dust = fake_dust_token(dust_pk, *utxo);
            let details = build_details(&params, &gen_info, &fake_dust, current_time);
            UtxoWithDustEstimate {
                utxo: *utxo,
                dust: details,
            }
        })
        .collect()
}

/// Split NIGHT UTXOs (with their pre-computed dust estimates) into the
/// *guaranteed* and *fallible* sections of an unshielded offer. The
/// guaranteed section gets exactly one UTXO — the one with the highest
/// generated-dust value — so the registration's own fee can be paid
/// from it; everything else lands in the fallible section.
///
/// Mirrors TS `splitNightUtxos`.
#[must_use]
pub fn split_night_utxos<U: Clone>(
    utxos: &[UtxoWithDustEstimate<U>],
) -> (Vec<UtxoWithDustEstimate<U>>, Vec<UtxoWithDustEstimate<U>>) {
    let mut sorted: Vec<UtxoWithDustEstimate<U>> = utxos.to_vec();
    // Descending by generated_now: the highest-yielding UTXO goes first.
    sorted.sort_by_key(|u| std::cmp::Reverse(u.dust.generated_now));
    if sorted.is_empty() {
        return (Vec::new(), Vec::new());
    }
    let fallible = sorted.split_off(1);
    (sorted, fallible)
}

// --- Internal helpers --------------------------------------------------

/// Build the [`DustFullInfo`] for one coin at a given time, returning
/// `None` if its backing NIGHT generation info isn't tracked. Bridges
/// [`DustOutput::updated_value`] to the moonproof view.
fn build_full_info(
    state: &DustState,
    coin: QualifiedDustOutput,
    now: Timestamp,
) -> Option<DustFullInfo> {
    let gen_info = state.local().generation_info(&coin)?;
    let details = build_details(&state.local().params, &gen_info, &coin, now);
    Some(DustFullInfo {
        token: coin,
        details,
    })
}

/// Walk the available dust UTXOs (those without `pending_until` set in
/// the underlying [`DustLocalState`]). Coins our own `pending_dust` knows
/// about are filtered out — they've been submitted but not yet confirmed.
fn available_dust_coins(state: &DustState) -> impl Iterator<Item = QualifiedDustOutput> + '_ {
    let pending_nonces: indexmap::IndexSet<_> = state.pending().map(|p| p.utxo.nonce).collect();
    state
        .local()
        .utxos()
        .filter(move |coin| !pending_nonces.contains(&coin.nonce))
}

fn build_details<C: Into<DustOutput> + Copy>(
    params: &DustParameters,
    gen_info: &DustGenerationInfo,
    coin: &C,
    now: Timestamp,
) -> DustGenerationDetails {
    let coin_output: DustOutput = (*coin).into();
    let generated = coin_output.updated_value(gen_info, now, params);
    let rate = gen_info
        .value
        .saturating_mul(u128::from(params.generation_decay_rate));
    let max_cap = gen_info
        .value
        .saturating_mul(u128::from(params.night_dust_ratio));
    let max_cap_reached_at = coin_output.ctime + params.time_to_cap();
    DustGenerationDetails {
        dtime: option_dtime(gen_info),
        max_cap,
        max_cap_reached_at,
        generated_now: generated,
        rate,
    }
}

#[inline]
fn option_dtime(gen_info: &DustGenerationInfo) -> Option<Timestamp> {
    // "No dtime yet" is encoded two ways in our world:
    //
    // 1. `Timestamp::default()` (0) — a real on-chain generation info
    //    that hasn't observed a backing-NIGHT spend yet. Chain time is
    //    always > 0 at any usable point so this is unambiguous.
    // 2. `Timestamp::MAX` — the sentinel we use in `fake_generation_info`
    //    so the synthetic estimate stays in the generation phase.
    //
    // The TS reference uses `info.dtime` truthiness for case 1 only.
    if gen_info.dtime == Timestamp::default() || gen_info.dtime == Timestamp::MAX {
        None
    } else {
        Some(gen_info.dtime)
    }
}

#[inline]
fn resolve_time(state: &DustState, time: Option<Timestamp>) -> Timestamp {
    time.unwrap_or_else(|| state.sync_time())
}

/// Synthetic generation info used when projecting dust for an unregistered
/// NIGHT UTXO. The nonce is irrelevant for `DustOutput::updated_value`
/// (it only reads `value` and `dtime`), so we use the all-zero
/// `InitialNonce` as a sentinel — same trick the TS reference uses.
///
/// `dtime` MUST be set to a value far in the future (we use
/// [`Timestamp::MAX`]). The TS reference encodes "backing NIGHT not yet
/// spent" with `undefined` and the WASM `updatedValue` handles that as
/// "no decay phase". The Rust ledger uses `Timestamp::min(dtime, now)`
/// to compute the end of the generation phase — passing `Timestamp::MAX`
/// keeps the decay branch clamped out.
fn fake_generation_info(utxo: NightUtxoForDust, dust_pk: DustPublicKey) -> DustGenerationInfo {
    DustGenerationInfo {
        value: utxo.value,
        owner: dust_pk,
        nonce: moonproof_ledger::ledger::dust::InitialNonce(
            moonproof_ledger::base_crypto::hash::HashOutput([0; 32]),
        ),
        dtime: Timestamp::MAX,
    }
}

/// Synthetic dust output for the same purpose. `initial_value: 0` means
/// `updated_value` reports the "from-genesis" growth; `nonce` and `seq`
/// are placeholders.
fn fake_dust_token(dust_pk: DustPublicKey, utxo: NightUtxoForDust) -> DustOutput {
    use moonproof_ledger::transient_crypto::curve::Fr;
    DustOutput {
        initial_value: 0,
        owner: dust_pk,
        nonce: Fr::default(),
        seq: 0,
        ctime: utxo.ctime,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use moonproof_ledger::base_crypto::time::Duration;
    use moonproof_ledger::ledger::dust::{DustParameters, DustSecretKey};

    use crate::abstractions::NetworkId;
    use crate::dust::state::DustState;

    fn params() -> DustParameters {
        DustParameters {
            night_dust_ratio: 1_000,
            generation_decay_rate: 1,
            dust_grace_period: Duration::from_secs(60),
        }
    }

    fn empty_state() -> DustState {
        let sk = DustSecretKey::derive_secret_key(&[0x42u8; 32]);
        DustState::init_empty(params(), &sk, NetworkId::Undeployed)
    }

    #[test]
    fn empty_state_has_zero_balance_and_no_coins() {
        let s = empty_state();
        assert_eq!(wallet_balance(&s, Timestamp::from_secs(100)), 0);
        assert_eq!(available_coins(&s, None), [] as [DustFullInfo; 0]);
        assert_eq!(pending_coins(&s, None), [] as [DustFullInfo; 0]);
        assert_eq!(total_coins(&s, None), [] as [DustFullInfo; 0]);
    }

    #[test]
    fn estimate_dust_generation_yields_one_entry_per_input() {
        let s = empty_state();
        let utxos = vec![
            NightUtxoForDust::new(50_000, Timestamp::from_secs(0), false),
            NightUtxoForDust::new(150_000, Timestamp::from_secs(0), false),
        ];
        let estimates = estimate_dust_generation(&s, &utxos, Timestamp::from_secs(60));
        assert_eq!(estimates.len(), 2);
        // Higher value => higher rate.
        assert!(estimates[1].dust.rate > estimates[0].dust.rate);
        // Higher value => higher max cap.
        assert!(estimates[1].dust.max_cap > estimates[0].dust.max_cap);
    }

    #[test]
    fn estimate_dust_generation_respects_time_to_cap() {
        let s = empty_state();
        let utxos = vec![NightUtxoForDust::new(1_000, Timestamp::from_secs(0), false)];
        // night_dust_ratio = 1000, generation_decay_rate = 1 → time_to_cap = 1000s
        // so generated_now after 1000s should equal max_cap.
        let est = estimate_dust_generation(&s, &utxos, Timestamp::from_secs(1_000));
        let expected_cap = 1_000u128 * 1_000u128;
        assert_eq!(est[0].dust.max_cap, expected_cap);
        assert_eq!(est[0].dust.generated_now, expected_cap);
    }

    #[test]
    fn split_night_utxos_puts_highest_in_guaranteed() {
        let utxos: Vec<UtxoWithDustEstimate<NightUtxoForDust>> = vec![
            UtxoWithDustEstimate {
                utxo: NightUtxoForDust::new(100, Timestamp::from_secs(0), false),
                dust: DustGenerationDetails {
                    dtime: None,
                    max_cap: 1_000,
                    max_cap_reached_at: Timestamp::from_secs(1_000),
                    generated_now: 100,
                    rate: 1,
                },
            },
            UtxoWithDustEstimate {
                utxo: NightUtxoForDust::new(500, Timestamp::from_secs(0), false),
                dust: DustGenerationDetails {
                    dtime: None,
                    max_cap: 5_000,
                    max_cap_reached_at: Timestamp::from_secs(5_000),
                    generated_now: 500,
                    rate: 5,
                },
            },
            UtxoWithDustEstimate {
                utxo: NightUtxoForDust::new(200, Timestamp::from_secs(0), false),
                dust: DustGenerationDetails {
                    dtime: None,
                    max_cap: 2_000,
                    max_cap_reached_at: Timestamp::from_secs(2_000),
                    generated_now: 200,
                    rate: 2,
                },
            },
        ];
        let (guaranteed, fallible) = split_night_utxos(&utxos);
        assert_eq!(guaranteed.len(), 1);
        assert_eq!(fallible.len(), 2);
        assert_eq!(guaranteed[0].utxo.value, 500); // highest generated_now
        assert_eq!(fallible[0].utxo.value, 200);
        assert_eq!(fallible[1].utxo.value, 100);
    }

    #[test]
    fn split_night_utxos_handles_empty_input() {
        let utxos: Vec<UtxoWithDustEstimate<NightUtxoForDust>> = Vec::new();
        let (guaranteed, fallible) = split_night_utxos(&utxos);
        assert_eq!(
            guaranteed,
            [] as [UtxoWithDustEstimate<NightUtxoForDust>; 0]
        );
        assert_eq!(fallible, [] as [UtxoWithDustEstimate<NightUtxoForDust>; 0]);
    }

    #[test]
    fn split_night_utxos_with_single_input_returns_only_guaranteed() {
        let one = UtxoWithDustEstimate {
            utxo: NightUtxoForDust::new(123, Timestamp::from_secs(0), false),
            dust: DustGenerationDetails {
                dtime: None,
                max_cap: 1_230,
                max_cap_reached_at: Timestamp::from_secs(1_230),
                generated_now: 7,
                rate: 1,
            },
        };
        let (guaranteed, fallible) = split_night_utxos(std::slice::from_ref(&one));
        assert_eq!(guaranteed.len(), 1);
        assert_eq!(fallible, [] as [UtxoWithDustEstimate<NightUtxoForDust>; 0]);
        assert_eq!(guaranteed[0].utxo.value, 123);
    }

    #[test]
    fn resolve_time_falls_back_to_sync_time_when_none() {
        let s = empty_state();
        // sync_time of an empty state defaults to Timestamp(0).
        assert_eq!(resolve_time(&s, None), Timestamp::default());
        let explicit = Timestamp::from_secs(99);
        assert_eq!(resolve_time(&s, Some(explicit)), explicit);
    }
}
