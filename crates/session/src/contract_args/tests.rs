//! Encoder unit tests.  Each shape: encoder output flows through the
//! runtime's `encode_literal` and the resulting `AlignedValue` matches
//! a hand-rolled expected value.

use moonproof_runtime::ir::descriptor::encode_literal;
use moonproof_runtime_ir::ir::{Argument, IntLit, StructField, TypeDescriptor};

/// Test-local helper: build a `RuntimeValue` via JSON literal syntax.
macro_rules! rv {
    ($($t:tt)*) => { ::moonproof_runtime_ir::RuntimeValue::from(::serde_json::json!($($t)*)) };
}

use super::{
    encode::{encode_argument, encode_arguments, render_signature, render_type, EncodeOptions},
    sentinels::NoSentinels,
};

// ---------------------------------------------------------------------------
// helpers

fn uint(maxval: u128) -> TypeDescriptor {
    TypeDescriptor::Uint {
        maxval: IntLit::from_u128(maxval),
        alignment_bytes: None,
    }
}

fn bytes(length: u32) -> TypeDescriptor {
    TypeDescriptor::Bytes { length }
}

fn pubkey_struct(name: &str) -> TypeDescriptor {
    TypeDescriptor::Struct {
        name: name.into(),
        elements: vec![StructField {
            name: "bytes".into(),
            field_type: bytes(32),
        }],
    }
}

// ---------------------------------------------------------------------------
// primitives

#[test]
fn boolean_accepts_short_forms() {
    let d = TypeDescriptor::Boolean;
    let n = NoSentinels;
    assert_eq!(encode_argument(&d, "true", &n).unwrap(), rv!(true));
    assert_eq!(encode_argument(&d, "1", &n).unwrap(), rv!(true));
    assert_eq!(encode_argument(&d, "false", &n).unwrap(), rv!(false));
    assert_eq!(encode_argument(&d, "0", &n).unwrap(), rv!(false));
    assert_eq!(encode_argument(&d, "yes", &n).unwrap(), rv!(true));
    assert!(encode_argument(&d, "maybe", &n).is_err());
    encode_literal(&d, &rv!(true)).unwrap();
}

#[test]
fn uint_accepts_dec_hex_and_unit_suffixes() {
    let d = uint(u128::from(u64::MAX));
    let n = NoSentinels;
    assert_eq!(encode_argument(&d, "1000", &n).unwrap(), rv!(1000u64));
    assert_eq!(encode_argument(&d, "0xff", &n).unwrap(), rv!(255u64));
    assert_eq!(encode_argument(&d, "100k", &n).unwrap(), rv!(100_000u64));
    assert_eq!(encode_argument(&d, "1.5M", &n).unwrap(), rv!(1_500_000u64));
    assert_eq!(
        encode_argument(&d, "1_000_000", &n).unwrap(),
        rv!(1_000_000u64)
    );
    encode_literal(&d, &rv!(100_000u64)).unwrap();
}

#[test]
fn uint_rejects_overflow() {
    let d = uint(255);
    let n = NoSentinels;
    assert!(encode_argument(&d, "1000", &n).is_err());
    encode_literal(&d, &rv!(255)).unwrap();
}

#[test]
fn bytes_round_trip_through_encode_literal() {
    let d = bytes(32);
    let n = NoSentinels;
    let hex = "0102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f20";
    let expected = ::moonproof_runtime_ir::RuntimeValue::Bytes(hex::decode(hex).unwrap());
    assert_eq!(encode_argument(&d, hex, &n).unwrap(), expected);
    assert_eq!(
        encode_argument(&d, &format!("0x{hex}"), &n).unwrap(),
        expected,
    );
    encode_literal(&d, &expected).unwrap();
}

#[test]
fn bytes_rejects_wrong_length() {
    let d = bytes(32);
    let n = NoSentinels;
    assert!(encode_argument(&d, "ab", &n).is_err());
}

