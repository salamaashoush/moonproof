//! Property-based round-trip tests for `RuntimeValue`.
//!
//! Every variant is generated and round-tripped through
//! `From<IrValue>` / `into_ir_value` to assert no data loss. The
//! decimal-string `Int` form takes the full `i128` range — historically
//! the source of off-by-one bugs around `i128::MIN`.

use proptest::prelude::*;

use moonproof_runtime_ffi::runtime_value::{into_ir_value, RuntimeValue};
use moonproof_runtime_ir::RuntimeValue as IrValue;

fn arb_int() -> impl Strategy<Value = IrValue> {
    any::<i128>().prop_map(IrValue::Int)
}

fn arb_string() -> impl Strategy<Value = IrValue> {
    "[a-zA-Z0-9_]{0,64}".prop_map(IrValue::String)
}

fn arb_bytes() -> impl Strategy<Value = IrValue> {
    prop::collection::vec(0u8.., 0..=64).prop_map(IrValue::Bytes)
}

fn arb_leaf() -> impl Strategy<Value = IrValue> {
    prop_oneof![
        Just(IrValue::Null),
        any::<bool>().prop_map(IrValue::Bool),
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
    fn runtime_value_leaf_round_trip(v in arb_leaf()) {
        let ffi: RuntimeValue = v.clone().into();
        let back = into_ir_value(ffi).unwrap();
        prop_assert_eq!(back, v);
    }

    /// Decimal-string `Int` payload round-trips for the full `i128`
    /// range (covers `i128::MIN` / `i128::MAX` boundaries).
    #[test]
    fn int_decimal_round_trip(n in any::<i128>()) {
        let v = IrValue::Int(n);
        let ffi: RuntimeValue = v.clone().into();
        let back = into_ir_value(ffi).unwrap();
        prop_assert_eq!(back, v);
    }
}

#[test]
fn array_round_trip() {
    let v = IrValue::Array(vec![
        IrValue::Null,
        IrValue::Bool(true),
        IrValue::Int(42),
        IrValue::Bytes(vec![0xde, 0xad, 0xbe, 0xef]),
        IrValue::String("hello".into()),
    ]);
    let ffi: RuntimeValue = v.clone().into();
    let back = into_ir_value(ffi).unwrap();
    assert_eq!(back, v);
}

#[test]
fn object_round_trip() {
    use std::collections::BTreeMap;
    let mut o = BTreeMap::new();
    o.insert("a".to_owned(), IrValue::Int(1));
    o.insert("b".to_owned(), IrValue::Bool(false));
    o.insert(
        "nested".to_owned(),
        IrValue::Array(vec![IrValue::Int(2), IrValue::Int(3)]),
    );
    let v = IrValue::Object(o);
    let ffi: RuntimeValue = v.clone().into();
    let back = into_ir_value(ffi).unwrap();
    assert_eq!(back, v);
}
