#![allow(clippy::similar_names)]
//! Unit tests for the direct `MoonIr` -> ZKIR v3.2 compiler and artifact emitter.

use std::borrow::Cow;
use std::collections::BTreeMap;

use ethnum::U256;
use moonproof_ir::RuntimeValue;
use moonproof_ir::ir::{
    AdtOpInvocation, Argument, BindingTarget, CircuitBody, Expression, FieldType, IntLit, MoonIr,
    Native, Statement, StructField, TupleItem, TypeDescriptor, VmInstr, Witness,
};
use moonproof_ir::layout::{
    CURVE25519_SCALAR_MODULUS, ChunkOrder, SECP256R1_SCALAR_MODULUS, bytes_to_field_chunks,
};
use moonproof_ledger::base_crypto::fab::AlignedValue;
use moonproof_ledger::onchain_runtime::ops::{Key, Op};
use moonproof_ledger::onchain_runtime::result_mode::ResultModeVerify;
use moonproof_ledger::onchain_runtime::state::{AlignedValueChecked, StateValue};
use moonproof_ledger::serialize::tagged_deserialize;
use moonproof_ledger::storage::arena::Sp;
use moonproof_ledger::storage::db::InMemoryDB;
use moonproof_ledger::storage::storage::Array as StorageArray;
use moonproof_ledger::transient_crypto::curve::Fr;
use moonproof_ledger::transient_crypto::fab::ValueReprAlignedValue;
use moonproof_ledger::transient_crypto::hash::transient_commit;
use moonproof_ledger::transient_crypto::merkle_tree::leaf_hash;
use moonproof_ledger::transient_crypto::proofs::{KeyLocation, ProofPreimage};
use moonproof_ledger::transient_crypto::repr::FieldRepr;
use moonproof_ledger::zkir_v3::IrSource;
use moonproof_ledger::zkir_v3::ir_instructions::{
    ec_mul::ec_mul_offcircuit, encode::encode_offcircuit, from_bytes::from_bytes_offcircuit,
    from_coordinates::from_coordinates_offcircuit, to_bytes::to_bytes_offcircuit,
};
use moonproof_ledger::zkir_v3::ir_types::{IrType, IrValue};
use sha2::{Digest, Sha256, Sha512};

use crate::{
    CompileError, compile_circuit_to_ir_source, compile_circuit_to_zkir_json,
    compile_contract_to_zkir, emit_contract_artifacts,
};

fn build_preimage(
    inputs: Vec<Fr>,
    outputs: &[Fr],
    private_transcript: Vec<Fr>,
    public_transcript_inputs: Vec<Fr>,
    public_transcript_outputs: Vec<Fr>,
) -> ProofPreimage {
    let rand = Fr::from(42u64);
    let mut comm_elems = inputs.clone();
    comm_elems.extend_from_slice(outputs);
    let comm = transient_commit(&comm_elems[..], rand);

    ProofPreimage {
        inputs,
        private_transcript,
        public_transcript_inputs,
        public_transcript_outputs,
        binding_input: Fr::from(7u64),
        communications_commitment: Some((comm, rand)),
        key_location: KeyLocation(Cow::Borrowed("test-circuit")),
    }
}

fn uint_ty(max: u128) -> TypeDescriptor {
    TypeDescriptor::Uint {
        maxval: IntLit::from_u128(max),
        alignment_bytes: None,
    }
}

fn call(function: &str, arguments: Vec<Expression>) -> Expression {
    Expression::Call {
        function: function.to_owned(),
        function_uniq: None,
        arguments,
        span: None,
    }
}

fn vm_instr(pairs: Vec<(&str, RuntimeValue)>) -> VmInstr {
    let mut map = BTreeMap::new();
    for (k, v) in pairs {
        map.insert(k.to_owned(), v);
    }
    VmInstr(map)
}

fn rv_obj(pairs: Vec<(&str, RuntimeValue)>) -> RuntimeValue {
    let mut map = BTreeMap::new();
    for (k, v) in pairs {
        map.insert(k.to_owned(), v);
    }
    RuntimeValue::Object(map)
}

fn build_arithmetic_ir() -> MoonIr {
    let mut ir = MoonIr::new("0.36.1", "0.28.0", "0.14.0");

    // Helper circuit: double(x: Uint<0..100>) -> Uint<0..200> { x + x }
    ir.add_circuit(CircuitBody {
        name: "double".to_owned(),
        internal_name: "_double".to_owned(),
        internal_uniq: Some(1),
        exported: false,
        pure: true,
        proof: false,
        arguments: vec![Argument {
            name: "x".to_owned(),
            arg_type: uint_ty(100),
        }],
        result_type: uint_ty(200),
        body: Statement::Expr {
            value: Expression::Binop {
                op: "+".to_owned(),
                bits: None,
                of_type: Some(uint_ty(200)),
                left: Box::new(Expression::Var {
                    name: "x".to_owned(),
                }),
                right: Box::new(Expression::Var {
                    name: "x".to_owned(),
                }),
            },
        },
    });

    // Exported circuit: compute(a: Uint<0..100>, b: Uint<0..100>) -> Uint<0..200>
    //   const d: Uint<0..200> = double(a);
    //   d - b
    ir.add_circuit(CircuitBody {
        name: "compute".to_owned(),
        internal_name: "_compute".to_owned(),
        internal_uniq: Some(2),
        exported: true,
        pure: true,
        proof: true,
        arguments: vec![
            Argument {
                name: "a".to_owned(),
                arg_type: uint_ty(100),
            },
            Argument {
                name: "b".to_owned(),
                arg_type: uint_ty(100),
            },
        ],
        result_type: uint_ty(200),
        body: Statement::Seq {
            items: vec![
                Statement::Const {
                    binding: BindingTarget {
                        name: "d".to_owned(),
                        binding_type: uint_ty(200),
                    },
                    value: Expression::Call {
                        function: "double".to_owned(),
                        function_uniq: Some(1),
                        arguments: vec![Expression::Var {
                            name: "a".to_owned(),
                        }],
                        span: None,
                    },
                },
                Statement::Expr {
                    value: Expression::Binop {
                        op: "-".to_owned(),
                        bits: None,
                        of_type: Some(uint_ty(200)),
                        left: Box::new(Expression::Var {
                            name: "d".to_owned(),
                        }),
                        right: Box::new(Expression::Var {
                            name: "b".to_owned(),
                        }),
                    },
                },
            ],
        },
    });

    ir
}

#[test]
fn pure_arithmetic_and_range_checks_pass_ir_source_check() {
    let ir = build_arithmetic_ir();

    let zkir_json = compile_circuit_to_zkir_json(&ir, "compute").expect("lower to ZKIR JSON");
    assert_eq!(zkir_json["version"]["major"], 3);
    assert_eq!(zkir_json["version"]["minor"], 2);
    assert_eq!(zkir_json["do_communications_commitment"], true);

    let ir_source = compile_circuit_to_ir_source(&ir, "compute").expect("deserialize IrSource");

    // Valid execution: a = 40, b = 15 -> 2*40 - 15 = 65
    let good = build_preimage(
        vec![Fr::from(40u64), Fr::from(15u64)],
        &[Fr::from(65u64)],
        vec![],
        vec![],
        vec![],
    );
    good.check(&ir_source)
        .expect("valid arithmetic preimage must pass IrSource::check");

    // Out-of-range non-power-of-two input: a = 101 (> 100, still fits in 7 bits!) must FAIL!
    let bad_range = build_preimage(
        vec![Fr::from(101u64), Fr::from(10u64)],
        &[Fr::from(192u64)],
        vec![],
        vec![],
        vec![],
    );
    assert!(
        bad_range.check(&ir_source).is_err(),
        "input exceeding non-power-of-two maxval=100 must fail check"
    );

    // Subtraction underflow: a = 10 -> d = 20, b = 30 -> 20 - 30 underflows -> must FAIL!
    let bad_underflow = build_preimage(
        vec![Fr::from(10u64), Fr::from(30u64)],
        &[Fr::from(0u64)],
        vec![],
        vec![],
        vec![],
    );
    assert!(
        bad_underflow.check(&ir_source).is_err(),
        "subtraction underflow must fail check"
    );
}

#[test]
fn cyclic_circuit_call_is_rejected() {
    let mut ir = MoonIr::new("0.36.1", "0.28.0", "0.14.0");
    ir.add_circuit(CircuitBody {
        name: "recur".to_owned(),
        internal_name: "_recur".to_owned(),
        internal_uniq: Some(1),
        exported: true,
        pure: true,
        proof: true,
        arguments: vec![Argument {
            name: "x".to_owned(),
            arg_type: TypeDescriptor::Field,
        }],
        result_type: TypeDescriptor::Field,
        body: Statement::Expr {
            value: Expression::Call {
                function: "recur".to_owned(),
                function_uniq: Some(1),
                arguments: vec![Expression::Var {
                    name: "x".to_owned(),
                }],
                span: None,
            },
        },
    });

    let err = compile_circuit_to_zkir_json(&ir, "recur").unwrap_err();
    assert!(
        matches!(err, CompileError::CyclicCall(ref name) if name == "recur"),
        "expected CyclicCall, got {err:?}"
    );
}

fn build_gated_if_ir() -> MoonIr {
    let mut ir = MoonIr::new("0.36.1", "0.28.0", "0.14.0");
    let u64_ty = uint_ty(u128::from(u64::MAX));
    ir.add_witness(Witness {
        name: "secret_factor".to_owned(),
        arguments: vec![],
        result_type: u64_ty.clone(),
    });

    // circuit gated(flag: Boolean, target: Uint<64>) -> Uint<64> {
    //   let out: Uint<64>;
    //   if (flag) {
    //     const w: Uint<64> = secret_factor();
    //     assert(w == target, "witness mismatch");
    //     out = w + 1;
    //   } else {
    //     out = target;
    //   }
    //   out
    // }
    ir.add_circuit(CircuitBody {
        name: "gated".to_owned(),
        internal_name: "_gated".to_owned(),
        internal_uniq: None,
        exported: true,
        pure: false,
        proof: true,
        arguments: vec![
            Argument {
                name: "flag".to_owned(),
                arg_type: TypeDescriptor::Boolean,
            },
            Argument {
                name: "target".to_owned(),
                arg_type: u64_ty.clone(),
            },
        ],
        result_type: u64_ty.clone(),
        body: Statement::Seq {
            items: vec![
                Statement::ConstDestructure {
                    bindings: vec![BindingTarget {
                        name: "out".to_owned(),
                        binding_type: u64_ty.clone(),
                    }],
                },
                Statement::If {
                    cond: Expression::Var {
                        name: "flag".to_owned(),
                    },
                    then: Box::new(Statement::Seq {
                        items: vec![
                            Statement::Const {
                                binding: BindingTarget {
                                    name: "w".to_owned(),
                                    binding_type: u64_ty.clone(),
                                },
                                value: call("secret_factor", vec![]),
                            },
                            Statement::Expr {
                                value: Expression::Assert {
                                    cond: Box::new(Expression::Eq {
                                        of_type: Some(u64_ty.clone()),
                                        left: Box::new(Expression::Var {
                                            name: "w".to_owned(),
                                        }),
                                        right: Box::new(Expression::Var {
                                            name: "target".to_owned(),
                                        }),
                                    }),
                                    message: "witness mismatch".to_owned(),
                                },
                            },
                            Statement::Expr {
                                value: Expression::Assign {
                                    name: "out".to_owned(),
                                    value: Box::new(Expression::Binop {
                                        op: "+".to_owned(),
                                        bits: None,
                                        of_type: Some(u64_ty),
                                        left: Box::new(Expression::Var {
                                            name: "w".to_owned(),
                                        }),
                                        right: Box::new(Expression::Literal {
                                            value: RuntimeValue::Int(1),
                                        }),
                                    }),
                                },
                            },
                        ],
                    }),
                    r#else: Some(Box::new(Statement::Expr {
                        value: Expression::Assign {
                            name: "out".to_owned(),
                            value: Box::new(Expression::Var {
                                name: "target".to_owned(),
                            }),
                        },
                    })),
                },
                Statement::Expr {
                    value: Expression::Var {
                        name: "out".to_owned(),
                    },
                },
            ],
        },
    });
    ir
}

#[test]
fn conditional_if_witness_and_guarded_assert_pass_both_branches() {
    let ir = build_gated_if_ir();
    let ir_source = compile_circuit_to_ir_source(&ir, "gated").expect("compile gated");

    // True branch: flag = 1, target = 99, witness = 99 -> assert(99 == 99) passes, output = 100.
    let true_branch = build_preimage(
        vec![Fr::from(1u64), Fr::from(99u64)],
        &[Fr::from(100u64)],
        vec![Fr::from(99u64)],
        vec![],
        vec![],
    );
    true_branch
        .check(&ir_source)
        .expect("true branch must pass IrSource::check");

    // True branch with wrong witness (50 != 99) must FAIL!
    let true_branch_bad = build_preimage(
        vec![Fr::from(1u64), Fr::from(99u64)],
        &[Fr::from(51u64)],
        vec![Fr::from(50u64)],
        vec![],
        vec![],
    );
    assert!(
        true_branch_bad.check(&ir_source).is_err(),
        "true branch with failing assert must fail check"
    );

    // False branch: flag = 0, target = 99, EMPTY private transcript -> witness defaults to 0
    // (0 != 99), guarded assert does NOT fail, cond_select picks else branch -> output = 99!
    let false_branch = build_preimage(
        vec![Fr::from(0u64), Fr::from(99u64)],
        &[Fr::from(99u64)],
        vec![],
        vec![],
        vec![],
    );
    false_branch
        .check(&ir_source)
        .expect("false branch must pass IrSource::check without consuming witness");
}

fn counter_increment_vm_ops() -> Vec<VmInstr> {
    vec![
        vm_instr(vec![
            ("op", RuntimeValue::String("idx".to_owned())),
            ("cached", RuntimeValue::Bool(false)),
            ("pushPath", RuntimeValue::Bool(true)),
            (
                "path",
                RuntimeValue::Array(vec![rv_obj(vec![
                    ("vm", RuntimeValue::String("align".to_owned())),
                    ("value", RuntimeValue::Int(0)),
                    ("bytes", RuntimeValue::Int(1)),
                ])]),
            ),
        ]),
        vm_instr(vec![
            ("op", RuntimeValue::String("addi".to_owned())),
            ("immediate", RuntimeValue::Int(1)),
        ]),
        vm_instr(vec![
            ("op", RuntimeValue::String("ins".to_owned())),
            ("cached", RuntimeValue::Bool(true)),
            ("n", RuntimeValue::Int(1)),
        ]),
    ]
}

fn map_lookup_vm_ops() -> Vec<VmInstr> {
    let key_ty =
        serde_json::from_value(serde_json::to_value(uint_ty(u128::from(u64::MAX))).unwrap())
            .unwrap();
    vec![
        vm_instr(vec![
            ("op", RuntimeValue::String("dup".to_owned())),
            ("n", RuntimeValue::Int(0)),
        ]),
        vm_instr(vec![
            ("op", RuntimeValue::String("idx".to_owned())),
            ("cached", RuntimeValue::Bool(false)),
            ("pushPath", RuntimeValue::Bool(false)),
            (
                "path",
                RuntimeValue::Array(vec![
                    rv_obj(vec![
                        ("vm", RuntimeValue::String("align".to_owned())),
                        ("value", RuntimeValue::Int(1)),
                        ("bytes", RuntimeValue::Int(1)),
                    ]),
                    rv_obj(vec![
                        ("vm", RuntimeValue::String("ref".to_owned())),
                        ("type", key_ty),
                        (
                            "value",
                            rv_obj(vec![
                                ("kind", RuntimeValue::String("var".to_owned())),
                                ("name", RuntimeValue::String("k".to_owned())),
                            ]),
                        ),
                    ]),
                ]),
            ),
        ]),
        vm_instr(vec![
            ("op", RuntimeValue::String("popeq".to_owned())),
            ("cached", RuntimeValue::Bool(false)),
        ]),
    ]
}

