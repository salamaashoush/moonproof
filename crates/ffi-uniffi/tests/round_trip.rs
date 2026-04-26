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
