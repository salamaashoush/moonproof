//! End-to-end cross-repo verification test:
//! Pact 5 (`kda-pact-target-midnight`) -> `pact_secret_counter.mpir` (Moonproof IR v3)
//! -> `moonproof-runtime` / `CircuitSimulator` (Midnight Ledger 9 Impact VM)
//! -> `moonproof-zkir-compiler` -> live `midnight-zkir 3.2.1` `IrSource::check(&ProofPreimage)`
//! -> `moonproof-privacy-audit` (`MP001`..`MP005`) -> `moonproof-codegen` (Rust & TypeScript).

#![cfg(not(feature = "ledger8"))]

use std::sync::Arc;

use moonproof_codegen::{Lang, emit};
use moonproof_codegen_core::ContentAddressedManifest;
use moonproof_codegen_core::load::typed_contract_ir;
use moonproof_ledger::base_crypto::hash::{HashOutput, PersistentHashWriter};
use moonproof_ledger::base_crypto::repr::BinaryHashRepr;
use moonproof_ledger::onchain_runtime::ops::Op;
use moonproof_ledger::onchain_runtime::result_mode::ResultModeVerify;
use moonproof_ledger::transient_crypto::curve::Fr;
use moonproof_ledger::transient_crypto::fab::ValueReprAlignedValue;
use moonproof_ledger::transient_crypto::hash::{transient_commit, transient_hash};
use moonproof_ledger::transient_crypto::proofs::{KeyLocation, ProofPreimage, Zkir};
use moonproof_ledger::transient_crypto::repr::FieldRepr;
use moonproof_privacy_audit::{StaticAuditOptions, audit_ir};
use moonproof_runtime::{ExecuteCircuitResult, IrExecutable, ScriptedWitnesses};
use moonproof_runtime_ir::{FrontendLanguage, RuntimeValue, from_cbor_slice};
use moonproof_simulator::CircuitSimulator;
use moonproof_zkir_compiler::{compile_contract_to_zkir, emit_contract_artifacts};

const PACT_SECRET_COUNTER_MPIR: &[u8] = include_bytes!("fixtures/pact_secret_counter.mpir");
const PACT_SHIELDED_VAULT_MPIR: &[u8] = include_bytes!("fixtures/pact_shielded_vault.mpir");
const PACT_OWLID_TRUST_MPIR: &[u8] = include_bytes!("fixtures/pact_owlid_trust_registry.mpir");
const PACT_OWLID_IDENTITY_MPIR: &[u8] =
    include_bytes!("fixtures/pact_owlid_identity_registry.mpir");
const PACT_OWLID_PREDICATE_MPIR: &[u8] =
    include_bytes!("fixtures/pact_owlid_predicate_registry.mpir");