fn build_stateful_adt_ir() -> MoonIr {
    let mut ir = MoonIr::new("0.36.1", "0.28.0", "0.14.0");
    let u64_ty = uint_ty(u128::from(u64::MAX));
    ir.add_circuit(CircuitBody {
        name: "bump_and_read".to_owned(),
        internal_name: "_bump_and_read".to_owned(),
        internal_uniq: None,
        exported: true,
        pure: false,
        proof: true,
        arguments: vec![Argument {
            name: "k".to_owned(),
            arg_type: u64_ty.clone(),
        }],
        result_type: u64_ty.clone(),
        body: Statement::Seq {
            items: vec![
                Statement::Expr {
                    value: Expression::AdtOp(AdtOpInvocation {
                        adt: "Counter".to_owned(),
                        operation: "increment".to_owned(),
                        op_class: "update".to_owned(),
                        op_class_coin_index: None,
                        op_class_recipient_index: None,
                        field: Some("count".to_owned()),
                        field_path: vec![],
                        arguments: vec![],
                        result_type: TypeDescriptor::Tuple { types: vec![] },
                        vm_ops: counter_increment_vm_ops(),
                        span: None,
                    }),
                },
                Statement::Expr {
                    value: Expression::AdtOp(AdtOpInvocation {
                        adt: "Map".to_owned(),
                        operation: "lookup".to_owned(),
                        op_class: "read".to_owned(),
                        op_class_coin_index: None,
                        op_class_recipient_index: None,
                        field: Some("balances".to_owned()),
                        field_path: vec![],
                        arguments: vec![],
                        result_type: u64_ty,
                        vm_ops: map_lookup_vm_ops(),
                        span: None,
                    }),
                },
            ],
        },
    });
    ir
}

fn expected_stateful_public_inputs(key_val: u64, read_val: u64) -> Vec<Fr> {
    use moonproof_ledger::base_crypto::fab::AlignedValue;
    let ops: Vec<Op<ResultModeVerify, InMemoryDB>> = vec![
        Op::Idx {
            cached: false,
            push_path: true,
            path: StorageArray::from(vec![Key::Value(
                AlignedValueChecked::try_from(AlignedValue::from(0u8)).unwrap(),
            )]),
        },
        Op::Addi { immediate: 1 },
        Op::Ins { cached: true, n: 1 },
        Op::Dup { n: 0 },
        Op::Idx {
            cached: false,
            push_path: false,
            path: StorageArray::from(vec![
                Key::Value(AlignedValueChecked::try_from(AlignedValue::from(1u8)).unwrap()),
                Key::Value(AlignedValueChecked::try_from(AlignedValue::from(key_val)).unwrap()),
            ]),
        },
        Op::Popeq {
            cached: false,
            result: AlignedValue::from(read_val),
        },
    ];
    let mut out = Vec::new();
    for op in &ops {
        op.field_repr(&mut out);
    }
    out
}

fn assert_manifest_file_entry(entry: &serde_json::Value, expected_bytes: &[u8]) {
    assert_eq!(entry["type"], "file");
    assert_eq!(
        entry["size"],
        u64::try_from(expected_bytes.len()).expect("len fits u64")
    );
    assert_eq!(entry["hash"], hex::encode(Sha256::digest(expected_bytes)));
}

#[test]
fn stateful_counter_and_map_adt_ops_and_manifest_integrity() {
    let ir = build_stateful_adt_ir();
    let compiled_map = compile_contract_to_zkir(&ir).expect("compile contract");
    let compiled = compiled_map
        .get("bump_and_read")
        .expect("exported circuit compiled");
    assert_eq!(compiled.zkir_json["do_communications_commitment"], true);
    assert!(compiled.ir_source.do_communications_commitment);

    // Verify exact `impact` alignment with `Op::field_repr()` via `ProofPreimage::check`!
    let key_val: u64 = 1234;
    let read_val: u64 = 5678;
    let preimage = build_preimage(
        vec![Fr::from(key_val)],
        &[Fr::from(read_val)],
        vec![],
        expected_stateful_public_inputs(key_val, read_val),
        vec![Fr::from(read_val)],
    );
    preimage
        .check(&compiled.ir_source)
        .expect("stateful AdtOp impact ops must match Op::field_repr() 1-to-1");

    // Verify `emit_contract_artifacts` (.zkir, .bzkir tagged round-trip, and manifest SHA-256).
    let artifacts = emit_contract_artifacts(&ir).expect("emit artifacts");
    let zkir_str = artifacts
        .zkir_json
        .get("bump_and_read")
        .expect("zkir JSON present");
    let bzkir_bytes = artifacts
        .bzkir
        .get("bump_and_read")
        .expect("bzkir bytes present");

    let decoded_ir: IrSource =
        tagged_deserialize(bzkir_bytes.as_slice()).expect("bzkir tagged_deserialize");
    assert_eq!(decoded_ir, compiled.ir_source);

    let manifest: serde_json::Value =
        serde_json::from_str(&artifacts.manifest_json).expect("manifest valid JSON");
    assert_eq!(manifest["manifest-version"], "1");
    assert_eq!(manifest["compiler-version"], "0.36.1");
    assert_eq!(manifest["zkir"]["type"], "directory");

    assert_manifest_file_entry(&manifest["zkir"]["bump_and_read.zkir"], zkir_str.as_bytes());
    assert_manifest_file_entry(&manifest["zkir"]["bump_and_read.bzkir"], bzkir_bytes);
    assert_manifest_file_entry(&manifest["compiler"]["contract.mpir"], &artifacts.mpir);
}

#[test]
fn bytes32_msb_lsb_chunk_ordering_matches_persistent_hash() {
    let mut ir = MoonIr::new("0.36.1", "0.28.0", "0.14.0");
    ir.add_native(Native::new_intrinsic(
        "persistentHash",
        "persistentHash",
        "hash",
        vec![Argument {
            name: "value".to_owned(),
            arg_type: TypeDescriptor::Bytes { length: 32 },
        }],
        TypeDescriptor::Bytes { length: 32 },
    ));

    ir.add_circuit(CircuitBody {
        name: "hash32".to_owned(),
        internal_name: "_hash32".to_owned(),
        internal_uniq: None,
        exported: true,
        pure: true,
        proof: true,
        arguments: vec![Argument {
            name: "msg".to_owned(),
            arg_type: TypeDescriptor::Bytes { length: 32 },
        }],
        result_type: TypeDescriptor::Bytes { length: 32 },
        body: Statement::Expr {
            value: Expression::Call {
                function: "persistentHash".to_owned(),
                function_uniq: None,
                arguments: vec![Expression::Var {
                    name: "msg".to_owned(),
                }],
                span: None,
            },
        },
    });

    let ir_source = compile_circuit_to_ir_source(&ir, "hash32").expect("compile hash32");

    // Distinct 32-byte input so MSB byte[31] (= 0xfe) and LSB bytes[0..31] (= 1..=31) are
    // unmistakable if chunk order were ever swapped.
    let mut raw_msg = [0u8; 32];
    for (i, b) in raw_msg[..31].iter_mut().enumerate() {
        #[allow(clippy::cast_possible_truncation)]
        {
            *b = (i as u8) + 1;
        }
    }
    raw_msg[31] = 0xfe;

    let expected_digest: [u8; 32] = Sha256::digest(raw_msg).into();

    // Encode both input and expected output in FAB MSB-first order ([byte[31], bytes[0..31]]).
    let in_chunks = bytes_to_field_chunks(&raw_msg, ChunkOrder::MsbFirst);
    let in_frs: Vec<Fr> = in_chunks
        .iter()
        .map(|c| Fr::from_le_bytes(c).expect("31-byte chunk fits Fr"))
        .collect();
    assert_eq!(in_frs[0], Fr::from(0xfe_u64));

    let out_chunks = bytes_to_field_chunks(&expected_digest, ChunkOrder::MsbFirst);
    let out_frs: Vec<Fr> = out_chunks
        .iter()
        .map(|c| Fr::from_le_bytes(c).expect("31-byte chunk fits Fr"))
        .collect();

    // If MSB/LSB chunk ordering is exact, `ProofPreimage::check` verifies both:
    //   1. `persistent_hash` hashed `raw_msg` (not chunk-swapped bytes!), and
    //   2. `bytes_into_natives` + `reorder_chunks(LsbFirst -> MsbFirst)` produced `out_frs`
    //      matching `communications_commitment`!
    let preimage = build_preimage(in_frs.clone(), &out_frs, vec![], vec![], vec![]);
    preimage
        .check(&ir_source)
        .expect("Bytes<32> MSB/LSB ordering on persistentHash must pass IrSource::check");

    // Sanity check: swapping output chunks MUST fail communications_commitment!
    let swapped_out = vec![out_frs[1], out_frs[0]];
    let bad_preimage = build_preimage(in_frs, &swapped_out, vec![], vec![], vec![]);
    assert!(
        bad_preimage.check(&ir_source).is_err(),
        "swapped MSB/LSB output chunks must fail check"
    );
}

fn bytes_to_fab_frs(bytes: &[u8]) -> Vec<Fr> {
    bytes_to_field_chunks(bytes, ChunkOrder::MsbFirst)
        .iter()
        .map(|c| Fr::from_le_bytes(c).expect("chunk fits Fr"))
        .collect()
}

fn u256_to_fr(v: U256) -> Fr {
    Fr::from_le_bytes(&v.to_le_bytes()).expect("U256 < Fr::MODULUS")
}

/// Native BLS12-381 scalar field modulus `r`.
const TEST_FR_MODULUS: U256 = U256::from_words(
    0x73ED_A753_299D_7D48_3339_D808_09A1_D805,
    0x53BD_A402_FFFE_5BFE_FFFF_FFFF_0000_0001,
);

fn build_push_leaf_hash_ir() -> MoonIr {
    let mut ir = MoonIr::new("0.36.1", "0.28.0", "0.14.0");
    let leaf_ty = TypeDescriptor::Bytes { length: 32 };
    let leaf_ty_rv: RuntimeValue =
        serde_json::from_value(serde_json::to_value(&leaf_ty).unwrap()).unwrap();

    let push_leaf_hash_op = vm_instr(vec![
        ("op", RuntimeValue::String("push".to_owned())),
        ("storage", RuntimeValue::Bool(false)),
        (
            "value",
            rv_obj(vec![
                ("vm", RuntimeValue::String("state-value".to_owned())),
                ("kind", RuntimeValue::String("cell".to_owned())),
                (
                    "value",
                    rv_obj(vec![
                        ("vm", RuntimeValue::String("leaf-hash".to_owned())),
                        (
                            "value",
                            rv_obj(vec![
                                ("vm", RuntimeValue::String("ref".to_owned())),
                                ("type", leaf_ty_rv),
                                (
                                    "value",
                                    rv_obj(vec![
                                        ("kind", RuntimeValue::String("var".to_owned())),
                                        ("name", RuntimeValue::String("leaf".to_owned())),
                                    ]),
                                ),
                            ]),
                        ),
                    ]),
                ),
            ]),
        ),
    ]);

    ir.add_circuit(CircuitBody {
        name: "push_leaf".to_owned(),
        internal_name: "_push_leaf".to_owned(),
        internal_uniq: None,
        exported: true,
        pure: false,
        proof: true,
        arguments: vec![Argument {
            name: "leaf".to_owned(),
            arg_type: leaf_ty,
        }],
        result_type: TypeDescriptor::Tuple { types: vec![] },
        body: Statement::Expr {
            value: Expression::AdtOp(AdtOpInvocation {
                adt: "MerkleTree".to_owned(),
                operation: "insert".to_owned(),
                op_class: "update".to_owned(),
                op_class_coin_index: None,
                op_class_recipient_index: None,
                field: Some("tree".to_owned()),
                field_path: vec![],
                arguments: vec![],
                result_type: TypeDescriptor::Tuple { types: vec![] },
                vm_ops: vec![push_leaf_hash_op],
                span: None,
            }),
        },
    });
    ir
}

#[test]
fn vm_leaf_hash_6_byte_domain_matches_ledger_leaf_hash() {
    let ir = build_push_leaf_hash_ir();
    let ir_source = compile_circuit_to_ir_source(&ir, "push_leaf").expect("compile push_leaf");

    let mut raw_leaf = [0u8; 32];
    for (i, b) in raw_leaf.iter_mut().enumerate() {
        #[allow(clippy::cast_possible_truncation)]
        {
            *b = (i as u8).wrapping_mul(7).wrapping_add(3);
        }
    }

    // Reference digest from moonproof_ledger::transient_crypto::merkle_tree::leaf_hash.
    let expected_hash = leaf_hash(&ValueReprAlignedValue(AlignedValue::from(raw_leaf)));
    let expected_op: Op<ResultModeVerify, InMemoryDB> = Op::Push {
        storage: false,
        value: StateValue::Cell(Sp::new(
            AlignedValueChecked::try_from(AlignedValue::from(expected_hash.0)).unwrap(),
        )),
    };
    let mut expected_pub_inputs = Vec::new();
    expected_op.field_repr(&mut expected_pub_inputs);

    let in_frs = bytes_to_fab_frs(&raw_leaf);
    let preimage = build_preimage(in_frs.clone(), &[], vec![], expected_pub_inputs, vec![]);
    preimage.check(&ir_source).expect(
        "vm:leaf-hash must match ledger transient_crypto::merkle_tree::leaf_hash bit-for-bit",
    );

    // Verify 32-byte zero-padded domain separator digest MUST fail check.
    let mut bad_tag = [0u8; 32];
    bad_tag[..6].copy_from_slice(b"mdn:lh");
    let mut bad_hasher = Sha256::new();
    bad_hasher.update(bad_tag);
    bad_hasher.update(raw_leaf);
    let bad_digest: [u8; 32] = bad_hasher.finalize().into();
    let bad_op: Op<ResultModeVerify, InMemoryDB> = Op::Push {
        storage: false,
        value: StateValue::Cell(Sp::new(
            AlignedValueChecked::try_from(AlignedValue::from(bad_digest)).unwrap(),
        )),
    };
    let mut bad_pub_inputs = Vec::new();
    bad_op.field_repr(&mut bad_pub_inputs);
    let bad_preimage = build_preimage(in_frs, &[], vec![], bad_pub_inputs, vec![]);
    assert!(
        bad_preimage.check(&ir_source).is_err(),
        "32-byte zero-padded domain separator must fail check"
    );
}

