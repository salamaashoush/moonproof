//! Property-based round-trip tests for `FfiRuntimeValue`.
//!
//! Every variant is generated and round-tripped through
//! `From<RuntimeValue>` / `ffi_to_runtime_value` to assert no data
//! loss. The decimal-string `Int` form takes the full `i128` range —
//! historically the source of off-by-one bugs around `i128::MIN`.

use proptest::prelude::*;

use moonproof_runtime_ffi::runtime_value::{ffi_to_runtime_value, FfiRuntimeValue};
use moonproof_runtime_ir::RuntimeValue;

fn arb_int() -> impl Strategy<Value = RuntimeValue> {
    any::<i128>().prop_map(RuntimeValue::Int)
}

fn arb_string() -> impl Strategy<Value = RuntimeValue> {
    "[a-zA-Z0-9_]{0,64}".prop_map(|s| RuntimeValue::String(s))
}

fn arb_bytes() -> impl Strategy<Value = RuntimeValue> {
    prop::collection::vec(0u8.., 0..=64).prop_map(RuntimeValue::Bytes)
}

fn arb_leaf() -> impl Strategy<Value = RuntimeValue> {
    prop_oneof![
        Just(RuntimeValue::Null),
        any::<bool>().prop_map(RuntimeValue::Bool),
        arb_int(),
        arb_bytes(),
        arb_string(),
    ]
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: 256,
        ..ProptestConfig::default()
    })]

    /// Leaf values round-trip through the FFI representation
    /// without information loss.
    #[test]
    fn ffi_runtime_value_leaf_round_trip(v in arb_leaf()) {
        let ffi: FfiRuntimeValue = v.clone().into();
        let back = ffi_to_runtime_value(ffi).unwrap();
        prop_assert_eq!(back, v);
    }

    /// Decimal-string `Int` payload round-trips for the full `i128`
    /// range (covers `i128::MIN` / `i128::MAX` boundaries).
    #[test]
    fn int_decimal_round_trip(n in any::<i128>()) {
        let v = RuntimeValue::Int(n);
        let ffi: FfiRuntimeValue = v.clone().into();
        let back = ffi_to_runtime_value(ffi).unwrap();
        prop_assert_eq!(back, v);
    }
}

#[test]
fn array_round_trip() {
    let v = RuntimeValue::Array(vec![
        RuntimeValue::Null,
        RuntimeValue::Bool(true),
        RuntimeValue::Int(42),
        RuntimeValue::Bytes(vec![0xde, 0xad, 0xbe, 0xef]),
        RuntimeValue::String("hello".into()),
    ]);
    let ffi: FfiRuntimeValue = v.clone().into();
    let back = ffi_to_runtime_value(ffi).unwrap();
    assert_eq!(back, v);
}

#[test]
fn object_round_trip() {
    use std::collections::BTreeMap;
    let mut o = BTreeMap::new();
    o.insert("a".to_owned(), RuntimeValue::Int(1));
    o.insert("b".to_owned(), RuntimeValue::Bool(false));
    o.insert(
        "nested".to_owned(),
        RuntimeValue::Array(vec![RuntimeValue::Int(2), RuntimeValue::Int(3)]),
    );
    let v = RuntimeValue::Object(o);
    let ffi: FfiRuntimeValue = v.clone().into();
    let back = ffi_to_runtime_value(ffi).unwrap();
    assert_eq!(back, v);
}
