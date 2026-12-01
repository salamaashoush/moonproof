//! Regression tests for Compact 0.28 / stock `compactc 0.36.x` JS emit shapes
//! and byte-honest `RuntimeValue` preservation across `moonproof-compact-lift`.

use std::path::Path;

use moonproof_compact_lift::contract::assemble;
use moonproof_compact_lift::contract_info::ContractInfo;
use moonproof_compact_lift::{Descriptors, parse};
use moonproof_runtime_ir::RuntimeValue;
use moonproof_runtime_ir::ir::{
    Expression, FieldType, RuntimeIr, StateValue, Statement, TypeDescriptor,
};
use oxc_allocator::Allocator;

fn lift_synthetic(js: &str, info_json: &str) -> RuntimeIr {
    let dir = std::env::temp_dir().join(format!(
        "moonproof-emit-shapes-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let info_path = dir.join("contract-info.json");
    std::fs::write(&info_path, info_json).unwrap();
    let info = ContractInfo::load(&info_path).expect("load contract-info");
    let _ = std::fs::remove_dir_all(&dir);

    let alloc = Allocator::default();
    let program = parse::parse_module(&alloc, js, Path::new("synthetic/index.js")).expect("parse");
    let descriptors = Descriptors::extract(&program).expect("descriptors");
    assemble(&program, &descriptors, &info).expect("assemble")
}

#[test]
#[expect(clippy::too_many_lines, reason = "inline synthetic JS + JSON fixture")]
fn lifts_enum_casts_bytes_ref_slices_spreads_array_fill_and_field_narrowing() {
    let js = r"
import * as __compactRuntime from '@midnight-ntwrk/compact-runtime';
export var Color;
(function (Color) {
  Color[Color['Red'] = 0] = 'Red';
  Color[Color['Green'] = 1] = 'Green';
  Color[Color['Blue'] = 2] = 'Blue';
})(Color || (Color = {}));

const _descriptor_0 = new __compactRuntime.CompactTypeBytes(8);
const _descriptor_1 = new __compactRuntime.CompactTypeUnsignedInteger(255n, 1);
const _descriptor_2 = new __compactRuntime.CompactTypeEnum(2, 1);
const _descriptor_3 = __compactRuntime.CompactTypeField;
const _descriptor_4 = new __compactRuntime.CompactTypeVector(6, _descriptor_3);
const _descriptor_5 = new __compactRuntime.CompactTypeVector(4, _descriptor_3);

export class Contract {
  constructor() {
    this.circuits = {
      exercise: async (...args) => { return await this._exercise_0(...args); },
    };
  }
  initialState(context) {
    const partialProofData = {};
    state_0.data = new __compactRuntime.ChargedState(context.callContext.currentQueryContext.state.state);
    return {};
  }
  async _exercise_0(context, partialProofData, bytes_0, color_0, xs_0, fld_0) {
    const b0_0 = BigInt(bytes_0[0n]);
    const tag_0 = BigInt(color_0);
    const back_0 = ((t1) => {
      if (t1 > 2n) { throw new __compactRuntime.CompactError('enum range'); }
      return Number(t1);
    })(tag_0);
    const narrowed_0 = ((t1) => {
      if (t1 > 255n) { throw new __compactRuntime.CompactError('field range'); }
      return t1;
    })(fld_0);
    const win_0 = ((e) => e.slice(2, 5))(xs_0);
    const zeros_0 = new Array(4).fill(0n);
    const doubled_0 = Uint8Array.from([...Array.from(bytes_0, BigInt), ...Array.from(bytes_0, BigInt)], Number);
    return [b0_0, back_0, narrowed_0, win_0, zeros_0, doubled_0];
  }
}
";
    let info_json = r#"{
      "compiler-version": "0.36.1",
      "language-version": "0.28.0",
      "runtime-version": "0.21.0",
      "ledger": [],
      "witnesses": [],
      "circuits": [
        {
          "name": "exercise",
          "pure": false,
          "proof": true,
          "arguments": [
            { "name": "bytes", "type": { "type-name": "Bytes", "length": 8 } },
            { "name": "color", "type": { "type-name": "Enum", "name": "Color", "elements": ["Red", "Green", "Blue"] } },
            { "name": "xs", "type": { "type-name": "Vector", "length": 6, "type": { "type-name": "Field" } } },
            { "name": "fld", "type": { "type-name": "Field" } }
          ],
          "result-type": {
            "type-name": "Tuple",
            "types": [
              { "type-name": "Uint", "maxval": 255 },
              { "type-name": "Enum", "name": "Color", "elements": ["Red", "Green", "Blue"] },
              { "type-name": "Uint", "maxval": 255 },
              { "type-name": "Vector", "length": 3, "type": { "type-name": "Field" } },
              { "type-name": "Vector", "length": 4, "type": { "type-name": "Field" } },
              { "type-name": "Bytes", "length": 16 }
            ]
          }
        }
      ]
    }"#;

    let ir = lift_synthetic(js, info_json);
    let circuit = ir.circuits.iter().find(|c| c.name == "exercise").unwrap();
    let Statement::Seq { items } = &circuit.body else {
        panic!("expected seq body");
    };

    // 1. `BigInt(bytes_0[0n])` -> `BytesRef`
    assert!(matches!(
        &items[0],
        Statement::Const {
            value: Expression::BytesRef {
                result_type: TypeDescriptor::Bytes { length: 8 },
                ..
            },
            ..
        }
    ));
    // 2. `BigInt(color_0)` -> `CastFromEnum`
    assert!(matches!(
        &items[1],
        Statement::Const {
            value: Expression::CastFromEnum {
                from: TypeDescriptor::Enum { .. },
                ..
            },
            ..
        }
    ));
    // 3. `return Number(t1)` narrowing arrow -> `CastToEnum`
    assert!(matches!(
        &items[2],
        Statement::Const {
            value: Expression::CastToEnum { .. },
            ..
        }
    ));
    // 4. Field narrowing arrow -> `CastFromField`
    assert!(matches!(
        &items[3],
        Statement::Const {
            value: Expression::CastFromField {
                field_type: FieldType::Field,
                ..
            },
            ..
        }
    ));
    // 5. 1-param `((e) => e.slice(2, 5))(xs_0)` -> `TupleSlice`
    assert!(matches!(
        &items[4],
        Statement::Const {
            value: Expression::TupleSlice {
                result_type: TypeDescriptor::Vector { length: 6, .. },
                ..
            },
            ..
        }
    ));
    // 6. `new Array(4).fill(0n)` -> `Default { Vector<4, _> }`
    assert!(matches!(
        &items[5],
        Statement::Const {
            value: Expression::Default {
                of_type: TypeDescriptor::Vector { length: 4, .. },
            },
            ..
        }
    ));
    // 7. Spread inside `Uint8Array.from([...], Number)` -> `VectorToBytes { length: 16 }` with spread lengths = 8
    match &items[6] {
        Statement::Const {
            value: Expression::VectorToBytes { length: 16, value },
            ..
        } => match value.as_ref() {
            Expression::Vector { items } => {
                assert_eq!(items.len(), 2);
                assert_eq!(items[0].kind, "spread");
                assert_eq!(items[0].length.and_then(|l| l.as_u32()), Some(8));
                assert_eq!(items[1].kind, "spread");
                assert_eq!(items[1].length.and_then(|l| l.as_u32()), Some(8));
            }
            other => panic!("expected Vector inside VectorToBytes, got {other:?}"),
        },
        other => panic!("expected VectorToBytes(16), got {other:?}"),
    }
}

#[test]
#[expect(clippy::too_many_lines, reason = "inline synthetic JS + JSON fixture")]
fn lifts_emit_inline_lambda_vm_add_coin_check_nested_ledger_and_raw_bytes_in_fold() {
    let js = r"
import * as __compactRuntime from '@midnight-ntwrk/compact-runtime';
const _descriptor_0 = new __compactRuntime.CompactTypeBytes(32);
const _descriptor_1 = new __compactRuntime.CompactTypeUnsignedInteger(255n, 1);
const _descriptor_2 = new __compactRuntime.CompactTypeUnsignedInteger(4294967295n, 4);
const _descriptor_3 = __compactRuntime.CompactTypeSecp256k1Base;
const _descriptor_4 = new __compactRuntime.CompactTypeUnsignedInteger(18446744073709551615n, 8);
const _descriptor_5 = new __compactRuntime.CompactTypeBytes(4);
const _descriptor_6 = new __compactRuntime.CompactTypeVector(2, _descriptor_5);

export class Contract {
  constructor() {
    this.circuits = {
      run: async (...args) => { return await this._run_0(...args); },
    };
  }
  initialState(context) {
    const partialProofData = {};
    __compactRuntime.queryLedgerState(context, partialProofData, [
      { idx: { cached: false, pushPath: true, path: [{ tag: 'value', value: { value: _descriptor_1.toValue(1n), alignment: _descriptor_1.alignment() } }] } },
      { push: { storage: false, value: __compactRuntime.StateValue.newCell({ value: _descriptor_1.toValue(0n), alignment: _descriptor_1.alignment() }).encode() } },
      { push: { storage: true, value: __compactRuntime.StateValue.newCell({ value: _descriptor_3.toValue(0n), alignment: _descriptor_3.alignment() }).encode() } },
      { ins: { cached: false, n: 1 } },
      { ins: { cached: true, n: 1 } }
    ]);
    state_0.data = new __compactRuntime.ChargedState(context.callContext.currentQueryContext.state.state);
    return {};
  }
  async _run_0(context, partialProofData, n_0, coin_0, recip_0) {
    __compactRuntime.queryLedgerState(context, partialProofData, [
      { push: { storage: false, value: __compactRuntime.StateValue.newArray()
          .arrayPush(__compactRuntime.StateValue.newCell({ value: _descriptor_2.toValue(1n), alignment: _descriptor_2.alignment() }))
          .arrayPush(__compactRuntime.StateValue.newCell({ value: _descriptor_1.toValue(0n), alignment: _descriptor_1.alignment() }))
          .arrayPush(__compactRuntime.StateValue.newCell({ value: _descriptor_0.toValue({ nullifier: n_0 }.nullifier), alignment: _descriptor_0.alignment() }))
          .encode() } },
      'log'
    ]);
    __compactRuntime.hasCoinCommitment(context, coin_0, recip_0) ? __compactRuntime.queryLedgerState(context, partialProofData, [
      { idx: { cached: false, pushPath: true, path: [{ tag: 'value', value: { value: _descriptor_1.toValue(1n), alignment: _descriptor_1.alignment() } }] } },
      { push: { storage: false, value: __compactRuntime.StateValue.newCell({ value: _descriptor_1.toValue(0n), alignment: _descriptor_1.alignment() }).encode() } },
      { push: { storage: false, value: __compactRuntime.StateValue.newCell(__compactRuntime.runtimeCoinCommitment(
        { value: _descriptor_0.toValue(coin_0), alignment: _descriptor_0.alignment() },
        { value: _descriptor_0.toValue(recip_0), alignment: _descriptor_0.alignment() }
      )).encode() } },
      { concat: { cached: true, n: (2 + Number(__compactRuntime.maxAlignedSize(_descriptor_0.alignment()))) } },
      { ins: { cached: false, n: 1 } }
    ]) : (() => { throw new __compactRuntime.CompactError('missing coin'); })();
    const acc_0 = await this._folder_0(
      context,
      partialProofData,
      (async (context, partialProofData, t_0, v_0) => {
        return t_0;
      }),
      new Uint8Array([0xde, 0xad, 0xbe, 0xef]),
      [new Uint8Array([1, 2, 3, 4]), new Uint8Array([5, 6, 7, 8])]
    );
    return acc_0;
  }
  async _folder_0(context, partialProofData, f, x, a0) {
    for (let i = 0; i < 2; i++) { x = await f(context, partialProofData, x, a0[i]); }
    return x;
  }
}
";
    let info_json = r#"{
      "compiler-version": "0.36.1",
      "language-version": "0.28.0",
      "runtime-version": "0.21.0",
      "ledger": [
        { "name": "nested_base", "index": [1, 0], "exported": true, "storage": "Cell", "type": { "type-name": "Secp256k1Base" } }
      ],
      "witnesses": [],
      "circuits": [
        {
          "name": "run",
          "pure": false,
          "proof": true,
          "arguments": [
            { "name": "n", "type": { "type-name": "Bytes", "length": 32 } },
            { "name": "coin", "type": { "type-name": "Bytes", "length": 32 } },
            { "name": "recip", "type": { "type-name": "Bytes", "length": 32 } }
          ],
          "result-type": { "type-name": "Bytes", "length": 4 }
        }
      ]
    }"#;

    let ir = lift_synthetic(js, info_json);

    // Nested module initial state: index [1, 0] -> Array([Null, Array([Null])])
    match &ir.constructor.initial_state {
        StateValue::Array { items } => {
            assert_eq!(items.len(), 2);
            assert!(matches!(items[0], StateValue::Null));
            assert!(matches!(&items[1], StateValue::Array { items: inner } if inner.len() == 1));
        }
        other => panic!("expected nested StateValue::Array, got {other:?}"),
    }

    let circuit = ir.circuits.iter().find(|c| c.name == "run").unwrap();
    let Statement::Seq { items } = &circuit.body else {
        panic!("expected seq body");
    };

    // 1. MIP-0002 emit with synthesized inline struct `{ nullifier: n }.nullifier`
    match &items[0] {
        Statement::Expr {
            value:
                Expression::Emit {
                    event_version: 1,
                    event_tag: 0,
                    payload_length: 32,
                    payload,
                    ..
                },
        } => match payload.as_ref() {
            Expression::EltRef { field, value, .. } => {
                assert_eq!(field, "nullifier");
                assert!(matches!(
                    value.as_ref(),
                    Expression::New {
                        of_type: TypeDescriptor::Struct { elements, .. },
                        ..
                    } if elements.len() == 1 && elements[0].field_type == TypeDescriptor::Bytes { length: 32 }
                ));
            }
            other => panic!("expected EltRef payload, got {other:?}"),
        },
        other => panic!("expected Emit, got {other:?}"),
    }

    // 2. Coin-checked write + vm:coin-commit + vm:add(2, max-sizeof)
    match &items[1] {
        Statement::Expr {
            value: Expression::AdtOp(inv),
        } => {
            assert_eq!(inv.operation, "writeCoin");
            assert_eq!(inv.op_class, "update-with-coin-check");
            assert_eq!(inv.op_class_coin_index, Some(0));
            assert_eq!(inv.op_class_recipient_index, Some(1));
            assert_eq!(inv.field.as_deref(), Some("nested_base"));
            assert_eq!(inv.field_path.len(), 2);
            let has_coin_commit = inv.vm_ops.iter().any(|op| {
                op.0.get("value")
                    .and_then(|v| v.get("value"))
                    .and_then(|v| v.get("vm"))
                    .and_then(RuntimeValue::as_str)
                    == Some("coin-commit")
            });
            assert!(has_coin_commit, "expected vm:coin-commit");
            let has_vm_add = inv.vm_ops.iter().any(|op| {
                op.0.get("n")
                    .and_then(|v| v.get("vm"))
                    .and_then(RuntimeValue::as_str)
                    == Some("add")
            });
            assert!(has_vm_add, "expected vm:add");
        }
        other => panic!("expected coin-checked AdtOp, got {other:?}"),
    }

    // 3. Impure inline lambda fold + byte-honest raw Bytes literal inside `initial`
    match &items[2] {
        Statement::Const {
            value:
                Expression::Fold {
                    length,
                    function,
                    initial,
                    ..
                },
            ..
        } => {
            assert_eq!(length.as_u32(), Some(2));
            assert_eq!(
                function.get("kind").and_then(RuntimeValue::as_str),
                Some("lambda")
            );
            let init_val = initial
                .get("value")
                .and_then(|v| v.get("value"))
                .expect("initial literal value");
            assert_eq!(
                init_val,
                &RuntimeValue::Bytes(vec![0xde, 0xad, 0xbe, 0xef]),
                "Bytes literal in fold initial must stay raw RuntimeValue::Bytes (not hex string)"
            );
        }
        other => panic!("expected Fold, got {other:?}"),
    }
}