#[test]
fn uint128_mul_rejects_field_modulus_wraparound_overflow() {
    let mut ir = MoonIr::new("0.36.1", "0.28.0", "0.14.0");
    let u128_ty = uint_ty(u128::MAX);
    ir.add_circuit(CircuitBody {
        name: "mul128".to_owned(),
        internal_name: "_mul128".to_owned(),
        internal_uniq: None,
        exported: true,
        pure: true,
        proof: true,
        arguments: vec![
            Argument {
                name: "a".to_owned(),
                arg_type: u128_ty.clone(),
            },
            Argument {
                name: "b".to_owned(),
                arg_type: u128_ty.clone(),
            },
        ],
        result_type: u128_ty.clone(),
        body: Statement::Expr {
            value: Expression::Binop {
                op: "*".to_owned(),
                bits: None,
                of_type: Some(u128_ty),
                left: Box::new(Expression::Var {
                    name: "a".to_owned(),
                }),
                right: Box::new(Expression::Var {
                    name: "b".to_owned(),
                }),
            },
        },
    });

    let ir_source = compile_circuit_to_ir_source(&ir, "mul128").expect("compile mul128");

    // Valid max boundary: (2^64 - 1) * (2^64 + 1) = 2^128 - 1.
    let a_ok = (1u128 << 64) - 1;
    let b_ok = (1u128 << 64) + 1;
    let good = build_preimage(
        vec![Fr::from(a_ok), Fr::from(b_ok)],
        &[Fr::from(u128::MAX)],
        vec![],
        vec![],
        vec![],
    );
    good.check(&ir_source)
        .expect("valid Uint<128> boundary multiplication must pass");

    // Carry-out-of-128 overflow: (2^64 - 1) * (2^64 + 2) = 2^128 + 2^64 - 2 (overflows Uint<128>).
    let a_carry = (1u128 << 64) - 1;
    let b_carry = (1u128 << 64) + 2;
    let prod_carry = Fr::from(a_carry) * Fr::from(b_carry);
    let bad_carry = build_preimage(
        vec![Fr::from(a_carry), Fr::from(b_carry)],
        &[prod_carry],
        vec![],
        vec![],
        vec![],
    );
    assert!(
        bad_carry.check(&ir_source).is_err(),
        "Uint<128> carry-out overflow must fail check"
    );

    // Modular wraparound attack: find a, b < 2^128 such that a * b = r + k with k < 2^128!
    // Take a = 2^127, b = (r / 2^127) + 1 -> a * b = r + (2^127 - (r mod 2^127)),
    // so `a * b mod r < 2^127 < 2^128`!
    let two_127 = U256::ONE << 127;
    let a_wrap_u256 = two_127;
    let b_wrap_u256 = (TEST_FR_MODULUS / two_127) + U256::ONE;
    assert!(b_wrap_u256 <= U256::from(u128::MAX));
    let k_wrap_u256 = two_127 - (TEST_FR_MODULUS % two_127);
    assert!(k_wrap_u256 <= U256::from(u128::MAX));
    let a_wrap = u256_to_fr(a_wrap_u256);
    let b_wrap = u256_to_fr(b_wrap_u256);
    let wrapped_out = a_wrap * b_wrap;
    assert_eq!(wrapped_out, u256_to_fr(k_wrap_u256));

    let bad_wrap = build_preimage(vec![a_wrap, b_wrap], &[wrapped_out], vec![], vec![], vec![]);
    assert!(
        bad_wrap.check(&ir_source).is_err(),
        "Uint<128> * Uint<128> modular wraparound witness a*b = r + k must fail check"
    );
}

#[test]
fn uint254_add_rejects_field_modulus_wraparound() {
    let mut ir = MoonIr::new("0.36.1", "0.28.0", "0.14.0");
    let max254: U256 = (U256::ONE << 254u32) - U256::ONE;
    let u254_ty = TypeDescriptor::Uint {
        maxval: IntLit(ethnum::I256::from_le_bytes(max254.to_le_bytes())),
        alignment_bytes: None,
    };
    ir.add_circuit(CircuitBody {
        name: "add254".to_owned(),
        internal_name: "_add254".to_owned(),
        internal_uniq: None,
        exported: true,
        pure: true,
        proof: true,
        arguments: vec![
            Argument {
                name: "a".to_owned(),
                arg_type: u254_ty.clone(),
            },
            Argument {
                name: "b".to_owned(),
                arg_type: u254_ty.clone(),
            },
        ],
        result_type: u254_ty.clone(),
        body: Statement::Expr {
            value: Expression::Binop {
                op: "+".to_owned(),
                bits: None,
                of_type: Some(u254_ty),
                left: Box::new(Expression::Var {
                    name: "a".to_owned(),
                }),
                right: Box::new(Expression::Var {
                    name: "b".to_owned(),
                }),
            },
        },
    });

    let ir_source = compile_circuit_to_ir_source(&ir, "add254").expect("compile add254");

    // Valid addition passes.
    let good = build_preimage(
        vec![Fr::from(100u64), Fr::from(200u64)],
        &[Fr::from(300u64)],
        vec![],
        vec![],
        vec![],
    );
    good.check(&ir_source).expect("valid Uint<254> add passes");

    // Wraparound witness: a = 2^254 - 1, b = r - a + 5 (also < 2^254), a + b = r + 5 = 5 mod r!
    let a_u = max254;
    let b_u = TEST_FR_MODULUS - a_u + U256::from(5u64);
    assert!(b_u <= max254);
    let a_fr = u256_to_fr(a_u);
    let b_fr = u256_to_fr(b_u);
    assert_eq!(a_fr + b_fr, Fr::from(5u64));

    let bad_wrap = build_preimage(vec![a_fr, b_fr], &[Fr::from(5u64)], vec![], vec![], vec![]);
    assert!(
        bad_wrap.check(&ir_source).is_err(),
        "Uint<254> + Uint<254> wraparound witness a+b = r + 5 must fail check"
    );
}

#[test]
fn popeq_enforces_type_range_constraints_on_public_input() {
    let mut ir = MoonIr::new("0.36.1", "0.28.0", "0.14.0");
    let bounded_ty = uint_ty(100);
    ir.add_circuit(CircuitBody {
        name: "read_bounded".to_owned(),
        internal_name: "_read_bounded".to_owned(),
        internal_uniq: None,
        exported: true,
        pure: false,
        proof: true,
        arguments: vec![],
        result_type: bounded_ty.clone(),
        body: Statement::Expr {
            value: Expression::AdtOp(AdtOpInvocation {
                adt: "Cell".to_owned(),
                operation: "read".to_owned(),
                op_class: "read".to_owned(),
                op_class_coin_index: None,
                op_class_recipient_index: None,
                field: Some("val".to_owned()),
                field_path: vec![],
                arguments: vec![],
                result_type: bounded_ty,
                vm_ops: vec![vm_instr(vec![
                    ("op", RuntimeValue::String("popeq".to_owned())),
                    ("cached", RuntimeValue::Bool(false)),
                ])],
                span: None,
            }),
        },
    });

    let ir_source =
        compile_circuit_to_ir_source(&ir, "read_bounded").expect("compile read_bounded");

    let make_popeq_inputs = |v: u8| {
        let op: Op<ResultModeVerify, InMemoryDB> = Op::Popeq {
            cached: false,
            result: AlignedValue::from(v),
        };
        let mut out = Vec::new();
        op.field_repr(&mut out);
        out
    };

    // In-range value 42 <= 100 passes.
    let good = build_preimage(
        vec![],
        &[Fr::from(42u64)],
        vec![],
        make_popeq_inputs(42),
        vec![Fr::from(42u64)],
    );
    good.check(&ir_source)
        .expect("in-range popeq value must pass check");

    // Out-of-range value 101 > 100 MUST fail even though it matches impact transcript!
    let bad = build_preimage(
        vec![],
        &[Fr::from(101u64)],
        vec![],
        make_popeq_inputs(101),
        vec![Fr::from(101u64)],
    );
    assert!(
        bad.check(&ir_source).is_err(),
        "out-of-range popeq public_input (101 > 100) must fail check"
    );
}

fn build_vm_ops_ir(instrs: Vec<VmInstr>) -> MoonIr {
    let mut ir = MoonIr::new("0.36.1", "0.28.0", "0.14.0");
    ir.add_circuit(CircuitBody {
        name: "op_test".to_owned(),
        internal_name: "_op_test".to_owned(),
        internal_uniq: None,
        exported: true,
        pure: false,
        proof: true,
        arguments: vec![Argument {
            name: "x".to_owned(),
            arg_type: uint_ty(100),
        }],
        result_type: TypeDescriptor::Tuple { types: vec![] },
        body: Statement::Expr {
            value: Expression::AdtOp(AdtOpInvocation {
                adt: "Cell".to_owned(),
                operation: "op".to_owned(),
                op_class: "update".to_owned(),
                op_class_coin_index: None,
                op_class_recipient_index: None,
                field: None,
                field_path: vec![],
                arguments: vec![],
                result_type: TypeDescriptor::Tuple { types: vec![] },
                vm_ops: instrs,
                span: None,
            }),
        },
    });
    ir
}

#[test]
fn vm_dup_swap_ins_reject_n_ge_16_and_noop_resolves_static_int() {
    // dup / swap / ins with n >= 16 must fail with InvalidIr.
    for bad_op in [
        vm_instr(vec![
            ("op", RuntimeValue::String("dup".to_owned())),
            ("n", RuntimeValue::Int(16)),
        ]),
        vm_instr(vec![
            ("op", RuntimeValue::String("swap".to_owned())),
            ("n", RuntimeValue::Int(16)),
        ]),
        vm_instr(vec![
            ("op", RuntimeValue::String("ins".to_owned())),
            ("cached", RuntimeValue::Bool(false)),
            ("n", RuntimeValue::Int(16)),
        ]),
    ] {
        let err =
            compile_circuit_to_zkir_json(&build_vm_ops_ir(vec![bad_op]), "op_test").unwrap_err();
        assert!(
            matches!(err, CompileError::InvalidIr(_)),
            "expected InvalidIr for n >= 16, got {err:?}"
        );
    }

    // noop with static vm:add(vm:align(1), vm:align(2)) must emit 3 zero field elements.
    let static_noop = vm_instr(vec![
        ("op", RuntimeValue::String("noop".to_owned())),
        (
            "n",
            rv_obj(vec![
                ("vm", RuntimeValue::String("add".to_owned())),
                (
                    "left",
                    rv_obj(vec![
                        ("vm", RuntimeValue::String("align".to_owned())),
                        ("value", RuntimeValue::Int(1)),
                    ]),
                ),
                (
                    "right",
                    rv_obj(vec![
                        ("vm", RuntimeValue::String("align".to_owned())),
                        ("value", RuntimeValue::Int(2)),
                    ]),
                ),
            ]),
        ),
    ]);
    let ir_source = compile_circuit_to_ir_source(&build_vm_ops_ir(vec![static_noop]), "op_test")
        .expect("static noop compiles");
    let preimage = build_preimage(
        vec![Fr::from(0u64)],
        &[],
        vec![],
        vec![Fr::from(0u64), Fr::from(0u64), Fr::from(0u64)],
        vec![],
    );
    preimage
        .check(&ir_source)
        .expect("static noop(1 + 2) must emit exactly 3 zero public inputs");

    // noop with dynamic vm:ref must return Unsupported error instead of silently emitting 0.
    let dynamic_noop = vm_instr(vec![
        ("op", RuntimeValue::String("noop".to_owned())),
        (
            "n",
            rv_obj(vec![
                ("vm", RuntimeValue::String("ref".to_owned())),
                (
                    "value",
                    rv_obj(vec![
                        ("kind", RuntimeValue::String("var".to_owned())),
                        ("name", RuntimeValue::String("x".to_owned())),
                    ]),
                ),
            ]),
        ),
    ]);
    let err =
        compile_circuit_to_zkir_json(&build_vm_ops_ir(vec![dynamic_noop]), "op_test").unwrap_err();
    assert!(
        matches!(err, CompileError::Unsupported(_)),
        "expected Unsupported for dynamic noop, got {err:?}"
    );
}

#[test]
fn dynamic_vector_ref_rejects_out_of_bounds_index() {
    let mut ir = MoonIr::new("0.36.1", "0.28.0", "0.14.0");
    let u64_ty = uint_ty(u128::from(u64::MAX));
    let vec3_ty = TypeDescriptor::Vector {
        length: 3,
        elt_type: Box::new(u64_ty.clone()),
    };

    ir.add_circuit(CircuitBody {
        name: "vec_get".to_owned(),
        internal_name: "_vec_get".to_owned(),
        internal_uniq: None,
        exported: true,
        pure: true,
        proof: true,
        arguments: vec![
            Argument {
                name: "flag".to_owned(),
                arg_type: TypeDescriptor::Boolean,
            },
            Argument {
                name: "v".to_owned(),
                arg_type: vec3_ty,
            },
            Argument {
                name: "idx".to_owned(),
                arg_type: u64_ty.clone(),
            },
        ],
        result_type: u64_ty.clone(),
        body: Statement::Expr {
            value: Expression::If {
                cond: Box::new(Expression::Var {
                    name: "flag".to_owned(),
                }),
                then: Box::new(Expression::VectorRef {
                    value: Box::new(Expression::Var {
                        name: "v".to_owned(),
                    }),
                    index: Box::new(Expression::Var {
                        name: "idx".to_owned(),
                    }),
                    result_type: u64_ty,
                }),
                r#else: Box::new(Expression::Literal {
                    value: RuntimeValue::Int(0),
                }),
            },
        },
    });

    let ir_source = compile_circuit_to_ir_source(&ir, "vec_get").expect("compile vec_get");

    // In-bounds index 2 returns v[2] = 30.
    let ok = build_preimage(
        vec![
            Fr::from(1u64),
            Fr::from(10u64),
            Fr::from(20u64),
            Fr::from(30u64),
            Fr::from(2u64),
        ],
        &[Fr::from(30u64)],
        vec![],
        vec![],
        vec![],
    );
    ok.check(&ir_source)
        .expect("in-bounds dynamic VectorRef must pass");

    // Out-of-bounds index 3 claiming v[0] = 10 MUST fail!
    let bad_oob = build_preimage(
        vec![
            Fr::from(1u64),
            Fr::from(10u64),
            Fr::from(20u64),
            Fr::from(30u64),
            Fr::from(3u64),
        ],
        &[Fr::from(10u64)],
        vec![],
        vec![],
        vec![],
    );
    assert!(
        bad_oob.check(&ir_source).is_err(),
        "OOB dynamic VectorRef (idx = 3 on len 3) must fail check"
    );

    // Untaken branch (flag = 0) with OOB index 99 MUST pass!
    let untaken = build_preimage(
        vec![
            Fr::from(0u64),
            Fr::from(10u64),
            Fr::from(20u64),
            Fr::from(30u64),
            Fr::from(99u64),
        ],
        &[Fr::from(0u64)],
        vec![],
        vec![],
        vec![],
    );
    untaken
        .check(&ir_source)
        .expect("untaken branch OOB VectorRef must remain satisfiable");
}

#[test]
fn cast_to_field_bytes32_rejects_non_canonical_value() {
    let mut ir = MoonIr::new("0.36.1", "0.28.0", "0.14.0");
    let b32_ty = TypeDescriptor::Bytes { length: 32 };
    ir.add_circuit(CircuitBody {
        name: "b2f".to_owned(),
        internal_name: "_b2f".to_owned(),
        internal_uniq: None,
        exported: true,
        pure: true,
        proof: true,
        arguments: vec![Argument {
            name: "b".to_owned(),
            arg_type: b32_ty.clone(),
        }],
        result_type: TypeDescriptor::Field,
        body: Statement::Expr {
            value: Expression::CastToField {
                field_type: FieldType::Field,
                from: b32_ty,
                value: Box::new(Expression::Var {
                    name: "b".to_owned(),
                }),
            },
        },
    });

    let ir_source = compile_circuit_to_ir_source(&ir, "b2f").expect("compile b2f");

    // Canonical 32-byte LE value 42 < r passes.
    let canon_bytes = U256::from(42u64).to_le_bytes();
    let good = build_preimage(
        bytes_to_fab_frs(&canon_bytes),
        &[Fr::from(42u64)],
        vec![],
        vec![],
        vec![],
    );
    good.check(&ir_source)
        .expect("canonical Bytes<32> -> Field must pass");

    // Non-canonical r + 5 (reduces to 5 mod r) MUST fail check!
    let non_canon_bytes = (TEST_FR_MODULUS + U256::from(5u64)).to_le_bytes();
    let bad = build_preimage(
        bytes_to_fab_frs(&non_canon_bytes),
        &[Fr::from(5u64)],
        vec![],
        vec![],
        vec![],
    );
    assert!(
        bad.check(&ir_source).is_err(),
        "non-canonical Bytes<32> >= Fr::MODULUS must fail CastToField check"
    );
}