fn build_preimage(res: &ExecuteCircuitResult, entry_point: &'static str) -> (ProofPreimage, usize) {
    let mut inputs = Vec::new();
    ValueReprAlignedValue(res.input.clone()).field_repr(&mut inputs);

    let mut outputs = Vec::new();
    ValueReprAlignedValue(res.output.clone()).field_repr(&mut outputs);

    let mut private_transcript = Vec::new();
    for obs in &res.private_transcript_outputs {
        ValueReprAlignedValue(obs.clone()).field_repr(&mut private_transcript);
    }

    let mut verify_ops: Vec<Op<ResultModeVerify, moonproof_ledger::Db>> = Vec::new();
    let mut read_iter = res.popeq_read_results.iter();
    let mut public_transcript_outputs = Vec::new();
    for op in &res.public_transcript {
        match op {
            Op::Idx { path, .. } if path.is_empty() => {}
            Op::Ins { n: 0, .. } => {}
            Op::Popeq { cached, .. } => {
                let read_val = read_iter.next().expect("popeq read result").clone();
                ValueReprAlignedValue(read_val.clone()).field_repr(&mut public_transcript_outputs);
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

    let comm_rand = Fr::from(123_456_789u64);
    let mut comm_inputs = inputs.clone();
    comm_inputs.extend_from_slice(&outputs);
    let comm = transient_commit(&comm_inputs, comm_rand);

    let preimage = ProofPreimage {
        inputs,
        private_transcript,
        public_transcript_inputs,
        public_transcript_outputs,
        binding_input: Fr::from(999u64),
        communications_commitment: Some((comm, comm_rand)),
        key_location: KeyLocation(entry_point.into()),
    };
    (preimage, verify_ops.len())
}

#[tokio::test]
async fn pact_secret_counter_executes_checks_zkir_v32_audits_and_generates_sdks() {
    let ir = Arc::new(from_cbor_slice(PACT_SECRET_COUNTER_MPIR).expect("decode pact .mpir"));
    assert_eq!(ir.schema_version, 3);
    assert_eq!(
        ir.frontend.as_ref().map(|f| &f.language),
        Some(&FrontendLanguage::Pact5)
    );
    assert_eq!(ir.constructor.register_operations, vec!["bump"]);

    let compiled = compile_contract_to_zkir(&ir).expect("compile Pact IR to ZKIR v3.2");
    let bump = compiled.get("bump").expect("bump ZKIR circuit");
    let artifacts = emit_contract_artifacts(&ir).expect("emit contract artifacts");
    assert!(artifacts.bzkir.contains_key("bump"));
    assert!(
        artifacts
            .manifest_json
            .contains("\"manifest-version\": \"1\"")
    );

    let secret: u64 = 42;
    let amount: u64 = 7;
    let digest: Fr = transient_hash(&[Fr::from(secret), Fr::from(amount)]);
    let digest_val = RuntimeValue::Bytes(digest.as_le_bytes().clone());

    let witnesses = Arc::new(ScriptedWitnesses::new().with_const(
        "secret",
        RuntimeValue::Int(i128::from(secret)),
        RuntimeValue::Null,
    ));
    let exec = Arc::new(IrExecutable::new(Arc::clone(&ir), witnesses));

    let mut sim = CircuitSimulator::deploy(exec, RuntimeValue::Array(vec![]))
        .await
        .expect("deploy Pact contract on Ledger 9");

    let res = sim
        .call(
            "bump",
            RuntimeValue::Array(vec![
                digest_val.clone(),
                RuntimeValue::Int(i128::from(amount)),
            ]),
        )
        .await
        .expect("execute Pact `bump` circuit");

    let mut expected_seven = vec![0u8; 32];
    expected_seven[0] = 7;
    assert_eq!(res.result, RuntimeValue::Bytes(expected_seven));
    assert_eq!(res.popeq_read_results.len(), 2);

    let (preimage, op_count) = build_preimage(&res, "bump");
    let pi_skips = bump
        .ir_source
        .check(&preimage)
        .expect("LIVE midnight-zkir 3.2.1 IrSource::check FAILED on Pact 5 transcript!");
    assert_eq!(pi_skips.len(), op_count);
    assert!(pi_skips.iter().all(Option::is_none));

    let replay = sim
        .call(
            "bump",
            RuntimeValue::Array(vec![digest_val, RuntimeValue::Int(i128::from(amount))]),
        )
        .await;
    assert!(replay.is_err(), "nullifier double-spend must be rejected");

    let wrong_digest: Fr = transient_hash(&[Fr::from(99u64), Fr::from(3u64)]);
    let bad = sim
        .call(
            "bump",
            RuntimeValue::Array(vec![
                RuntimeValue::Bytes(wrong_digest.as_le_bytes().clone()),
                RuntimeValue::Int(3),
            ]),
        )
        .await;
    assert!(bad.is_err(), "wrong preimage must fail enforce");

    let audit = audit_ir("secret-counter", &ir, &StaticAuditOptions::default());
    assert_eq!(audit.frontend_language, Some(FrontendLanguage::Pact5));

    let typed = typed_contract_ir(
        "secret-counter",
        (*ir).clone(),
        ContentAddressedManifest::default(),
    )
    .expect("typed_contract_ir");
    let rust_sdk = emit(&typed, Lang::Rust).expect("emit Rust SDK");
    assert!(rust_sdk.source.contains("fn bump"));
    let ts_sdk = emit(&typed, Lang::Ts).expect("emit TS SDK");
    assert!(ts_sdk.source.contains("bump("));
}

#[tokio::test]
async fn pact_shielded_vault_constructor_guard_and_enum_e2e() {
    let ir = Arc::new(from_cbor_slice(PACT_SHIELDED_VAULT_MPIR).expect("decode pact vault .mpir"));
    assert_eq!(ir.schema_version, 3);
    assert_eq!(
        ir.frontend.as_ref().map(|f| &f.language),
        Some(&FrontendLanguage::Pact5)
    );
    // Constructor must NOT be registered as a runtime circuit!
    assert_eq!(ir.constructor.register_operations, vec!["deposit"]);
    assert_eq!(ir.constructor.arguments.len(), 1);
    assert_eq!(ir.constructor.arguments[0].name, "initial_owner");

    // Compile to ZKIR v3.2
    let compiled = compile_contract_to_zkir(&ir).expect("compile Pact vault to ZKIR v3.2");
    let deposit = compiled.get("deposit").expect("deposit ZKIR circuit");

    // Owner secret key & OpenZeppelin-compatible account ID = persistentHash(Bytes<32>(sk))
    let owner_sk = [0x42u8; 32];
    let mut hasher = PersistentHashWriter::default();
    owner_sk.binary_repr(&mut hasher);
    let HashOutput(owner_id) = hasher.finalize();

    // 1. Deploy with typed constructor arg `initial_owner = owner_id`
    let good_witnesses = Arc::new(ScriptedWitnesses::new().with_const(
        "wit_guard_sk",
        RuntimeValue::Bytes(owner_sk.to_vec()),
        RuntimeValue::Null,
    ));
    let exec = Arc::new(IrExecutable::new(Arc::clone(&ir), good_witnesses));
    let mut sim = CircuitSimulator::deploy(exec, RuntimeValue::Bytes(owner_id.to_vec()))
        .await
        .expect("deploy Pact shielded-vault with constructor arg on Ledger 9");

    // 2. Call `deposit(25)` as real owner -> succeeds, returns 25, passes LIVE midnight-zkir 3.2.1 IrSource::check!
    let res = sim
        .call("deposit", RuntimeValue::Int(25))
        .await
        .expect("execute Pact `deposit` circuit as authorized owner");
    assert_eq!(res.result, RuntimeValue::Int(25));

    let (preimage, op_count) = build_preimage(&res, "deposit");
    let pi_skips = deposit
        .ir_source
        .check(&preimage)
        .expect("LIVE midnight-zkir 3.2.1 IrSource::check FAILED on Pact vault transcript!");
    assert_eq!(pi_skips.len(), op_count);
    assert!(pi_skips.iter().all(Option::is_none));

    // 3. Second deposit(17) accumulates counter to 42!
    let res2 = sim
        .call("deposit", RuntimeValue::Int(17))
        .await
        .expect("second deposit");
    assert_eq!(res2.result, RuntimeValue::Int(42));

    // 4. Forged caller supplying wrong secret key MUST be rejected by `enforce-guard`!
    let bad_witnesses = Arc::new(ScriptedWitnesses::new().with_const(
        "wit_guard_sk",
        RuntimeValue::Bytes(vec![0x99u8; 32]),
        RuntimeValue::Null,
    ));
    let bad_exec = Arc::new(IrExecutable::new(Arc::clone(&ir), bad_witnesses));
    let mut bad_sim = CircuitSimulator::deploy(bad_exec, RuntimeValue::Bytes(owner_id.to_vec()))
        .await
        .expect("deploy with bad witness host");
    let forged = bad_sim.call("deposit", RuntimeValue::Int(10)).await;
    assert!(forged.is_err(), "forged guard secret MUST be rejected");

    // 5. Privacy audit clean (0 MP001..MP005 findings!)
    let audit = audit_ir("shielded-vault", &ir, &StaticAuditOptions::default());
    assert!(
        audit.findings.is_empty(),
        "expected 0 privacy-audit findings, got: {:?}",
        audit.findings
    );

    // 6. Rust & TS SDK generation emits typed Constructor Args & Enum!
    let typed = typed_contract_ir(
        "shielded-vault",
        (*ir).clone(),
        ContentAddressedManifest::default(),
    )
    .expect("typed_contract_ir");
    let rust_sdk = emit(&typed, Lang::Rust).expect("emit Rust SDK");
    assert!(
        rust_sdk.source.contains("initial_owner"),
        "Rust SDK missing typed constructor arg:\n{}",
        rust_sdk.source
    );
    assert!(
        rust_sdk.source.contains("VaultMode") || rust_sdk.source.contains("vault_mode"),
        "Rust SDK missing vault_mode enum:\n{}",
        rust_sdk.source
    );
    assert!(rust_sdk.source.contains("fn deposit"));
    let ts_sdk = emit(&typed, Lang::Ts).expect("emit TS SDK");
    assert!(
        ts_sdk.source.contains("initial_owner"),
        "TS SDK missing typed constructor arg"
    );
    assert!(
        ts_sdk.source.contains("VaultMode") || ts_sdk.source.contains("vault_mode"),
        "TS SDK missing vault_mode enum:\n{}",
        ts_sdk.source
    );
    assert!(ts_sdk.source.contains("deposit("));
}

#[tokio::test]
async fn pact_owlid_suite_compiles_zkir_executes_and_generates_sdks() {
    for (name, bytes, expected_min_circuits) in [
        ("trust_registry", PACT_OWLID_TRUST_MPIR, 19usize),
        ("identity_registry", PACT_OWLID_IDENTITY_MPIR, 16usize),
        ("predicate_registry", PACT_OWLID_PREDICATE_MPIR, 14usize),
    ] {
        let ir = Arc::new(from_cbor_slice(bytes).unwrap_or_else(|e| panic!("decode {name}: {e}")));
        assert_eq!(ir.schema_version, 3, "{name} schema_version");
        assert_eq!(
            ir.frontend.as_ref().map(|f| &f.language),
            Some(&FrontendLanguage::Pact5),
            "{name} frontend"
        );
        let compiled = compile_contract_to_zkir(&ir)
            .unwrap_or_else(|e| panic!("compile {name} to ZKIR v3.2: {e}"));
        assert!(
            compiled.len() >= expected_min_circuits,
            "{name}: expected >= {expected_min_circuits} ZKIR circuits, got {}",
            compiled.len()
        );
        let artifacts = emit_contract_artifacts(&ir)
            .unwrap_or_else(|e| panic!("emit artifacts for {name}: {e}"));
        assert_eq!(artifacts.bzkir.len(), compiled.len());

        let typed = typed_contract_ir(name, (*ir).clone(), ContentAddressedManifest::default())
            .unwrap_or_else(|e| panic!("typed_contract_ir {name}: {e}"));
        let rust_sdk =
            emit(&typed, Lang::Rust).unwrap_or_else(|e| panic!("Rust SDK for {name}: {e}"));
        assert_ne!(rust_sdk.source, "");
        let ts_sdk = emit(&typed, Lang::Ts).unwrap_or_else(|e| panic!("TS SDK for {name}: {e}"));
        assert_ne!(ts_sdk.source, "");
    }

    // Live execution + ZKIR v3.2 IrSource::check on OwlID `trust_registry`!
    let trust_ir = Arc::new(from_cbor_slice(PACT_OWLID_TRUST_MPIR).expect("decode trust_registry"));
    let trust_compiled = compile_contract_to_zkir(&trust_ir).expect("compile trust_registry ZKIR");

    let owner_sk = [0x24u8; 32];
    let mut hasher = PersistentHashWriter::default();
    owner_sk.binary_repr(&mut hasher);
    let HashOutput(owner_id) = hasher.finalize();

    let witnesses = Arc::new(ScriptedWitnesses::new().with_const(
        "wit_guard_sk",
        RuntimeValue::Bytes(owner_sk.to_vec()),
        RuntimeValue::Null,
    ));
    let exec = Arc::new(IrExecutable::new(Arc::clone(&trust_ir), witnesses));
    let mut sim = CircuitSimulator::deploy(exec, RuntimeValue::Bytes(owner_id.to_vec()))
        .await
        .expect("deploy Pact OwlID trust_registry on Ledger 9");

    // Register an issuer on-chain and verify live ZKIR v3.2 IrSource::check!
    let issuer_pk = [0x11u8; 32];
    let issuer_name = [0x55u8; 32];
    let reg_res = sim
        .call(
            "register_issuer",
            RuntimeValue::Array(vec![
                RuntimeValue::Bytes(issuer_pk.to_vec()),
                RuntimeValue::Bytes(issuer_name.to_vec()),
            ]),
        )
        .await
        .expect("execute OwlID trust_registry::register_issuer");

    let (preimage, op_count) = build_preimage(&reg_res, "register_issuer");
    let reg_circuit = trust_compiled
        .get("register_issuer")
        .expect("register_issuer ZKIR");
    let skips = reg_circuit
        .ir_source
        .check(&preimage)
        .expect("LIVE midnight-zkir 3.2.1 IrSource::check FAILED on OwlID register_issuer!");
    assert_eq!(
        skips.iter().filter(|s| s.is_none()).count(),
        op_count,
        "executed impact count mismatch (skips={skips:?})"
    );

    // Query `is_trusted(issuer_pk)` -> true + ZKIR v3.2 check!
    let trusted_res = sim
        .call("is_trusted", RuntimeValue::Bytes(issuer_pk.to_vec()))
        .await
        .expect("execute OwlID trust_registry::is_trusted");
    assert_eq!(trusted_res.result, RuntimeValue::Bool(true));

    let (t_preimage, t_ops) = build_preimage(&trusted_res, "is_trusted");
    let t_skips = trust_compiled
        .get("is_trusted")
        .expect("is_trusted ZKIR")
        .ir_source
        .check(&t_preimage)
        .expect("LIVE midnight-zkir 3.2.1 IrSource::check FAILED on OwlID is_trusted!");
    assert_eq!(t_skips.len(), t_ops);
    assert!(t_skips.iter().all(Option::is_none));
}
