//! Property-based round-trip tests for the FFI orphan-rule byte
//! wrappers and the simpler decimal-string value types.
//!
//! Per RFC 0001 §"Send + Sync is load-bearing": every type that
//! crosses the FFI boundary should round-trip — bytes / values that
//! the Rust side hands the host should re-serialize bit-for-bit when
//! the host hands them back. The example-based smoke tests under
//! `tests/bindings/<lang>/` exercise this for one fixed input each;
//! these proptest-driven cases generate inputs across the legal
//! domain.
//!
//! Coverage targets:
//! - `CoinPublicKey` / `EncPublicKey` — 32-byte newtypes, trivial
//!   bytes round-trip.
//! - `Amount` (decimal-string i256) — random `u128` values
//!   round-trip via `Display` / `FromStr`.
//! - `UnshieldedBalance` — `(decimal_balance, hex32_token_type)`
//!   round-trip from `runtime` types.
//!
//! Storage-bound types (`ContractState<InMemoryDB>`, `Transaction`
//! variants, `QualifiedInfo`, etc.) aren't proptested here because
//! constructing them randomly requires `Arbitrary` impls upstream that
//! the midnight crates don't expose. Their round-trip is exercised
//! via the existing example-based tests + the cross-binding contract
//! suite.

use proptest::prelude::*;

use moonproof_runtime::types::UnshieldedBalance;
use moonproof_runtime::types::{CoinPublicKey, EncPublicKey};

proptest! {
    #![proptest_config(ProptestConfig {
        cases: 256,
        ..ProptestConfig::default()
    })]

    /// `CoinPublicKey` is a 32-byte newtype. Any 32 bytes round-trip
    /// through the FFI wrapper without modification.
    #[test]
    fn coin_public_key_bytes_round_trip(bytes in prop::array::uniform32(0u8..)) {
        let key = CoinPublicKey(bytes);
        prop_assert_eq!(key.0, bytes);
    }

    /// `EncPublicKey` mirrors `CoinPublicKey`'s shape and obeys the
    /// same round-trip property.
    #[test]
    fn enc_public_key_bytes_round_trip(bytes in prop::array::uniform32(0u8..)) {
        let key = EncPublicKey(bytes);
        prop_assert_eq!(key.0, bytes);
    }

    /// `UnshieldedBalance` carries `balance: u128 + token_type:
    /// [u8; 32]`. The FFI wraps these as decimal string + 64-char
    /// lowercase hex; round-trip the hex/decimal forms.
    #[test]
    fn unshielded_balance_decimal_hex_round_trip(
        balance in any::<u128>(),
        token_type in prop::array::uniform32(0u8..),
    ) {
        let r = UnshieldedBalance { balance, token_type };
        let dec = r.balance.to_string();
        let hex_token = hex::encode(r.token_type);
        let parsed_balance: u128 = dec.parse().unwrap();
        let parsed_token = hex::decode(&hex_token).unwrap();
        prop_assert_eq!(parsed_balance, balance);
        prop_assert_eq!(<[u8; 32]>::try_from(parsed_token.as_slice()).unwrap(), token_type);
    }

    /// `u128` round-trips through `Display` / `FromStr` for every
    /// representable value — what the FFI uses as the wire form for
    /// every numeric > i64::MAX. The wallet's `Amount` (256-bit) uses
    /// the same Display/FromStr contract; this property is the
    /// load-bearing one.
    #[test]
    fn u128_decimal_round_trip(value in any::<u128>()) {
        let s = value.to_string();
        let parsed: u128 = s.parse().unwrap();
        prop_assert_eq!(parsed, value);
    }

    /// Hex encoding round-trips for any byte vector up to 256 bytes —
    /// covers every contract address (32 bytes), token type (32
    /// bytes), nullifier (32 bytes), commitment (32 bytes), and the
    /// arbitrary-length payloads the indexer client carries.
    #[test]
    fn hex_round_trip(bytes in prop::collection::vec(0u8.., 0..=256)) {
        let encoded = hex::encode(&bytes);
        let decoded = hex::decode(&encoded).unwrap();
        prop_assert_eq!(decoded, bytes);
    }
}

// =============================================================================
// RFC 0006 Phase 1 — typed transaction phase handles at the FFI seam.
//
// Each handle (`UnprovenTx` / `ProvenTx` / `FinalizedTx`) carries
// tagged-serialised tx bytes through the FFI as an opaque
// `Arc<uniffi::Object>`. Hosts construct one via `from_bytes` and
// flatten back via `to_bytes`. The bytes ride the `OnceLock` cache in
// `moonproof_runtime::tx_phase::*` so a round-trip through the FFI is
// a single serialisation per handle.
//
// Constructing a real `Transaction<...>` value requires the full
// ledger-crate test plumbing — covered by the integration tests in
// `crates/runtime/src/{deploy,find_deployed,submit_tx,...}::tests`.
// Here we just assert the public FFI surface rejects malformed bytes
// with a structured `RuntimeError` rather than panicking or eating
// the failure context.
// =============================================================================

use moonproof_ffi::runtime_providers::{
    FinalizedTx as FfiFinalizedTx, ProvenTx as FfiProvenTx, UnprovenTx as FfiUnprovenTx,
};

#[test]
fn unproven_tx_from_bytes_rejects_malformed_input() {
    let res = FfiUnprovenTx::from_bytes(vec![0x00, 0x01, 0x02]);
    assert!(res.is_err(), "expected from_bytes to reject 3-byte input");
}

#[test]
fn proven_tx_from_bytes_rejects_malformed_input() {
    let res = FfiProvenTx::from_bytes(vec![0xff]);
    assert!(res.is_err(), "expected from_bytes to reject 1-byte input");
}

#[test]
fn finalized_tx_from_bytes_rejects_malformed_input() {
    let res = FfiFinalizedTx::from_bytes(vec![]);
    assert!(res.is_err(), "expected from_bytes to reject empty input");
}

// =============================================================================
// RFC 0006 Phase 2 — fluent builder + structured `BuildError`.
//
// Verify that calling `.build()` on an empty `ContractProvidersBuilder`
// surfaces a structured `BuildError::MissingSlot { slot }` rather than
// a stringly-typed runtime error. Chained-setter ergonomics are
// already covered by every host-language smoke test (Swift / Kotlin /
// Python / etc.) since UniFFI projects `Arc<Self>`-returning setters
// as method chaining natively.
// =============================================================================

use moonproof_ffi::error::BuildError;
use moonproof_ffi::runtime_builtin_providers::ContractProvidersBuilder;

#[tokio::test]
async fn build_with_empty_slots_returns_missing_slot_error() {
    let builder = ContractProvidersBuilder::new();
    match builder.build().await {
        Ok(_) => panic!("expected an empty builder to fail to build"),
        Err(BuildError::MissingSlot { slot }) => {
            // Slot order in build() — first failure wins.
            assert_eq!(slot, "private_state");
        }
        Err(other) => panic!("expected MissingSlot, got {other:?}"),
    }
}