#[test]
fn downcast_unsigned_rejects_bound_requiring_ge_255_bits() {
    let too_wide = IntLit(ethnum::I256::from_le_bytes(
        ((U256::ONE << 255u32) - U256::ONE).to_le_bytes(),
    ));
    let negative = IntLit::from_i128(-1);
    for bound in [too_wide, negative] {
        let mut ir = MoonIr::new("0.36.1", "0.28.0", "0.14.0");
        ir.add_circuit(CircuitBody {
            name: "dc".to_owned(),
            internal_name: "_dc".to_owned(),
            internal_uniq: None,
            exported: true,
            pure: true,
            proof: true,
            arguments: vec![Argument {
                name: "x".to_owned(),
                arg_type: TypeDescriptor::Field,
            }],
            result_type: TypeDescriptor::Field,
            body: Statement::Expr {
                value: Expression::DowncastUnsigned {
                    from_bits: None,
                    to_bits: bound,
                    value: Box::new(Expression::Var {
                        name: "x".to_owned(),
                    }),
                },
            },
        });
        let err = compile_circuit_to_zkir_json(&ir, "dc").unwrap_err();
        assert!(
            matches!(err, CompileError::InvalidIr(_)),
            "expected InvalidIr for DowncastUnsigned to_bits={bound}, got {err:?}"
        );
    }
}

#[test]
fn downcast_unsigned_maxval_uint16_uint32_uint64_and_bounded() {
    let cases: &[(&str, u128, u128)] = &[
        ("u8", u128::from(u8::MAX), u128::from(u64::MAX)),
        ("u16", u128::from(u16::MAX), u128::from(u64::MAX)),
        ("u32", u128::from(u32::MAX), u128::from(u64::MAX)),
        ("u64", u128::from(u64::MAX), u128::MAX),
        ("bounded_100", 100, u128::from(u64::MAX)),
    ];

    for &(label, maxval, from_max) in cases {
        let mut ir = MoonIr::new("0.36.1", "0.28.0", "0.14.0");
        let ret_ty = TypeDescriptor::Uint {
            maxval: IntLit::from_u128(maxval),
            alignment_bytes: None,
        };
        ir.add_circuit(CircuitBody {
            name: label.to_owned(),
            internal_name: format!("_{label}"),
            internal_uniq: None,
            exported: true,
            pure: true,
            proof: true,
            arguments: vec![Argument {
                name: "x".to_owned(),
                arg_type: TypeDescriptor::Uint {
                    maxval: IntLit::from_u128(from_max),
                    alignment_bytes: None,
                },
            }],
            result_type: ret_ty,
            body: Statement::Expr {
                value: Expression::DowncastUnsigned {
                    from_bits: Some(IntLit::from_u128(from_max)),
                    to_bits: IntLit::from_u128(maxval),
                    value: Box::new(Expression::Var {
                        name: "x".to_owned(),
                    }),
                },
            },
        });

        let ir_source = compile_circuit_to_ir_source(&ir, label)
            .unwrap_or_else(|e| panic!("compile {label} (maxval={maxval}) failed: {e}"));

        // Exact upper bound passes.
        let at_max = Fr::from(maxval);
        let ok = build_preimage(vec![at_max], &[at_max], vec![], vec![], vec![]);
        ok.check(&ir_source)
            .unwrap_or_else(|e| panic!("{label}: maxval={maxval} should pass ZKIR check: {e:?}"));

        // maxval + 1 fails ZKIR range check.
        let over = Fr::from(maxval + 1);
        let bad = build_preimage(vec![over], &[over], vec![], vec![], vec![]);
        assert!(
            bad.check(&ir_source).is_err(),
            "{label}: maxval+1 ({}) must fail ZKIR range check",
            maxval + 1
        );
    }
}

#[test]
fn statement_if_rejects_branch_slot_mismatch() {
    let mut ir = MoonIr::new("0.36.1", "0.28.0", "0.14.0");
    ir.add_circuit(CircuitBody {
        name: "if_mismatch".to_owned(),
        internal_name: "_if_mismatch".to_owned(),
        internal_uniq: None,
        exported: true,
        pure: true,
        proof: true,
        arguments: vec![
            Argument {
                name: "c".to_owned(),
                arg_type: TypeDescriptor::Boolean,
            },
            Argument {
                name: "a".to_owned(),
                arg_type: uint_ty(100),
            },
            Argument {
                name: "b".to_owned(),
                arg_type: TypeDescriptor::Bytes { length: 32 },
            },
        ],
        result_type: TypeDescriptor::Tuple { types: vec![] },
        body: Statement::If {
            cond: Expression::Var {
                name: "c".to_owned(),
            },
            then: Box::new(Statement::Expr {
                value: Expression::Var {
                    name: "a".to_owned(),
                },
            }),
            r#else: Some(Box::new(Statement::Expr {
                value: Expression::Var {
                    name: "b".to_owned(),
                },
            })),
        },
    });
    let err = compile_circuit_to_zkir_json(&ir, "if_mismatch").unwrap_err();
    assert!(
        matches!(err, CompileError::InvalidIr(_)),
        "expected InvalidIr for Statement::If slot mismatch, got {err:?}"
    );
}

#[test]
fn unbounded_field_comparison_requires_explicit_bits_or_uint() {
    let mut ir = MoonIr::new("0.36.1", "0.28.0", "0.14.0");
    ir.add_circuit(CircuitBody {
        name: "cmp_field".to_owned(),
        internal_name: "_cmp_field".to_owned(),
        internal_uniq: None,
        exported: true,
        pure: true,
        proof: true,
        arguments: vec![
            Argument {
                name: "a".to_owned(),
                arg_type: TypeDescriptor::Field,
            },
            Argument {
                name: "b".to_owned(),
                arg_type: TypeDescriptor::Field,
            },
        ],
        result_type: TypeDescriptor::Boolean,
        body: Statement::Expr {
            value: Expression::Binop {
                op: "<".to_owned(),
                bits: None,
                of_type: None,
                left: Box::new(Expression::Var {
                    name: "a".to_owned(),
                }),
                right: Box::new(Expression::Var {
                    name: "b".to_owned(),
                }),
            },
        },
    });
    let err = compile_circuit_to_zkir_json(&ir, "cmp_field").unwrap_err();
    assert!(
        matches!(err, CompileError::TypeError(_)),
        "expected TypeError for unbounded Field comparison, got {err:?}"
    );
}

#[test]
fn tuple_rejects_expected_type_slot_mismatch() {
    let mut ir = MoonIr::new("0.36.1", "0.28.0", "0.14.0");
    let u64_ty = uint_ty(u128::from(u64::MAX));
    ir.add_circuit(CircuitBody {
        name: "bad_tuple".to_owned(),
        internal_name: "_bad_tuple".to_owned(),
        internal_uniq: None,
        exported: true,
        pure: true,
        proof: true,
        arguments: vec![],
        result_type: TypeDescriptor::Tuple {
            types: vec![u64_ty.clone(), u64_ty.clone(), u64_ty],
        },
        body: Statement::Expr {
            value: Expression::Tuple {
                items: vec![
                    TupleItem {
                        kind: "single".to_owned(),
                        length: None,
                        value: Expression::Literal {
                            value: RuntimeValue::Int(1),
                        },
                    },
                    TupleItem {
                        kind: "single".to_owned(),
                        length: None,
                        value: Expression::Literal {
                            value: RuntimeValue::Int(2),
                        },
                    },
                ],
            },
        },
    });
    let err = compile_circuit_to_zkir_json(&ir, "bad_tuple").unwrap_err();
    assert!(
        matches!(err, CompileError::TypeError(_)),
        "expected TypeError for tuple expected-type slot mismatch, got {err:?}"
    );
}

fn build_ed25519_check_ir() -> MoonIr {
    let mut ir = MoonIr::new("0.36.1", "0.28.0", "0.14.0");
    let b32_ty = TypeDescriptor::Bytes { length: 32 };
    let b64_ty = TypeDescriptor::Bytes { length: 64 };
    ir.add_circuit(CircuitBody {
        name: "ed_check".to_owned(),
        internal_name: "_ed_check".to_owned(),
        internal_uniq: None,
        exported: true,
        pure: true,
        proof: true,
        arguments: vec![
            Argument {
                name: "flag".to_owned(),
                arg_type: TypeDescriptor::Boolean,
            },
            Argument {
                name: "msg".to_owned(),
                arg_type: b32_ty.clone(),
            },
            Argument {
                name: "sig".to_owned(),
                arg_type: b64_ty,
            },
            Argument {
                name: "pk".to_owned(),
                arg_type: b32_ty,
            },
        ],
        result_type: TypeDescriptor::Boolean,
        body: Statement::Expr {
            value: Expression::If {
                cond: Box::new(Expression::Var {
                    name: "flag".to_owned(),
                }),
                then: Box::new(Expression::Call {
                    function: "ed25519Verify".to_owned(),
                    function_uniq: None,
                    arguments: vec![
                        Expression::Var {
                            name: "msg".to_owned(),
                        },
                        Expression::Var {
                            name: "sig".to_owned(),
                        },
                        Expression::Var {
                            name: "pk".to_owned(),
                        },
                    ],
                    span: None,
                }),
                r#else: Box::new(Expression::Literal {
                    value: RuntimeValue::Bool(false),
                }),
            },
        },
    });
    ir
}

#[test]
fn ed25519_verify_guards_untaken_branch_and_rejects_non_canonical_scalar() {
    let ir = build_ed25519_check_ir();
    let ir_source = compile_circuit_to_ir_source(&ir, "ed_check").expect("compile ed_check");

    // Untaken branch (flag = 0) with all-zero invalid Ed25519 pk/R bytes MUST remain satisfiable!
    let mut untaken_inputs = vec![Fr::from(0u64)];
    untaken_inputs.extend(bytes_to_fab_frs(&[0u8; 32]));
    untaken_inputs.extend(bytes_to_fab_frs(&[0u8; 64]));
    untaken_inputs.extend(bytes_to_fab_frs(&[0u8; 32]));
    let untaken = build_preimage(untaken_inputs, &[Fr::from(0u64)], vec![], vec![], vec![]);
    untaken
        .check(&ir_source)
        .expect("untaken ed25519Verify branch with zero bytes must pass satisfiability");

    // Construct a real valid Ed25519 signature using generator B (sk = 1, A = B, nonce r = 2, R = 2*B).
    let gen_bytes: [u8; 32] = [
        0x58, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66,
        0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66,
        0x66, 0x66,
    ];
    let b_pt = from_bytes_offcircuit(&IrType::Curve25519Point, &gen_bytes).unwrap();
    let r_scalar_val =
        from_bytes_offcircuit(&IrType::Curve25519Scalar, &U256::from(2u64).to_le_bytes()).unwrap();
    let r_pt = ec_mul_offcircuit(&b_pt, &r_scalar_val).unwrap();
    let IrValue::Bytes(r_bytes) = to_bytes_offcircuit(&r_pt).unwrap() else {
        panic!("expected bytes");
    };
    let msg = [0x42u8; 32];
    let mut h = Sha512::new();
    h.update(&r_bytes);
    h.update(gen_bytes);
    h.update(msg);
    let digest: [u8; 64] = h.finalize().into();
    let k_val = from_bytes_offcircuit(&IrType::Curve25519Scalar, &digest).unwrap();
    let IrValue::Bytes(k_le_vec) = to_bytes_offcircuit(&k_val).unwrap() else {
        panic!("expected bytes");
    };
    let k_u256 = U256::from_le_bytes(k_le_vec.try_into().unwrap());
    let s_u256 = (U256::from(2u64) + k_u256) % CURVE25519_SCALAR_MODULUS;

    // Canonical signature passes with output = 1 (true).
    let mut sig_valid = [0u8; 64];
    sig_valid[..32].copy_from_slice(&r_bytes);
    sig_valid[32..].copy_from_slice(&s_u256.to_le_bytes());
    let mut valid_inputs = vec![Fr::from(1u64)];
    valid_inputs.extend(bytes_to_fab_frs(&msg));
    valid_inputs.extend(bytes_to_fab_frs(&sig_valid));
    valid_inputs.extend(bytes_to_fab_frs(&gen_bytes));
    let valid_pre = build_preimage(valid_inputs, &[Fr::from(1u64)], vec![], vec![], vec![]);
    valid_pre
        .check(&ir_source)
        .expect("canonical Ed25519 signature must verify as true");

    // Non-canonical malleated scalar s + L (< 2^256) MUST return false (0)!
    let s_malleated = s_u256 + CURVE25519_SCALAR_MODULUS;
    let mut sig_malleated = [0u8; 64];
    sig_malleated[..32].copy_from_slice(&r_bytes);
    sig_malleated[32..].copy_from_slice(&s_malleated.to_le_bytes());
    let mut mal_inputs = vec![Fr::from(1u64)];
    mal_inputs.extend(bytes_to_fab_frs(&msg));
    mal_inputs.extend(bytes_to_fab_frs(&sig_malleated));
    mal_inputs.extend(bytes_to_fab_frs(&gen_bytes));
    let mal_pre = build_preimage(mal_inputs, &[Fr::from(0u64)], vec![], vec![], vec![]);
    mal_pre
        .check(&ir_source)
        .expect("non-canonical Ed25519 scalar s + L must verify as false");
}

fn build_p256_ecdsa_ir() -> MoonIr {
    let mut ir = MoonIr::new("0.36.1", "0.28.0", "0.14.0");
    let b32_ty = TypeDescriptor::Bytes { length: 32 };
    let sig_struct = TypeDescriptor::Struct {
        name: "EcdsaSig".to_owned(),
        elements: vec![
            StructField {
                name: "r".to_owned(),
                field_type: b32_ty.clone(),
            },
            StructField {
                name: "s".to_owned(),
                field_type: b32_ty.clone(),
            },
        ],
    };

    ir.add_circuit(CircuitBody {
        name: "p256_verify".to_owned(),
        internal_name: "_p256_verify".to_owned(),
        internal_uniq: None,
        exported: true,
        pure: true,
        proof: true,
        arguments: vec![
            Argument {
                name: "msg_hash".to_owned(),
                arg_type: b32_ty,
            },
            Argument {
                name: "sig".to_owned(),
                arg_type: sig_struct,
            },
            Argument {
                name: "pk".to_owned(),
                arg_type: TypeDescriptor::Secp256r1Point,
            },
        ],
        result_type: TypeDescriptor::Boolean,
        body: Statement::Expr {
            value: Expression::Call {
                function: "secp256r1EcdsaVerify".to_owned(),
                function_uniq: None,
                arguments: vec![
                    Expression::Var {
                        name: "msg_hash".to_owned(),
                    },
                    Expression::Var {
                        name: "sig".to_owned(),
                    },
                    Expression::Var {
                        name: "pk".to_owned(),
                    },
                ],
                span: None,
            },
        },
    });
    ir
}