#[test]
fn opaque_string_passes_through() {
    let d = TypeDescriptor::Opaque {
        ts_type: "string".into(),
    };
    let n = NoSentinels;
    assert_eq!(encode_argument(&d, "hello", &n).unwrap(), rv!("hello"));
    encode_literal(&d, &rv!("hello")).unwrap();
}

#[test]
fn opaque_uint8array_strips_prefix() {
    let d = TypeDescriptor::Opaque {
        ts_type: "Uint8Array".into(),
    };
    let n = NoSentinels;
    let expected = ::moonproof_runtime_ir::RuntimeValue::Bytes(vec![0xde, 0xad]);
    assert_eq!(encode_argument(&d, "0xdead", &n).unwrap(), expected);
    encode_literal(&d, &expected).unwrap();
}

#[test]
fn enum_accepts_variant_string() {
    let d = TypeDescriptor::Enum {
        name: "Color".into(),
        elements: vec!["Red".into(), "Green".into(), "Blue".into()],
    };
    let n = NoSentinels;
    assert_eq!(encode_argument(&d, "Green", &n).unwrap(), rv!("Green"));
    assert!(encode_argument(&d, "Yellow", &n).is_err());
    encode_literal(&d, &rv!("Green")).unwrap();
}

#[test]
fn field_accepts_hex_and_decimal() {
    let d = TypeDescriptor::Field;
    let n = NoSentinels;
    let hex_v = encode_argument(&d, "0x01", &n).unwrap();
    let mut expect = vec![0u8; 32];
    expect[0] = 0x01;
    assert_eq!(hex_v, ::moonproof_runtime_ir::RuntimeValue::Bytes(expect));
    let dec = encode_argument(&d, "1234567890", &n).unwrap();
    let mut le = vec![0u8; 32];
    le[..16].copy_from_slice(&1_234_567_890_u128.to_le_bytes());
    assert_eq!(dec, ::moonproof_runtime_ir::RuntimeValue::Bytes(le));
}

// ---------------------------------------------------------------------------
// compound