#[test]
fn secp256r1_ecdsa_rejects_identity_point_and_non_canonical_scalars() {
    let ir = build_p256_ecdsa_ir();
    let ir_source = compile_circuit_to_ir_source(&ir, "p256_verify").expect("compile p256_verify");

    // P-256 generator G as encoded ZKIR input slots.
    let abscissa_be =
        hex::decode("6b17d1f2e12c4247f8bce6e563a440f277037d812deb33a0f4a13945d898c296").unwrap();
    let ordinate_be =
        hex::decode("4fe342e2fe1a7f9b8ee7eb4a7c0f9e162bce33576b315ececbb6406837bf51f5").unwrap();
    let mut x_coord_le = abscissa_be.clone();
    x_coord_le.reverse();
    let mut y_coord_le = ordinate_be;
    y_coord_le.reverse();
    let base_x = from_bytes_offcircuit(&IrType::Secp256r1Base, &x_coord_le).unwrap();
    let base_y = from_bytes_offcircuit(&IrType::Secp256r1Base, &y_coord_le).unwrap();
    let g_pt = from_coordinates_offcircuit(&base_x, &base_y).unwrap();
    let g_frs: Vec<Fr> = encode_offcircuit(&g_pt)
        .into_iter()
        .map(|v| match v {
            IrValue::Native(fr) => fr,
            other => panic!("expected Native, got {other:?}"),
        })
        .collect();

    // Case 1: Identity point case: pk = G, z = 1, r = n - 1 (-1 mod n), s = 1
    // -> u1 = 1, u2 = -1 -> pt = 1*G + (-1)*G = O (identity!).
    // Circuit MUST remain satisfiable and return false (0)!
    let mut z_be = [0u8; 32];
    z_be[31] = 1;
    let r_neg1_be = (SECP256R1_SCALAR_MODULUS - U256::ONE).to_be_bytes();
    let mut s_one_be = [0u8; 32];
    s_one_be[31] = 1;

    let mut id_inputs = Vec::new();
    id_inputs.extend(bytes_to_fab_frs(&z_be));
    id_inputs.extend(bytes_to_fab_frs(&r_neg1_be));
    id_inputs.extend(bytes_to_fab_frs(&s_one_be));
    id_inputs.extend_from_slice(&g_frs);
    let id_pre = build_preimage(id_inputs, &[Fr::from(0u64)], vec![], vec![], vec![]);
    id_pre
        .check(&ir_source)
        .expect("ECDSA pt == identity must be satisfiable and return false");

    // Case 2: Valid signature with pk = G (sk = 1), k = 1 -> R = G, r = gx mod n,
    // z = (1 - r) mod n, s = 1 -> u1 = 1 - r, u2 = r -> pt = G -> x == r!
    let gx_u256 = U256::from_be_bytes(abscissa_be.try_into().unwrap());
    let r_valid_u256 = gx_u256 % SECP256R1_SCALAR_MODULUS;
    let z_valid_u256 =
        (SECP256R1_SCALAR_MODULUS + U256::ONE - r_valid_u256) % SECP256R1_SCALAR_MODULUS;
    let s_valid_u256 = U256::ONE;

    let mut valid_inputs = Vec::new();
    valid_inputs.extend(bytes_to_fab_frs(&z_valid_u256.to_be_bytes()));
    valid_inputs.extend(bytes_to_fab_frs(&r_valid_u256.to_be_bytes()));
    valid_inputs.extend(bytes_to_fab_frs(&s_valid_u256.to_be_bytes()));
    valid_inputs.extend_from_slice(&g_frs);
    let valid_pre = build_preimage(valid_inputs, &[Fr::from(1u64)], vec![], vec![], vec![]);
    valid_pre
        .check(&ir_source)
        .expect("canonical P-256 ECDSA signature must verify as true");

    // Non-canonical s = n + 1 (reduces to 1 mod n) MUST verify as false (0)!
    let s_non_canon_u256 = SECP256R1_SCALAR_MODULUS + U256::ONE;
    let mut non_canon_inputs = Vec::new();
    non_canon_inputs.extend(bytes_to_fab_frs(&z_valid_u256.to_be_bytes()));
    non_canon_inputs.extend(bytes_to_fab_frs(&r_valid_u256.to_be_bytes()));
    non_canon_inputs.extend(bytes_to_fab_frs(&s_non_canon_u256.to_be_bytes()));
    non_canon_inputs.extend_from_slice(&g_frs);
    let non_canon_pre = build_preimage(non_canon_inputs, &[Fr::from(0u64)], vec![], vec![], vec![]);
    non_canon_pre
        .check(&ir_source)
        .expect("non-canonical P-256 ECDSA scalar s = n + 1 must verify as false");
}

#[tokio::test]
#[allow(clippy::too_many_lines)]
async fn own_public_key_witness_native_compiles_and_passes_ir_source_check_with_runtime() {
    use std::sync::Arc;

    use moonproof_ledger::base_crypto::time::Timestamp;
    use moonproof_simulator::CircuitSimulator;
    use moonproof_vm::{CoinPublicKey, MoonVm, NoWitnesses};

    let b32_ty = TypeDescriptor::Bytes { length: 32 };
    let zswap_pk_ty = TypeDescriptor::Struct {
        name: "ZswapCoinPublicKey".to_owned(),
        elements: vec![StructField {
            name: "bytes".to_owned(),
            field_type: b32_ty.clone(),
        }],
    };

    let mut ir = MoonIr::new("0.36.1", "0.28.0", "0.14.0");
    let mut own_pk_native = Native::new_intrinsic(
        "ownPublicKey",
        "ownPublicKey",
        "witness",
        vec![],
        zswap_pk_ty.clone(),
    );
    own_pk_native.internal_uniq = Some(1);
    ir.add_native(own_pk_native);

    // Unconditional `ownPublicKey()` returning ZswapCoinPublicKey.
    ir.add_circuit(CircuitBody {
        name: "who_am_i".to_owned(),
        internal_name: "_who_am_i".to_owned(),
        internal_uniq: Some(10),
        exported: true,
        pure: false,
        proof: true,
        arguments: vec![],
        result_type: zswap_pk_ty.clone(),
        body: Statement::Expr {
            value: Expression::Call {
                function: "ownPublicKey".to_owned(),
                function_uniq: Some(1),
                arguments: vec![],
                span: None,
            },
        },
    });

    // Guarded `ownPublicKey()` inside an `if` branch, returning Bytes<32>.
    ir.add_circuit(CircuitBody {
        name: "guarded_caller".to_owned(),
        internal_name: "_guarded_caller".to_owned(),
        internal_uniq: Some(11),
        exported: true,
        pure: false,
        proof: true,
        arguments: vec![Argument {
            name: "flag".to_owned(),
            arg_type: TypeDescriptor::Boolean,
        }],
        result_type: b32_ty.clone(),
        body: Statement::Expr {
            value: Expression::If {
                cond: Box::new(Expression::Var {
                    name: "flag".to_owned(),
                }),
                then: Box::new(Expression::EltRef {
                    value: Box::new(Expression::Call {
                        function: "ownPublicKey".to_owned(),
                        function_uniq: Some(1),
                        arguments: vec![],
                        span: None,
                    }),
                    field: "bytes".to_owned(),
                    index: IntLit::from_u128(0),
                }),
                r#else: Box::new(Expression::Default { of_type: b32_ty }),
            },
        },
    });
    ir.constructor.register_operations = vec!["who_am_i".to_owned(), "guarded_caller".to_owned()];

    let who_json = compile_circuit_to_zkir_json(&ir, "who_am_i").expect("compile who_am_i JSON");
    let instrs = who_json["instructions"]
        .as_array()
        .expect("instructions array");
    let priv_inputs: Vec<_> = instrs
        .iter()
        .filter(|i| i["op"] == "private_input")
        .collect();
    assert_eq!(
        priv_inputs.len(),
        2,
        "ZswapCoinPublicKey (Bytes<32>) must emit 2 private_input instructions"
    );

    let who_ir = compile_circuit_to_ir_source(&ir, "who_am_i").expect("compile who_am_i IrSource");
    let guarded_ir =
        compile_circuit_to_ir_source(&ir, "guarded_caller").expect("compile guarded_caller");

    let mut caller_bytes = [0u8; 32];
    for (i, b) in caller_bytes.iter_mut().enumerate() {
        let idx = u8::try_from(i).expect("32 fits in u8");
        *b = idx.wrapping_mul(7).wrapping_add(1);
    }
    // Set non-zero MSB so both the 8-bit high chunk and 248-bit low chunk are exercised.
    caller_bytes[31] = 0xFE;
    let caller_pk = CoinPublicKey(caller_bytes);

    let exec = Arc::new(MoonVm::new(Arc::new(ir), Arc::new(NoWitnesses)));
    let mut sim = CircuitSimulator::deploy_as(
        exec,
        RuntimeValue::Array(vec![]),
        caller_pk,
        RuntimeValue::Null,
        Timestamp::from_secs(0),
    )
    .await
    .expect("deploy contract");

    let to_preimage = |res: &moonproof_vm::ExecuteCircuitResult| {
        let mut inputs = Vec::new();
        ValueReprAlignedValue(res.input.clone()).field_repr(&mut inputs);
        let mut outputs = Vec::new();
        ValueReprAlignedValue(res.output.clone()).field_repr(&mut outputs);
        let mut private_transcript = Vec::new();
        for obs in &res.private_transcript_outputs {
            ValueReprAlignedValue(obs.clone()).field_repr(&mut private_transcript);
        }
        build_preimage(inputs, &outputs, private_transcript, vec![], vec![])
    };

    // 1. Unconditional ownPublicKey: MoonVm transcript passes live IrSource::check.
    let who_res = sim
        .call("who_am_i", RuntimeValue::Array(vec![]))
        .await
        .expect("execute who_am_i");
    let mut who_pre = to_preimage(&who_res);
    assert_eq!(who_pre.private_transcript.len(), 2);
    who_pre
        .check(&who_ir)
        .expect("ownPublicKey preimage from MoonVm must pass IrSource::check");

    // Tampering private_transcript must fail IrSource::check.
    who_pre.private_transcript[0] = who_pre.private_transcript[0] + Fr::from(1u64);
    assert!(
        who_pre.check(&who_ir).is_err(),
        "tampered ownPublicKey private_transcript must fail IrSource::check"
    );

    // 2. Guarded ownPublicKey (taken branch: flag = true -> 2 private transcript atoms).
    let taken_res = sim
        .call("guarded_caller", RuntimeValue::Bool(true))
        .await
        .expect("execute guarded_caller(true)");
    let taken_pre = to_preimage(&taken_res);
    assert_eq!(taken_pre.private_transcript.len(), 2);
    taken_pre
        .check(&guarded_ir)
        .expect("guarded ownPublicKey (taken branch) must pass IrSource::check");

    // 3. Guarded ownPublicKey (untaken branch: flag = false -> 0 private transcript atoms).
    let untaken_res = sim
        .call("guarded_caller", RuntimeValue::Bool(false))
        .await
        .expect("execute guarded_caller(false)");
    let untaken_pre = to_preimage(&untaken_res);
    assert_eq!(untaken_pre.private_transcript.len(), 0);
    untaken_pre
        .check(&guarded_ir)
        .expect("guarded ownPublicKey (untaken branch) must pass IrSource::check");
}

#[test]
fn unit_returning_witness_native_emits_no_private_inputs() {
    let mut ir = MoonIr::new("0.36.1", "0.28.0", "0.14.0");
    let unit_ty = TypeDescriptor::Tuple { types: vec![] };
    ir.add_native(Native::new_intrinsic(
        "createZswapOutput",
        "createZswapOutput",
        "witness",
        vec![Argument {
            name: "x".to_owned(),
            arg_type: TypeDescriptor::Field,
        }],
        unit_ty.clone(),
    ));
    ir.add_circuit(CircuitBody {
        name: "emit_out".to_owned(),
        internal_name: "_emit_out".to_owned(),
        internal_uniq: None,
        exported: true,
        pure: false,
        proof: true,
        arguments: vec![Argument {
            name: "x".to_owned(),
            arg_type: TypeDescriptor::Field,
        }],
        result_type: unit_ty,
        body: Statement::Expr {
            value: Expression::Call {
                function: "createZswapOutput".to_owned(),
                function_uniq: None,
                arguments: vec![Expression::Var {
                    name: "x".to_owned(),
                }],
                span: None,
            },
        },
    });

    let zkir_json = compile_circuit_to_zkir_json(&ir, "emit_out").expect("compile emit_out");
    let priv_count = zkir_json["instructions"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|i| i["op"] == "private_input")
        .count();
    assert_eq!(priv_count, 0);

    let ir_source = compile_circuit_to_ir_source(&ir, "emit_out").expect("IrSource");
    let pre = build_preimage(vec![Fr::from(5u64)], &[], vec![], vec![], vec![]);
    pre.check(&ir_source)
        .expect("unit witness native circuit must pass IrSource::check");
}

#[tokio::test]
#[allow(clippy::too_many_lines)]
async fn adder_caller_cross_contract_compiles_and_passes_live_ir_source_check() {
    use std::collections::HashMap;
    use std::path::PathBuf;
    use std::sync::Arc;

    use moonproof_ledger::base_crypto::hash::HashOutput;
    use moonproof_ledger::base_crypto::time::Timestamp;
    use moonproof_ledger::coin_structure::contract::ContractAddress;
    use moonproof_ledger::ledger::structure::INITIAL_PARAMETERS;
    use moonproof_ledger::onchain_runtime::result_mode::ResultModeGather;
    use moonproof_ledger::onchain_runtime::state::ContractState;
    use moonproof_ledger::transient_crypto::proofs::Zkir;
    use moonproof_vm::executable::{CircuitCallContext, ConstructorContext};
    use moonproof_vm::types::{CoinPublicKey, VerifierKey};
    use moonproof_vm::{
        CallTreeOutcome, CalleeContract, CompactZswapLocalState, CrossContractSession, MoonVm,
        NoWitnesses,
    };
    use rand::SeedableRng;
    use rand::rngs::StdRng;

    let fixture = |name: &str| -> PathBuf {
        let mut p = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        p.pop();
        p.push("test-fixtures/contracts");
        p.push(name);
        p
    };

    let verifier_keys = |name: &str| -> HashMap<String, VerifierKey> {
        std::fs::read_dir(fixture(name).join("keys"))
            .unwrap()
            .filter_map(|entry| {
                let path = entry.unwrap().path();
                let circuit = path
                    .file_name()?
                    .to_str()?
                    .strip_suffix(".verifier")?
                    .to_owned();
                Some((circuit, VerifierKey::new(std::fs::read(&path).unwrap())))
            })
            .collect()
    };

    let load_exec = |name: &str| -> MoonVm<NoWitnesses> {
        MoonVm::from_path(fixture(name).join("contract.mpir"), Arc::new(NoWitnesses))
            .unwrap()
            .with_verifier_keys(verifier_keys(name))
    };

    let adder_exec = load_exec("adder");
    let caller_exec = load_exec("adder_caller");

    // 1. Compile both `adder` and `adder_caller` directly to ZKIR v3.2.
    let adder_compiled = compile_contract_to_zkir(adder_exec.ir()).expect("compile adder");
    let caller_compiled = compile_contract_to_zkir(caller_exec.ir()).expect("compile adder_caller");
    assert!(caller_compiled.contains_key("add"));
    assert!(caller_compiled.contains_key("addVia"));
    assert!(caller_compiled.contains_key("addTwice"));

    // Verify `add`'s entry-point hash immediates match the reference `adder_caller/zkir/add.zkir`.
    let add_zkir_str = caller_compiled["add"].zkir_json.to_string();
    assert!(
        add_zkir_str.contains("\"0x09\"")
            && add_zkir_str
                .contains("\"0x825fb739fa394b48682db8f0add427f5dc4519e7fcd055651170aa35458d69\""),
        "expected EntryPointBuf(\"add\").ep_hash() limbs in compiled ZKIR: {add_zkir_str}"
    );

    let mk_addr = |byte: u8| ContractAddress(HashOutput([byte; 32]));
    let addr_val = |addr: ContractAddress| {
        let mut obj = BTreeMap::new();
        obj.insert("bytes".to_owned(), RuntimeValue::Bytes(addr.0.0.to_vec()));
        RuntimeValue::Object(obj)
    };

    let deploy = |exec: &MoonVm<NoWitnesses>, args: RuntimeValue| {
        let exec_ir = Arc::new(exec.ir().clone());
        let vks = verifier_keys(if exec_ir.circuits.iter().any(|c| c.name == "addVia") {
            "adder_caller"
        } else {
            "adder"
        });
        async move {
            MoonVm::new(exec_ir, Arc::new(NoWitnesses))
                .with_verifier_keys(vks)
                .initialize(
                    ConstructorContext {
                        initial_private_state: RuntimeValue::Null,
                        initial_zswap_local_state: CompactZswapLocalState::empty(CoinPublicKey(
                            [0; 32],
                        )),
                        coin_public_key: CoinPublicKey([0; 32]),
                        signing_key: moonproof_ledger::signatures::schnorr_signing_key(&[0x42; 32])
                            .unwrap(),
                        time: None,
                    },
                    args,
                )
                .await
                .unwrap()
                .initial_contract_state
        }
    };

    let addr_adder = mk_addr(0xad);
    let addr_caller = mk_addr(0xca);
    let addr_relay = mk_addr(0x2e);

    let adder_state = deploy(&adder_exec, RuntimeValue::Null).await;
    let caller_state = deploy(&caller_exec, addr_val(addr_adder)).await;
    let relay_state = deploy(&caller_exec, addr_val(addr_adder)).await;

    let mut deployed: HashMap<ContractAddress, (&str, ContractState<InMemoryDB>)> = HashMap::new();
    deployed.insert(addr_adder, ("adder", adder_state));
    deployed.insert(addr_caller, ("adder_caller", caller_state.clone()));
    deployed.insert(addr_relay, ("adder_caller", relay_state));

    let make_ctx =
        |address: ContractAddress, state: ContractState<InMemoryDB>| CircuitCallContext {
            contract_address: address,
            contract_state: state,
            private_state: RuntimeValue::Null,
            ledger_parameters: INITIAL_PARAMETERS.clone(),
            coin_public_key: CoinPublicKey([0; 32]),
            tblock: Timestamp::from_secs(0),
        };

    let build_transcript_preimage =
        |input: &AlignedValue,
         output: &AlignedValue,
         private_outputs: &[AlignedValue],
         public_transcript: &[Op<ResultModeGather, InMemoryDB>],
         popeq_reads: &[AlignedValue],
         comm_rand: Fr,
         entry_point: &'static str| {
            let mut inputs = Vec::new();
            ValueReprAlignedValue(input.clone()).field_repr(&mut inputs);
            let mut outputs = Vec::new();
            ValueReprAlignedValue(output.clone()).field_repr(&mut outputs);
            let mut private_transcript = Vec::new();
            for obs in private_outputs {
                ValueReprAlignedValue(obs.clone()).field_repr(&mut private_transcript);
            }
            let mut verify_ops: Vec<Op<ResultModeVerify, InMemoryDB>> = Vec::new();
            let mut read_iter = popeq_reads.iter();
            let mut public_transcript_outputs = Vec::new();
            for op in public_transcript {
                match op {
                    Op::Idx { path, .. } if path.is_empty() => {}
                    Op::Ins { n: 0, .. } => {}
                    Op::Popeq { cached, .. } => {
                        let read_val = read_iter.next().expect("popeq read result").clone();
                        ValueReprAlignedValue(read_val.clone())
                            .field_repr(&mut public_transcript_outputs);
                        verify_ops.push(Op::Popeq {
                            cached: *cached,
                            result: read_val,
                        });
                    }
                    other => {
                        verify_ops.push(other.clone().translate(|()| unreachable!("non-popeq op")));
                    }
                }
            }
            assert!(read_iter.next().is_none(), "all popeq reads consumed");
            let mut public_transcript_inputs = Vec::new();
            for op in &verify_ops {
                op.field_repr(&mut public_transcript_inputs);
            }
            let mut comm_elems = inputs.clone();
            comm_elems.extend_from_slice(&outputs);
            let comm = transient_commit(&comm_elems[..], comm_rand);
            let preimage = ProofPreimage {
                inputs,
                private_transcript,
                public_transcript_inputs,
                public_transcript_outputs,
                binding_input: Fr::from(999u64),
                communications_commitment: Some((comm, comm_rand)),
                key_location: KeyLocation(Cow::Borrowed(entry_point)),
            };
            (preimage, verify_ops.len())
        };

    // Helper: run a call tree to completion against `deployed`.
    let run_tree = |circuit: &'static str, args: RuntimeValue| {
        let caller_exec_ref = &caller_exec;
        let deployed_ref = &deployed;
        let ctx = make_ctx(addr_caller, caller_state.clone());
        async move {
            let mut session = CrossContractSession::new();
            let mut rng = StdRng::seed_from_u64(7);
            loop {
                match caller_exec_ref
                    .execute_call_tree(&mut rng, circuit, ctx.clone(), args.clone(), &mut session)
                    .await
                    .unwrap()
                {
                    CallTreeOutcome::Executed(res) => return *res,
                    CallTreeOutcome::CalleeRequired(addr) => {
                        let (name, state) = deployed_ref.get(&addr).expect("deployed callee");
                        let callee_ir = Arc::new(load_exec(name).ir().clone());
                        session.bind_callee(
                            addr,
                            CalleeContract {
                                ir: callee_ir,
                                state: state.clone(),
                                verifier_keys: verifier_keys(name),
                            },
                        );
                    }
                }
            }
        }
    };

    // 2. Single cross-contract call `adder_caller::add(5)` -> live IrSource::check on caller & callee!
    let add_tree = run_tree("add", RuntimeValue::Int(5)).await;
    assert_eq!(add_tree.callees.len(), 1);
    let (mut add_pre, add_ops) = build_transcript_preimage(
        &add_tree.root.input,
        &add_tree.root.output,
        &add_tree.root.private_transcript_outputs,
        &add_tree.root.public_transcript,
        &add_tree.root.popeq_read_results,
        Fr::from(111u64),
        "add",
    );
    let add_skips = caller_compiled["add"]
        .ir_source
        .check(&add_pre)
        .expect("adder_caller::add must pass live IrSource::check");
    assert_eq!(add_skips.len(), add_ops);
    assert!(add_skips.iter().all(Option::is_none));

    // Verify callee `adder::add` also passes live IrSource::check with its shared comm_rand!
    let callee_call = &add_tree.callees[0];
    let (callee_pre, callee_ops) = build_transcript_preimage(
        &callee_call.input,
        &callee_call.output,
        &callee_call.private_transcript_outputs,
        &callee_call.public_transcript,
        &callee_call.popeq_read_results,
        callee_call.communication_commitment_rand,
        "add",
    );
    let callee_skips = adder_compiled["add"]
        .ir_source
        .check(&callee_pre)
        .expect("callee adder::add must pass live IrSource::check");
    assert_eq!(callee_skips.len(), callee_ops);
    assert!(callee_skips.iter().all(Option::is_none));

    // Negative check: tampering return value or cc_rand in private_transcript must fail IrSource::check!
    let orig_ret = add_pre.private_transcript[0];
    add_pre.private_transcript[0] = orig_ret + Fr::from(1u64);
    assert!(
        caller_compiled["add"].ir_source.check(&add_pre).is_err(),
        "tampered callee return value must fail IrSource::check"
    );
    add_pre.private_transcript[0] = orig_ret;
    add_pre.private_transcript[1] = add_pre.private_transcript[1] + Fr::from(1u64);
    assert!(
        caller_compiled["add"].ir_source.check(&add_pre).is_err(),
        "tampered cc_rand must fail IrSource::check"
    );

    // 3. Two sequential cross-contract calls: `adder_caller::addTwice(3)`.
    let twice_tree = run_tree("addTwice", RuntimeValue::Int(3)).await;
    assert_eq!(twice_tree.callees.len(), 2);
    let (twice_pre, twice_ops) = build_transcript_preimage(
        &twice_tree.root.input,
        &twice_tree.root.output,
        &twice_tree.root.private_transcript_outputs,
        &twice_tree.root.public_transcript,
        &twice_tree.root.popeq_read_results,
        Fr::from(222u64),
        "addTwice",
    );
    let twice_skips = caller_compiled["addTwice"]
        .ir_source
        .check(&twice_pre)
        .expect("adder_caller::addTwice must pass live IrSource::check");
    assert_eq!(twice_skips.len(), twice_ops);
    assert!(twice_skips.iter().all(Option::is_none));

    // 4. Nested relay cross-contract call with contract address argument: `adder_caller::addVia(RELAY, 4)`.
    let via_tree = run_tree(
        "addVia",
        RuntimeValue::Array(vec![addr_val(addr_relay), RuntimeValue::Int(4)]),
    )
    .await;
    assert_eq!(via_tree.callees.len(), 2);
    let (via_pre, via_ops) = build_transcript_preimage(
        &via_tree.root.input,
        &via_tree.root.output,
        &via_tree.root.private_transcript_outputs,
        &via_tree.root.public_transcript,
        &via_tree.root.popeq_read_results,
        Fr::from(333u64),
        "addVia",
    );
    let via_skips = caller_compiled["addVia"]
        .ir_source
        .check(&via_pre)
        .expect("adder_caller::addVia must pass live IrSource::check");
    assert_eq!(via_skips.len(), via_ops);
    assert!(via_skips.iter().all(Option::is_none));

    // Relay frame (`adder_caller::add`) must also pass live IrSource::check!
    let relay_call = &via_tree.callees[1];
    let (relay_pre, relay_ops) = build_transcript_preimage(
        &relay_call.input,
        &relay_call.output,
        &relay_call.private_transcript_outputs,
        &relay_call.public_transcript,
        &relay_call.popeq_read_results,
        relay_call.communication_commitment_rand,
        "add",
    );
    let relay_skips = caller_compiled["add"]
        .ir_source
        .check(&relay_pre)
        .expect("relay adder_caller::add must pass live IrSource::check");
    assert_eq!(relay_skips.len(), relay_ops);
    assert!(relay_skips.iter().all(Option::is_none));
}