#[test]
fn struct_parses_inline_json() {
    let d = pubkey_struct("ZswapCoinPublicKey");
    let n = NoSentinels;
    let hex = "00".repeat(32);
    let v = encode_argument(&d, &format!(r#"{{"bytes":"{hex}"}}"#), &n).unwrap();
    assert_eq!(
        v.get("bytes"),
        Some(&::moonproof_runtime_ir::RuntimeValue::Bytes(vec![0u8; 32])),
    );
    encode_literal(&d, &v).unwrap();
}

#[test]
fn vector_parses_csv_and_json() {
    let d = TypeDescriptor::Vector {
        length: 3,
        elt_type: Box::new(uint(255)),
    };
    let n = NoSentinels;
    let csv = encode_argument(&d, "1,2,3", &n).unwrap();
    assert_eq!(csv, rv!([1, 2, 3]));
    let json_form = encode_argument(&d, "[1,2,3]", &n).unwrap();
    assert_eq!(json_form, rv!([1, 2, 3]));
    encode_literal(&d, &csv).unwrap();
}

#[test]
fn vector_rejects_length_mismatch() {
    let d = TypeDescriptor::Vector {
        length: 2,
        elt_type: Box::new(uint(255)),
    };
    let n = NoSentinels;
    assert!(encode_argument(&d, "1,2,3", &n).is_err());
}

#[test]
fn tuple_uses_array_form() {
    let d = TypeDescriptor::Tuple {
        types: vec![uint(255), TypeDescriptor::Boolean],
    };
    let n = NoSentinels;
    let v = encode_argument(&d, "[3, true]", &n).unwrap();
    assert_eq!(v, rv!([3, true]));
    encode_literal(&d, &v).unwrap();
}

#[test]
fn alias_unwraps_to_inner() {
    let d = TypeDescriptor::Alias {
        name: "Score".into(),
        of: Box::new(uint(u128::from(u32::MAX))),
    };
    let n = NoSentinels;
    let v = encode_argument(&d, "42", &n).unwrap();
    assert_eq!(v, rv!(42));
    encode_literal(&d, &v).unwrap();
}

// ---------------------------------------------------------------------------
// counter / contract are not callable

#[test]
fn counter_arg_hard_errors() {
    let d = TypeDescriptor::Counter;
    let n = NoSentinels;
    let err = encode_argument(&d, "1", &n).unwrap_err();
    assert!(matches!(
        err,
        super::encode::EncodeError::NotCallable { .. }
    ));
}

#[test]
fn map_set_list_merkle_tree_args_hard_error_with_helpful_message() {
    use moonproof_runtime_ir::ir::IntLit;
    let n = NoSentinels;

    let cases = [
        TypeDescriptor::Map {
            key: Box::new(uint(255)),
            value: Box::new(uint(255)),
        },
        TypeDescriptor::Set {
            of: Box::new(uint(255)),
        },
        TypeDescriptor::List {
            of: Box::new(uint(255)),
        },
        TypeDescriptor::MerkleTree {
            depth: IntLit::from_u128(8),
            of: Box::new(bytes(32)),
        },
        TypeDescriptor::HistoricMerkleTree {
            depth: IntLit::from_u128(8),
            of: Box::new(bytes(32)),
        },
    ];
    for d in cases {
        let err = encode_argument(&d, "{}", &n).unwrap_err();
        assert!(
            matches!(err, super::encode::EncodeError::NotCallable { .. }),
            "{d:?} should NotCallable, got {err:?}"
        );
        let msg = format!("{err}");
        assert!(
            msg.contains("ledger storage shape"),
            "error must explain it's a storage shape: {msg}"
        );
        assert!(
            msg.contains("ADT-Op") || msg.contains("circuit body"),
            "error must point at the in-body access pattern: {msg}"
        );
    }
}

#[test]
fn contract_arg_hard_errors_without_sentinel() {
    let d = TypeDescriptor::Contract {
        name: "Counter".into(),
        circuits: Vec::new(),
    };
    let n = NoSentinels;
    let err = encode_argument(&d, "0xdeadbeef", &n).unwrap_err();
    assert!(matches!(
        err,
        super::encode::EncodeError::NotCallable { .. }
    ));
    let msg = format!("{err}");
    assert!(
        msg.contains("@contract:<name>"),
        "error must point at the sentinel: {msg}",
    );
}

#[test]
fn contract_arg_resolves_via_contract_sentinel() {
    use std::collections::BTreeMap;

    use super::CallSentinels;
    use super::WalletKeys;

    let mut by_net = BTreeMap::new();
    by_net.insert("counter".to_owned(), [0xcc; 32]);
    let mut contracts = BTreeMap::new();
    contracts.insert("undeployed".to_owned(), by_net);
    let ctx = CallSentinels {
        primary: WalletKeys {
            coin_pk: [0; 32],
            enc_pk: [0; 32],
        },
        named_wallets: BTreeMap::new(),
        contracts,
        current_network: "undeployed".into(),
        block_ts_secs: 0,
    };
    let d = TypeDescriptor::Contract {
        name: "Counter".into(),
        circuits: Vec::new(),
    };
    let v = encode_argument(&d, "@contract:counter", &ctx).unwrap();
    let mut expected = BTreeMap::new();
    expected.insert(
        "bytes".to_owned(),
        ::moonproof_runtime_ir::RuntimeValue::Bytes(vec![0xccu8; 32]),
    );
    assert_eq!(v, ::moonproof_runtime_ir::RuntimeValue::Object(expected));
}

// ---------------------------------------------------------------------------
// arity + signature rendering

#[test]
fn signature_render_matches_ir() {
    let arg = Argument {
        name: "amount".into(),
        arg_type: uint(u128::from(u64::MAX)),
    };
    let s = render_signature("incrementBy", std::slice::from_ref(&arg));
    assert_eq!(s, "incrementBy(amount: Uint<18446744073709551615>)");
}

#[test]
fn render_type_handles_compound() {
    let d = TypeDescriptor::Vector {
        length: 4,
        elt_type: Box::new(uint(255)),
    };
    assert_eq!(render_type(&d), "Vector<4, Uint<255>>");
}

#[test]
fn arity_mismatch_is_an_error() {
    let n = NoSentinels;
    let descriptors = vec![Argument {
        name: "amount".into(),
        arg_type: uint(255),
    }];
    let err = encode_arguments(&descriptors, &[], &n, &EncodeOptions::default()).unwrap_err();
    assert!(matches!(
        err,
        super::encode::EncodeError::Arity {
            expected: 1,
            got: 0
        }
    ));
}

#[test]
fn zero_arg_yields_null() {
    let n = NoSentinels;
    let v = encode_arguments(&[], &[], &n, &EncodeOptions::default()).unwrap();
    assert_eq!(v, moonproof_runtime_ir::RuntimeValue::Null);
}

#[test]
fn multi_arg_yields_array() {
    let n = NoSentinels;
    let descriptors = vec![
        Argument {
            name: "a".into(),
            arg_type: uint(255),
        },
        Argument {
            name: "b".into(),
            arg_type: TypeDescriptor::Boolean,
        },
    ];
    let v = encode_arguments(
        &descriptors,
        &["3".into(), "true".into()],
        &n,
        &EncodeOptions::default(),
    )
    .unwrap();
    assert_eq!(v, rv!([3, true]));
}

// ---------------------------------------------------------------------------
// field overrides

#[test]
fn struct_override_fills_named_struct_arg() {
    use moonproof_runtime_ir::ir::Argument;
    let n = NoSentinels;
    let descriptor = TypeDescriptor::Struct {
        name: "ShieldedCoinInfo".into(),
        elements: vec![
            StructField {
                name: "nonce".into(),
                field_type: bytes(32),
            },
            StructField {
                name: "color".into(),
                field_type: bytes(32),
            },
            StructField {
                name: "value".into(),
                field_type: uint(u128::from(u64::MAX)),
            },
        ],
    };
    let descriptors = vec![Argument {
        name: "coin".into(),
        arg_type: descriptor,
    }];
    let mut options = EncodeOptions::default();
    options.struct_overrides.insert(
        "ShieldedCoinInfo".into(),
        rv!({
            "nonce": "11".repeat(32),
            "color": "22".repeat(32),
            "value": 1000u64,
        }),
    );
    let v = encode_arguments(&descriptors, &[], &n, &options).unwrap();
    assert_eq!(v.get("nonce"), Some(&rv!("11".repeat(32))));
    assert_eq!(v.get("color"), Some(&rv!("22".repeat(32))));
    assert_eq!(v.get("value"), Some(&rv!(1000u64)));
}

#[test]
fn struct_override_short_circuits_arity_check() {
    use moonproof_runtime_ir::ir::Argument;
    let n = NoSentinels;
    let descriptors = vec![
        Argument {
            name: "coin".into(),
            arg_type: TypeDescriptor::Struct {
                name: "ShieldedCoinInfo".into(),
                elements: vec![],
            },
        },
        Argument {
            name: "value".into(),
            arg_type: uint(u128::from(u64::MAX)),
        },
    ];
    let mut options = EncodeOptions::default();
    options
        .struct_overrides
        .insert("ShieldedCoinInfo".into(), rv!({}));
    // Only one positional needed since the first arg is auto-filled.
    let v = encode_arguments(&descriptors, &["500".into()], &n, &options).unwrap();
    assert_eq!(v.get(1usize), Some(&rv!(500u64)));
}

#[test]
fn field_override_fills_struct_field() {
    let d = pubkey_struct("ZswapCoinPublicKey");
    let n = NoSentinels;
    let descriptors = vec![Argument {
        name: "recipient".into(),
        arg_type: d,
    }];
    let mut options = EncodeOptions::default();
    options
        .field_overrides
        .insert("recipient.bytes".into(), "00".repeat(32));
    let initial_obj = format!(r#"{{"bytes":"{}"}}"#, "ff".repeat(32));
    let v = encode_arguments(&descriptors, &[initial_obj], &n, &options).unwrap();
    assert_eq!(
        v.get("bytes"),
        Some(&::moonproof_runtime_ir::RuntimeValue::Bytes(vec![0u8; 32])),
    );
}