#[tokio::test]
#[allow(clippy::too_many_lines)]
async fn guarded_cross_contract_call_passes_ir_source_check_in_both_branches() {
    use std::sync::Arc;

    use moonproof_ir::ir::ContractCircuitSig;
    use moonproof_ledger::base_crypto::hash::HashOutput;
    use moonproof_ledger::base_crypto::time::Timestamp;
    use moonproof_ledger::coin_structure::contract::ContractAddress;
    use moonproof_ledger::ledger::structure::INITIAL_PARAMETERS;
    use moonproof_ledger::onchain_runtime::state::ContractState;
    use moonproof_ledger::transient_crypto::proofs::Zkir;
    use moonproof_vm::executable::{CircuitCallContext, ConstructorContext};
    use moonproof_vm::types::CoinPublicKey;
    use moonproof_vm::{
        CallTreeOutcome, CalleeContract, CompactZswapLocalState, CrossContractSession, MoonVm,
        NoWitnesses,
    };
    use rand::SeedableRng;
    use rand::rngs::StdRng;

    // Build a simple callee contract `Echo` with circuit `inc(x: Field) -> Field { x + 1 }`
    // and unit-returning 0-arg `ping() -> ()`.
    let mut echo_ir = MoonIr::new("0.36.1", "0.28.0", "0.14.0");
    echo_ir.add_circuit(CircuitBody {
        name: "inc".to_owned(),
        internal_name: "_inc".to_owned(),
        internal_uniq: None,
        exported: true,
        pure: false,
        proof: true,
        arguments: vec![Argument {
            name: "x".to_owned(),
            arg_type: TypeDescriptor::Field,
        }],
        result_type: TypeDescriptor::Field,
        body: Statement::Expr {
            value: Expression::Binop {
                op: "+".to_owned(),
                bits: None,
                of_type: Some(TypeDescriptor::Field),
                left: Box::new(Expression::Var {
                    name: "x".to_owned(),
                }),
                right: Box::new(Expression::Literal {
                    value: RuntimeValue::Int(1),
                }),
            },
        },
    });
    let unit_ty = TypeDescriptor::Tuple { types: vec![] };
    echo_ir.add_circuit(CircuitBody {
        name: "ping".to_owned(),
        internal_name: "_ping".to_owned(),
        internal_uniq: None,
        exported: true,
        pure: false,
        proof: true,
        arguments: vec![],
        result_type: unit_ty.clone(),
        body: Statement::Expr {
            value: Expression::Tuple { items: vec![] },
        },
    });
    echo_ir.constructor.register_operations = vec!["inc".to_owned(), "ping".to_owned()];

    let echo_contract_ty = TypeDescriptor::Contract {
        name: "Echo".to_owned(),
        circuits: vec![
            ContractCircuitSig {
                name: "inc".to_owned(),
                argument_types: vec![TypeDescriptor::Field],
                result_type: TypeDescriptor::Field,
            },
            ContractCircuitSig {
                name: "ping".to_owned(),
                argument_types: vec![],
                result_type: unit_ty,
            },
        ],
    };

    // Build caller with `maybe_inc(flag: Boolean, target: Contract<Echo>, x: Field) -> Field`:
    //   if flag { target.ping(); target.inc(x) } else { x }
    let mut caller_ir = MoonIr::new("0.36.1", "0.28.0", "0.14.0");
    caller_ir.contracts.push(echo_contract_ty.clone());
    caller_ir.add_circuit(CircuitBody {
        name: "maybe_inc".to_owned(),
        internal_name: "_maybe_inc".to_owned(),
        internal_uniq: None,
        exported: true,
        pure: false,
        proof: true,
        arguments: vec![
            Argument {
                name: "flag".to_owned(),
                arg_type: TypeDescriptor::Boolean,
            },
            Argument {
                name: "target".to_owned(),
                arg_type: echo_contract_ty.clone(),
            },
            Argument {
                name: "x".to_owned(),
                arg_type: TypeDescriptor::Field,
            },
        ],
        result_type: TypeDescriptor::Field,
        body: Statement::If {
            cond: Expression::Var {
                name: "flag".to_owned(),
            },
            then: Box::new(Statement::Seq {
                items: vec![
                    Statement::Expr {
                        value: Expression::ContractCall {
                            circuit: "ping".to_owned(),
                            address: Box::new(Expression::Var {
                                name: "target".to_owned(),
                            }),
                            address_type: echo_contract_ty.clone(),
                            arguments: vec![],
                            span: None,
                        },
                    },
                    Statement::Expr {
                        value: Expression::ContractCall {
                            circuit: "inc".to_owned(),
                            address: Box::new(Expression::Var {
                                name: "target".to_owned(),
                            }),
                            address_type: echo_contract_ty,
                            arguments: vec![Expression::Var {
                                name: "x".to_owned(),
                            }],
                            span: None,
                        },
                    },
                ],
            }),
            r#else: Some(Box::new(Statement::Expr {
                value: Expression::Var {
                    name: "x".to_owned(),
                },
            })),
        },
    });

    let maybe_inc_ir =
        compile_circuit_to_ir_source(&caller_ir, "maybe_inc").expect("compile maybe_inc");

    let echo_addr = ContractAddress(HashOutput([0xee; 32]));
    let caller_addr = ContractAddress(HashOutput([0xcc; 32]));
    let mut addr_obj = BTreeMap::new();
    addr_obj.insert("bytes".to_owned(), RuntimeValue::Bytes(vec![0xee; 32]));
    let target_val = RuntimeValue::Object(addr_obj);

    let caller_exec = MoonVm::new(Arc::new(caller_ir), Arc::new(NoWitnesses));
    let ctx = CircuitCallContext {
        contract_address: caller_addr,
        contract_state: ContractState::<InMemoryDB>::default(),
        private_state: RuntimeValue::Null,
        ledger_parameters: INITIAL_PARAMETERS.clone(),
        coin_public_key: CoinPublicKey([0; 32]),
        tblock: Timestamp::from_secs(0),
    };

    let build_from_res = |res: &moonproof_vm::ExecuteCircuitResult| {
        let mut inputs = Vec::new();
        ValueReprAlignedValue(res.input.clone()).field_repr(&mut inputs);
        let mut outputs = Vec::new();
        ValueReprAlignedValue(res.output.clone()).field_repr(&mut outputs);
        let mut private_transcript = Vec::new();
        for obs in &res.private_transcript_outputs {
            ValueReprAlignedValue(obs.clone()).field_repr(&mut private_transcript);
        }
        let mut public_transcript_inputs = Vec::new();
        for op in &res.public_transcript {
            let vop: Op<ResultModeVerify, InMemoryDB> =
                op.clone().translate(|()| unreachable!("no popeq"));
            vop.field_repr(&mut public_transcript_inputs);
        }
        build_preimage(
            inputs,
            &outputs,
            private_transcript,
            public_transcript_inputs,
            vec![],
        )
    };

    // Taken branch (flag = true): executes both `ping()` (0-arg, unit return) and `inc(10) -> 11`!
    let echo_ir = Arc::new(echo_ir);
    let echo_state = MoonVm::new(Arc::clone(&echo_ir), Arc::new(NoWitnesses))
        .initialize(
            ConstructorContext {
                initial_private_state: RuntimeValue::Null,
                initial_zswap_local_state: CompactZswapLocalState::empty(CoinPublicKey([0; 32])),
                coin_public_key: CoinPublicKey([0; 32]),
                signing_key: moonproof_ledger::signatures::schnorr_signing_key(&[0x42; 32])
                    .unwrap(),
                time: None,
            },
            RuntimeValue::Null,
        )
        .await
        .expect("initialize Echo callee")
        .initial_contract_state;

    let mut session = CrossContractSession::new();
    session.bind_callee(
        echo_addr,
        CalleeContract {
            ir: echo_ir,
            state: echo_state,
            verifier_keys: std::collections::HashMap::new(),
        },
    );
    let taken_args = RuntimeValue::Array(vec![
        RuntimeValue::Bool(true),
        target_val.clone(),
        RuntimeValue::Int(10),
    ]);
    let CallTreeOutcome::Executed(taken) = caller_exec
        .execute_call_tree(
            &mut StdRng::seed_from_u64(1),
            "maybe_inc",
            ctx.clone(),
            taken_args,
            &mut session,
        )
        .await
        .unwrap()
    else {
        panic!("expected executed");
    };
    assert_eq!(taken.callees.len(), 2);
    let taken_pre = build_from_res(&taken.root);
    // ping: 0 ret + 1 cc_rand; inc: 1 ret + 1 cc_rand -> 3 total private transcript elements!
    assert_eq!(taken_pre.private_transcript.len(), 3);
    let taken_skips = maybe_inc_ir
        .check(&taken_pre)
        .expect("taken guarded cross-contract branch must pass IrSource::check");
    assert_eq!(taken_skips.len(), 18); // 9 impact ops per call * 2 calls
    assert!(taken_skips.iter().all(Option::is_none));

    // Untaken branch (flag = false): 0 callees, empty private & public transcripts, 18 skipped impact ops!
    let untaken_args = RuntimeValue::Array(vec![
        RuntimeValue::Bool(false),
        target_val,
        RuntimeValue::Int(10),
    ]);
    let CallTreeOutcome::Executed(untaken) = caller_exec
        .execute_call_tree(
            &mut StdRng::seed_from_u64(2),
            "maybe_inc",
            ctx,
            untaken_args,
            &mut session,
        )
        .await
        .unwrap()
    else {
        panic!("expected executed");
    };
    assert!(untaken.callees.is_empty());
    let untaken_pre = build_from_res(&untaken.root);
    assert_eq!(untaken_pre.private_transcript.len(), 0);
    assert_eq!(untaken_pre.public_transcript_inputs.len(), 0);
    let untaken_skips = maybe_inc_ir
        .check(&untaken_pre)
        .expect("untaken guarded cross-contract branch must pass IrSource::check");
    assert_eq!(untaken_skips.len(), 18);
    assert!(untaken_skips.iter().all(Option::is_some));
}

#[test]
#[allow(clippy::too_many_lines)]
fn ecdsa_uses_load_constant_for_identity_and_generator_and_supports_secp256k1() {
    use moonproof_ir::layout::SECP256K1_SCALAR_MODULUS;
    use moonproof_ledger::transient_crypto::proofs::Zkir as _;

    // 1. P-256 ECDSA must emit only 1 `ec_mul_generator` (for `u1 * G`), using
    //    `load_constant` for `O` and `G` instead of 2 extra scalar multiplications.
    let p256_ir = build_p256_ecdsa_ir();
    let p256_json = compile_circuit_to_zkir_json(&p256_ir, "p256_verify").expect("compile p256");
    let instrs = p256_json["instructions"].as_array().unwrap();
    let mul_gen_count = instrs
        .iter()
        .filter(|i| i["op"] == "ec_mul_generator")
        .count();
    assert_eq!(
        mul_gen_count, 1,
        "ECDSA must emit only 1 ec_mul_generator (for u1*G), not 3"
    );
    let p256_src = compile_circuit_to_ir_source(&p256_ir, "p256_verify").expect("load p256");
    let p256_k = p256_src.k();
    eprintln!("secp256r1 ECDSA: {} instrs, k={p256_k}", instrs.len());
    assert!(
        p256_k <= 16,
        "expected secp256r1 ECDSA k <= 16 (down from k=17 with redundant ec_mul_generator), got {p256_k}"
    );

    // 2. secp256k1 ECDSA with `load_constant` for `O` and `G` passes live `IrSource::check`.
    let b32 = TypeDescriptor::Bytes { length: 32 };
    let sig_ty = TypeDescriptor::Struct {
        name: "EcdsaSig".to_owned(),
        elements: vec![
            StructField {
                name: "r".to_owned(),
                field_type: b32.clone(),
            },
            StructField {
                name: "s".to_owned(),
                field_type: b32.clone(),
            },
        ],
    };
    let mut k1_ir = MoonIr::new("0.36.1", "0.28.0", "0.14.0");
    k1_ir.add_circuit(CircuitBody {
        name: "k1_verify".to_owned(),
        internal_name: "_k1_verify".to_owned(),
        internal_uniq: Some(1),
        exported: true,
        pure: true,
        proof: true,
        arguments: vec![
            Argument {
                name: "msg".to_owned(),
                arg_type: b32,
            },
            Argument {
                name: "sig".to_owned(),
                arg_type: sig_ty,
            },
            Argument {
                name: "pk".to_owned(),
                arg_type: TypeDescriptor::Secp256k1Point,
            },
        ],
        result_type: TypeDescriptor::Boolean,
        body: Statement::Expr {
            value: Expression::Call {
                function: "secp256k1EcdsaVerify".to_owned(),
                function_uniq: None,
                arguments: vec![
                    Expression::Var {
                        name: "msg".to_owned(),
                    },
                    Expression::Var {
                        name: "sig".to_owned(),
                    },
                    Expression::Var {
                        name: "pk".to_owned(),
                    },
                ],
                span: None,
            },
        },
    });
    let k1_src = compile_circuit_to_ir_source(&k1_ir, "k1_verify").expect("compile k1_verify");
    let k1_k = k1_src.k();
    eprintln!("secp256k1 ECDSA: k={k1_k}");
    assert!(k1_k <= 16, "expected secp256k1 ECDSA k <= 16, got {k1_k}");

    let gx_be =
        hex::decode("79be667ef9dcbbac55a06295ce870b07029bfcdb2dce28d959f2815b16f81798").unwrap();
    let gy_be =
        hex::decode("483ada7726a3c4655da4fbfc0e1108a8fd17b448a68554199c47d08ffb10d4b8").unwrap();
    let mut gx_le = gx_be.clone();
    gx_le.reverse();
    let mut gy_le = gy_be;
    gy_le.reverse();
    let base_x = from_bytes_offcircuit(&IrType::Secp256k1Base, &gx_le).unwrap();
    let base_y = from_bytes_offcircuit(&IrType::Secp256k1Base, &gy_le).unwrap();
    let g_pt = from_coordinates_offcircuit(&base_x, &base_y).unwrap();
    let g_frs: Vec<Fr> = encode_offcircuit(&g_pt)
        .into_iter()
        .map(|v| match v {
            IrValue::Native(fr) => fr,
            other => panic!("expected Native, got {other:?}"),
        })
        .collect();

    // Valid signature: pk = G, k = 1 -> r = Gx mod n, z = (1 - r) mod n, s = 1.
    let gx_u256 = U256::from_be_bytes(gx_be.try_into().unwrap());
    let r_u256 = gx_u256 % SECP256K1_SCALAR_MODULUS;
    let z_u256 = (SECP256K1_SCALAR_MODULUS + U256::ONE - r_u256) % SECP256K1_SCALAR_MODULUS;
    let mut inputs = Vec::new();
    inputs.extend(bytes_to_fab_frs(&z_u256.to_be_bytes()));
    inputs.extend(bytes_to_fab_frs(&r_u256.to_be_bytes()));
    inputs.extend(bytes_to_fab_frs(&U256::ONE.to_be_bytes()));
    inputs.extend_from_slice(&g_frs);
    let pre = build_preimage(inputs, &[Fr::from(1u64)], vec![], vec![], vec![]);
    pre.check(&k1_src)
        .expect("canonical secp256k1 ECDSA signature must verify as true");
}

#[test]
#[allow(clippy::too_many_lines)]
fn zkir_optimizations_bounds_casts_cse_or_and_constrain_eq() {
    let mut ir = MoonIr::new("0.36.1", "0.28.0", "0.14.0");

    // 1. CastFromBytes(Bytes<6>) -> Field: 0 from_bytes / bytes_from_natives instructions!
    // 2. Bounded FieldToBytes(32) on Uint<16>: 0 div_mod_power_of_two / to_bytes instructions!
    // 3. General FieldToBytes(32) & upgradeFromTransient: div_mod_power_of_two (0 to_bytes)!
    // 4. Non-power-of-two Uint<0..100>: less_than only (0 constrain_bits)!
    // 5. Boolean Or: cond_select (0 not)!
    // 6. Unguarded assert(a == b): constrain_eq (0 test_eq / assert)!
    // 7. jubjubPointX(p) + jubjubPointY(p): 1 into_coordinates (CSE)!
    ir.add_circuit(CircuitBody {
        name: "opt_checks".to_owned(),
        internal_name: "_opt_checks".to_owned(),
        internal_uniq: Some(1),
        exported: true,
        pure: true,
        proof: true,
        arguments: vec![
            Argument {
                name: "b6".to_owned(),
                arg_type: TypeDescriptor::Bytes { length: 6 },
            },
            Argument {
                name: "u16_val".to_owned(),
                arg_type: uint_ty(65_535),
            },
            Argument {
                name: "u100".to_owned(),
                arg_type: uint_ty(100),
            },
            Argument {
                name: "f".to_owned(),
                arg_type: TypeDescriptor::Field,
            },
            Argument {
                name: "ba".to_owned(),
                arg_type: TypeDescriptor::Boolean,
            },
            Argument {
                name: "bb".to_owned(),
                arg_type: TypeDescriptor::Boolean,
            },
            Argument {
                name: "pt".to_owned(),
                arg_type: TypeDescriptor::JubjubPoint,
            },
        ],
        result_type: TypeDescriptor::Tuple {
            types: vec![
                TypeDescriptor::Field,
                TypeDescriptor::Bytes { length: 32 },
                TypeDescriptor::Bytes { length: 32 },
                TypeDescriptor::Bytes { length: 32 },
                TypeDescriptor::Boolean,
                TypeDescriptor::Field,
            ],
        },
        body: Statement::Seq {
            items: vec![
                // Unguarded assert(u100 == u100_copy) -> constrain_eq!
                Statement::Expr {
                    value: Expression::Assert {
                        cond: Box::new(Expression::Eq {
                            of_type: Some(uint_ty(100)),
                            left: Box::new(Expression::Var {
                                name: "u100".to_owned(),
                            }),
                            right: Box::new(Expression::Var {
                                name: "u16_val".to_owned(),
                            }),
                        }),
                        message: "eq".to_owned(),
                    },
                },
                Statement::Expr {
                    value: Expression::Tuple {
                        items: vec![
                            TupleItem {
                                kind: "single".to_owned(),
                                length: None,
                                value: Expression::CastFromBytes {
                                    to: TypeDescriptor::Field,
                                    length: 6,
                                    value: Box::new(Expression::Var {
                                        name: "b6".to_owned(),
                                    }),
                                },
                            },
                            TupleItem {
                                kind: "single".to_owned(),
                                length: None,
                                value: Expression::FieldToBytes {
                                    length: 32,
                                    field_type: Some(FieldType::Field),
                                    value: Box::new(Expression::Var {
                                        name: "u16_val".to_owned(),
                                    }),
                                },
                            },
                            TupleItem {
                                kind: "single".to_owned(),
                                length: None,
                                value: Expression::FieldToBytes {
                                    length: 32,
                                    field_type: Some(FieldType::Field),
                                    value: Box::new(Expression::Var {
                                        name: "f".to_owned(),
                                    }),
                                },
                            },
                            TupleItem {
                                kind: "single".to_owned(),
                                length: None,
                                value: Expression::Call {
                                    function: "upgradeFromTransient".to_owned(),
                                    function_uniq: None,
                                    arguments: vec![Expression::Var {
                                        name: "f".to_owned(),
                                    }],
                                    span: None,
                                },
                            },
                            TupleItem {
                                kind: "single".to_owned(),
                                length: None,
                                value: Expression::Or {
                                    left: Box::new(Expression::Var {
                                        name: "ba".to_owned(),
                                    }),
                                    right: Box::new(Expression::Var {
                                        name: "bb".to_owned(),
                                    }),
                                },
                            },
                            TupleItem {
                                kind: "single".to_owned(),
                                length: None,
                                value: Expression::Binop {
                                    op: "+".to_owned(),
                                    bits: None,
                                    of_type: Some(TypeDescriptor::Field),
                                    left: Box::new(Expression::Call {
                                        function: "jubjubPointX".to_owned(),
                                        function_uniq: None,
                                        arguments: vec![Expression::Var {
                                            name: "pt".to_owned(),
                                        }],
                                        span: None,
                                    }),
                                    right: Box::new(Expression::Call {
                                        function: "jubjubPointY".to_owned(),
                                        function_uniq: None,
                                        arguments: vec![Expression::Var {
                                            name: "pt".to_owned(),
                                        }],
                                        span: None,
                                    }),
                                },
                            },
                        ],
                    },
                },
            ],
        },
    });

    let json = compile_circuit_to_zkir_json(&ir, "opt_checks").expect("compile opt_checks");
    let instrs = json["instructions"].as_array().unwrap();
    let count_op = |op: &str| instrs.iter().filter(|i| i["op"] == op).count();

    assert_eq!(
        count_op("from_bytes"),
        0,
        "Bytes<=31 -> Field must be zero-cost"
    );
    assert_eq!(
        count_op("bytes_from_natives"),
        0,
        "Bytes<=31 -> Field must be zero-cost"
    );
    assert_eq!(
        count_op("to_bytes"),
        0,
        "FieldToBytes(32) & upgradeFromTransient must use div_mod_power_of_two"
    );
    assert_eq!(
        count_op("div_mod_power_of_two"),
        2,
        "only unbounded Field->Bytes<32> and upgradeFromTransient emit div_mod_power_of_two"
    );
    assert_eq!(
        count_op("into_coordinates"),
        1,
        "jubjubPointX + jubjubPointY must be CSE'd to 1 into_coordinates"
    );
    assert_eq!(
        count_op("constrain_eq"),
        1,
        "unguarded assert(a == b) must emit constrain_eq"
    );
    assert_eq!(
        count_op("test_eq"),
        0,
        "unguarded assert(a == b) must not emit test_eq"
    );
    assert_eq!(
        count_op("not"),
        0,
        "emit_or must use cond_select without not"
    );
    // Only b6 (48 bits) and u16_val (16 bits) emit constrain_bits; u100 uses less_than only!
    assert_eq!(
        count_op("constrain_bits"),
        2,
        "u100 must skip redundant constrain_bits"
    );
    assert_eq!(
        count_op("less_than"),
        1,
        "u100 non-power-of-two bound uses less_than"
    );

    // Verify the compiled circuit passes live `IrSource::check`!
    let src = compile_circuit_to_ir_source(&ir, "opt_checks").expect("load opt_checks");
    let f_val = Fr::from(0x1234_5678u64);
    let b6_val = Fr::from(0x0102_0304_0506u64);
    let u_val = Fr::from(42u64);
    // Jubjub identity (0, 1) -> x + y = 1.
    let pre = build_preimage(
        vec![
            b6_val,
            u_val,
            u_val,
            f_val,
            Fr::from(0u64),
            Fr::from(1u64),
            Fr::from(0u64),
            Fr::from(1u64),
        ],
        &[
            b6_val,
            Fr::from(0u64),
            u_val,
            Fr::from(0u64),
            f_val,
            Fr::from(0u64),
            f_val,
            Fr::from(1u64),
            Fr::from(1u64),
        ],
        vec![],
        vec![],
        vec![],
    );
    pre.check(&src)
        .expect("optimized circuit must pass live IrSource::check");
}

#[test]
#[allow(clippy::too_many_lines)]
fn construct_foreign_curve_points_and_coin_intrinsics_pass_ir_source_check() {
    use moonproof_ledger::base_crypto::hash::HashOutput;
    use moonproof_ledger::coin_structure::coin::{
        Info as CoinInfo, PublicKey as CoinPublicKey, ShieldedTokenType,
    };
    use moonproof_ledger::coin_structure::contract::ContractAddress;
    use moonproof_ledger::coin_structure::transfer::{Recipient, SenderEvidence};

    // 1. `constructSecp256k1Point`, `constructSecp256r1Point`, `constructCurve25519Point`
    let mut curve_ir = MoonIr::new("0.36.1", "0.28.0", "0.14.0");
    for (cname, intrinsic, base_ty, pt_ty) in [
        (
            "mk_k1",
            "constructSecp256k1Point",
            TypeDescriptor::Secp256k1Base,
            TypeDescriptor::Secp256k1Point,
        ),
        (
            "mk_r1",
            "constructSecp256r1Point",
            TypeDescriptor::Secp256r1Base,
            TypeDescriptor::Secp256r1Point,
        ),
        (
            "mk_ed",
            "constructCurve25519Point",
            TypeDescriptor::Curve25519Base,
            TypeDescriptor::Curve25519Point,
        ),
    ] {
        curve_ir.add_circuit(CircuitBody {
            name: cname.to_owned(),
            internal_name: format!("_{cname}"),
            internal_uniq: None,
            exported: true,
            pure: true,
            proof: true,
            arguments: vec![
                Argument {
                    name: "x".to_owned(),
                    arg_type: base_ty.clone(),
                },
                Argument {
                    name: "y".to_owned(),
                    arg_type: base_ty,
                },
            ],
            result_type: pt_ty,
            body: Statement::Expr {
                value: Expression::Call {
                    function: intrinsic.to_owned(),
                    function_uniq: None,
                    arguments: vec![
                        Expression::Var {
                            name: "x".to_owned(),
                        },
                        Expression::Var {
                            name: "y".to_owned(),
                        },
                    ],
                    span: None,
                },
            },
        });
    }
    let compiled_curves = compile_contract_to_zkir(&curve_ir).expect("compile curve constructors");
    assert_eq!(compiled_curves.len(), 3);

    // Check `mk_r1` on P-256 generator coordinates!
    let mut gx_le =
        hex::decode("6b17d1f2e12c4247f8bce6e563a440f277037d812deb33a0f4a13945d898c296").unwrap();
    gx_le.reverse();
    let mut gy_le =
        hex::decode("4fe342e2fe1a7f9b8ee7eb4a7c0f9e162bce33576b315ececbb6406837bf51f5").unwrap();
    gy_le.reverse();
    let bx = from_bytes_offcircuit(&IrType::Secp256r1Base, &gx_le).unwrap();
    let by = from_bytes_offcircuit(&IrType::Secp256r1Base, &gy_le).unwrap();
    let g_pt = from_coordinates_offcircuit(&bx, &by).unwrap();
    let to_frs = |v: &IrValue| -> Vec<Fr> {
        encode_offcircuit(v)
            .into_iter()
            .map(|x| match x {
                IrValue::Native(fr) => fr,
                other => panic!("expected Native, got {other:?}"),
            })
            .collect()
    };
    let mut mk_r1_in = to_frs(&bx);
    mk_r1_in.extend(to_frs(&by));
    let mk_r1_out = to_frs(&g_pt);
    let mk_r1_pre = build_preimage(mk_r1_in, &mk_r1_out, vec![], vec![], vec![]);
    mk_r1_pre
        .check(&compiled_curves["mk_r1"].ir_source)
        .expect("constructSecp256r1Point must pass IrSource::check");

    // 2. `coinCommitment` & `coinNullifier` match `midnight-coin-structure` byte-for-byte!
    let b32 = TypeDescriptor::Bytes { length: 32 };
    let coin_ty = TypeDescriptor::Struct {
        name: "ShieldedCoinInfo".to_owned(),
        elements: vec![
            StructField {
                name: "nonce".to_owned(),
                field_type: b32.clone(),
            },
            StructField {
                name: "color".to_owned(),
                field_type: b32.clone(),
            },
            StructField {
                name: "value".to_owned(),
                field_type: uint_ty(u128::MAX),
            },
        ],
    };
    let either_ty = TypeDescriptor::Struct {
        name: "Either".to_owned(),
        elements: vec![
            StructField {
                name: "is_left".to_owned(),
                field_type: TypeDescriptor::Boolean,
            },
            StructField {
                name: "left".to_owned(),
                field_type: b32.clone(),
            },
            StructField {
                name: "right".to_owned(),
                field_type: b32.clone(),
            },
        ],
    };
    let mut coin_ir = MoonIr::new("0.36.1", "0.28.0", "0.14.0");
    for (cname, intrinsic) in [("cm", "coinCommitment"), ("cn", "coinNullifier")] {
        coin_ir.add_circuit(CircuitBody {
            name: cname.to_owned(),
            internal_name: format!("_{cname}"),
            internal_uniq: None,
            exported: true,
            pure: true,
            proof: true,
            arguments: vec![
                Argument {
                    name: "coin".to_owned(),
                    arg_type: coin_ty.clone(),
                },
                Argument {
                    name: "party".to_owned(),
                    arg_type: either_ty.clone(),
                },
            ],
            result_type: b32.clone(),
            body: Statement::Expr {
                value: Expression::Call {
                    function: intrinsic.to_owned(),
                    function_uniq: None,
                    arguments: vec![
                        Expression::Var {
                            name: "coin".to_owned(),
                        },
                        Expression::Var {
                            name: "party".to_owned(),
                        },
                    ],
                    span: None,
                },
            },
        });
    }
    let compiled_coins = compile_contract_to_zkir(&coin_ir).expect("compile coin intrinsics");

    let nonce = [0x11u8; 32];
    let color = [0x22u8; 32];
    let value: u128 = 500_000;
    let user_bytes = [0x33u8; 32];
    let contract_bytes = [0x44u8; 32];
    let info = CoinInfo {
        nonce: moonproof_ledger::coin_structure::coin::Nonce(HashOutput(nonce)),
        type_: ShieldedTokenType(HashOutput(color)),
        value,
    };
    let expected_cm = info
        .commitment(&Recipient::User(CoinPublicKey(HashOutput(user_bytes))))
        .0
        .0;
    let expected_cn = info
        .nullifier(&SenderEvidence::Contract(ContractAddress(HashOutput(
            contract_bytes,
        ))))
        .0
        .0;

    let mut cm_in = Vec::new();
    cm_in.extend(bytes_to_fab_frs(&nonce));
    cm_in.extend(bytes_to_fab_frs(&color));
    cm_in.push(Fr::from(value));
    cm_in.push(Fr::from(1u64)); // is_left = true -> User
    cm_in.extend(bytes_to_fab_frs(&user_bytes));
    cm_in.extend(bytes_to_fab_frs(&contract_bytes));
    let cm_pre = build_preimage(
        cm_in,
        &bytes_to_fab_frs(&expected_cm),
        vec![],
        vec![],
        vec![],
    );
    cm_pre
        .check(&compiled_coins["cm"].ir_source)
        .expect("coinCommitment must match midnight-coin-structure");

    let mut cn_in = Vec::new();
    cn_in.extend(bytes_to_fab_frs(&nonce));
    cn_in.extend(bytes_to_fab_frs(&color));
    cn_in.push(Fr::from(value));
    cn_in.push(Fr::from(0u64)); // is_left = false -> Contract
    cn_in.extend(bytes_to_fab_frs(&user_bytes));
    cn_in.extend(bytes_to_fab_frs(&contract_bytes));
    let cn_pre = build_preimage(
        cn_in,
        &bytes_to_fab_frs(&expected_cn),
        vec![],
        vec![],
        vec![],
    );
    cn_pre
        .check(&compiled_coins["cn"].ir_source)
        .expect("coinNullifier must match midnight-coin-structure");
}

#[test]
#[allow(clippy::too_many_lines)]
fn map_expression_unrolls_lambda_and_fref_and_passes_ir_source_check() {
    let mut ir = MoonIr::new("0.36.1", "0.28.0", "0.14.0");
    let u16_ty = uint_ty(65_535);
    let vec3_ty = TypeDescriptor::Vector {
        length: 3,
        elt_type: Box::new(u16_ty.clone()),
    };

    // Helper circuit: add_one(x: Uint<16>) -> Uint<16> { x + 1 }
    ir.add_circuit(CircuitBody {
        name: "add_one".to_owned(),
        internal_name: "_add_one".to_owned(),
        internal_uniq: Some(10),
        exported: false,
        pure: true,
        proof: false,
        arguments: vec![Argument {
            name: "x".to_owned(),
            arg_type: u16_ty.clone(),
        }],
        result_type: u16_ty.clone(),
        body: Statement::Expr {
            value: Expression::Binop {
                op: "+".to_owned(),
                bits: None,
                of_type: Some(u16_ty.clone()),
                left: Box::new(Expression::Var {
                    name: "x".to_owned(),
                }),
                right: Box::new(Expression::Literal {
                    value: RuntimeValue::Int(1),
                }),
            },
        },
    });

    // Exported circuit using Map with lambda (adds 10) then Map with fref (add_one).
    let lambda_fn = rv_obj(vec![
        ("kind", RuntimeValue::String("lambda".to_owned())),
        (
            "arguments",
            RuntimeValue::Array(vec![rv_obj(vec![(
                "name",
                RuntimeValue::String("v".to_owned()),
            )])]),
        ),
        (
            "body",
            rv_obj(vec![
                ("stmt", RuntimeValue::String("expr".to_owned())),
                (
                    "value",
                    rv_obj(vec![
                        ("expr", RuntimeValue::String("binop".to_owned())),
                        ("op", RuntimeValue::String("+".to_owned())),
                        (
                            "left",
                            rv_obj(vec![
                                ("expr", RuntimeValue::String("var".to_owned())),
                                ("name", RuntimeValue::String("v".to_owned())),
                            ]),
                        ),
                        (
                            "right",
                            rv_obj(vec![
                                ("expr", RuntimeValue::String("literal".to_owned())),
                                ("value", RuntimeValue::Int(10)),
                            ]),
                        ),
                    ]),
                ),
            ]),
        ),
    ]);
    let fref_fn = rv_obj(vec![
        ("kind", RuntimeValue::String("fref".to_owned())),
        ("name", RuntimeValue::String("add_one".to_owned())),
    ]);
    let map_arg_xs = rv_obj(vec![(
        "value",
        rv_obj(vec![
            ("expr", RuntimeValue::String("var".to_owned())),
            ("name", RuntimeValue::String("xs".to_owned())),
        ]),
    )]);
    let map_arg_mid = rv_obj(vec![(
        "value",
        rv_obj(vec![
            ("expr", RuntimeValue::String("var".to_owned())),
            ("name", RuntimeValue::String("mid".to_owned())),
        ]),
    )]);

    ir.add_circuit(CircuitBody {
        name: "map_both".to_owned(),
        internal_name: "_map_both".to_owned(),
        internal_uniq: Some(11),
        exported: true,
        pure: true,
        proof: true,
        arguments: vec![Argument {
            name: "xs".to_owned(),
            arg_type: vec3_ty.clone(),
        }],
        result_type: vec3_ty.clone(),
        body: Statement::Seq {
            items: vec![
                Statement::Const {
                    binding: BindingTarget {
                        name: "mid".to_owned(),
                        binding_type: vec3_ty.clone(),
                    },
                    value: Expression::Map {
                        length: IntLit::from_u128(3),
                        function: lambda_fn,
                        arguments: vec![map_arg_xs],
                    },
                },
                Statement::Expr {
                    value: Expression::Map {
                        length: IntLit::from_u128(3),
                        function: fref_fn,
                        arguments: vec![map_arg_mid],
                    },
                },
            ],
        },
    });

    let src = compile_circuit_to_ir_source(&ir, "map_both").expect("compile map_both");
    let pre = build_preimage(
        vec![Fr::from(1u64), Fr::from(2u64), Fr::from(3u64)],
        &[Fr::from(12u64), Fr::from(13u64), Fr::from(14u64)],
        vec![],
        vec![],
        vec![],
    );
    pre.check(&src)
        .expect("unrolled Map (lambda + fref) must pass IrSource::check");
}
