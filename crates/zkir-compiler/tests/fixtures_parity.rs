//! 16/16 Compact test-fixture parity integration tests.
//!
//! Loads every `crates/test-fixtures/contracts/*/contract.mpir` fixture,
//! compiles all exported proof circuits to ZKIR v3.2, verifies artifact
//! emission, and checks live execution transcripts of `members` (`join`,
//! `prove`) and `predicate_registry` (`attestAgeGte`, `attestResidencyIn`,
//! `attestNationalityIn`) against `midnight-zkir 3.2.1` `IrSource::check`.

#![cfg(not(feature = "ledger8"))]

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

use moonproof_ledger::base_crypto::fab::AlignedValue;
use moonproof_ledger::base_crypto::hash::{HashOutput, PersistentHashWriter};
use moonproof_ledger::base_crypto::repr::BinaryHashRepr;
use moonproof_ledger::onchain_runtime::ops::Op;
use moonproof_ledger::onchain_runtime::result_mode::ResultModeVerify;
use moonproof_ledger::transient_crypto::curve::Fr;
use moonproof_ledger::transient_crypto::fab::ValueReprAlignedValue;
use moonproof_ledger::transient_crypto::hash::{
    degrade_to_transient, transient_commit, transient_hash,
};
use moonproof_ledger::transient_crypto::merkle_tree::{MerkleTree, leaf_hash};
use moonproof_ledger::transient_crypto::proofs::{KeyLocation, ProofPreimage, Zkir as _};
use moonproof_ledger::transient_crypto::repr::FieldRepr;
use moonproof_runtime::{ExecuteCircuitResult, IrExecutable, ScriptedWitnesses};
use moonproof_runtime_ir::{RuntimeValue, from_cbor_slice};
use moonproof_simulator::CircuitSimulator;
use moonproof_zkir_compiler::{
    compile_circuit_to_zkir_json, compile_contract_to_zkir, emit_contract_artifacts_from_compiled,
};

fn fixtures_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("test-fixtures")
        .join("contracts")
}

fn load_fixture_ir(name: &str) -> moonproof_runtime_ir::MoonIr {
    let bytes = std::fs::read(fixtures_root().join(name).join("contract.mpir"))
        .unwrap_or_else(|e| panic!("read {name}/contract.mpir: {e}"));
    from_cbor_slice(&bytes).unwrap_or_else(|e| panic!("decode {name}/contract.mpir: {e}"))
}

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

fn merkle_path_value(leaf: [u8; 32], steps: Vec<(Fr, bool)>) -> RuntimeValue {
    let mut root = BTreeMap::new();
    root.insert("leaf".to_owned(), RuntimeValue::Bytes(leaf.to_vec()));
    let path: Vec<RuntimeValue> = steps
        .into_iter()
        .map(|(sib, goes_left)| {
            let mut sib_obj = BTreeMap::new();
            sib_obj.insert("field".to_owned(), RuntimeValue::Bytes(sib.as_le_bytes()));
            let mut step = BTreeMap::new();
            step.insert("sibling".to_owned(), RuntimeValue::Object(sib_obj));
            step.insert("goes_left".to_owned(), RuntimeValue::Bool(goes_left));
            RuntimeValue::Object(step)
        })
        .collect();
    root.insert("path".to_owned(), RuntimeValue::Array(path));
    RuntimeValue::Object(root)
}

#[test]
fn all_16_compact_fixtures_compile_to_zkir_v32() {
    let root = fixtures_root();
    let mut entries: Vec<_> = std::fs::read_dir(&root)
        .expect("read test-fixtures/contracts")
        .filter_map(Result::ok)
        .filter(|e| e.path().join("contract.mpir").is_file())
        .collect();
    entries.sort_by_key(std::fs::DirEntry::file_name);
    assert_eq!(entries.len(), 16, "expected 16 contract fixtures");

    let mut total_circuits = 0usize;
    let mut total_instrs = 0usize;

    for entry in &entries {
        let name = entry.file_name().to_string_lossy().into_owned();
        let ir = load_fixture_ir(&name);
        let expected_exported = ir.circuits.iter().filter(|c| c.exported && c.proof).count();

        let compiled = compile_contract_to_zkir(&ir)
            .unwrap_or_else(|e| panic!("fixture `{name}` failed ZKIR compilation: {e}"));
        assert_eq!(
            compiled.len(),
            expected_exported,
            "fixture `{name}` exported proof circuit count mismatch"
        );

        let artifacts = emit_contract_artifacts_from_compiled(&ir, &compiled, None)
            .unwrap_or_else(|e| panic!("fixture `{name}` failed artifact emission: {e}"));
        assert_eq!(artifacts.zkir_json.len(), compiled.len());
        assert_eq!(artifacts.bzkir.len(), compiled.len());
        assert!(
            artifacts
                .manifest_json
                .contains("\"manifest-version\": \"1\"")
        );

        for (cname, c) in &compiled {
            let instr_count = c.zkir_json["instructions"].as_array().map_or(0, Vec::len);
            let k = c.ir_source.k();
            eprintln!("OK   {name}::{cname} -> {instr_count} instrs, k={k}");
            total_circuits += 1;
            total_instrs += instr_count;
        }
    }

    // Exported-first lookup: `predicate_registry` has both an exported `owner`
    // circuit and an internal helper; `compile_circuit_to_zkir_json` must select
    // the exported `owner` circuit.
    let pred_ir = load_fixture_ir("predicate_registry");
    let owner_json =
        compile_circuit_to_zkir_json(&pred_ir, "owner").expect("compile predicate_registry::owner");
    assert_eq!(owner_json["outputs"].as_array().map(Vec::len), Some(5));

    eprintln!(
        "SUMMARY: {}/{} fixtures ok, {total_circuits} circuits, {total_instrs} total instrs",
        entries.len(),
        entries.len()
    );
}

#[tokio::test]
async fn members_join_and_prove_pass_live_ir_source_check() {
    let ir = Arc::new(load_fixture_ir("members"));
    let compiled = compile_contract_to_zkir(&ir).expect("compile members to ZKIR v3.2");
    let join_zkir = compiled.get("join").expect("members::join");
    let prove_zkir = compiled.get("prove").expect("members::prove");

    let member = [0x42u8; 32];
    let lh = leaf_hash(&ValueReprAlignedValue(AlignedValue::from(member)));
    let tree = MerkleTree::<(), moonproof_ledger::Db>::blank(10)
        .try_update_hash(0, lh, ())
        .expect("insert leaf 0")
        .rehash();
    let path = tree
        .path_for_leaf(0, member)
        .expect("merkle path for leaf 0");
    let steps: Vec<(Fr, bool)> = path
        .path
        .iter()
        .map(|entry| (entry.sibling.0, entry.goes_left))
        .collect();
    let path_val = merkle_path_value(member, steps);

    let witnesses =
        Arc::new(ScriptedWitnesses::new().with_const("membership", path_val, RuntimeValue::Null));
    let exec = Arc::new(IrExecutable::new(Arc::clone(&ir), witnesses));
    let mut sim = CircuitSimulator::deploy(exec, RuntimeValue::Null)
        .await
        .expect("deploy members contract");

    // 1. `join(member)` -> passes live `midnight-zkir 3.2.1 IrSource::check`.
    let join_res = sim
        .call("join", RuntimeValue::Bytes(member.to_vec()))
        .await
        .expect("execute members::join");
    let (join_preimage, join_ops) = build_preimage(&join_res, "join");
    let join_skips = join_zkir
        .ir_source
        .check(&join_preimage)
        .expect("LIVE midnight-zkir 3.2.1 IrSource::check FAILED on members::join!");
    assert_eq!(join_skips.len(), join_ops);
    assert!(join_skips.iter().all(Option::is_none));

    // 2. `prove(member)` -> passes live `midnight-zkir 3.2.1 IrSource::check`.
    let prove_res = sim
        .call("prove", RuntimeValue::Bytes(member.to_vec()))
        .await
        .expect("execute members::prove");
    let (prove_preimage, prove_ops) = build_preimage(&prove_res, "prove");
    let prove_skips = prove_zkir
        .ir_source
        .check(&prove_preimage)
        .expect("LIVE midnight-zkir 3.2.1 IrSource::check FAILED on members::prove!");
    assert_eq!(prove_skips.len(), prove_ops);
    assert!(prove_skips.iter().all(Option::is_none));
}

#[tokio::test]
#[allow(clippy::too_many_lines)]
async fn predicate_registry_attest_circuits_pass_live_ir_source_check() {
    let ir = Arc::new(load_fixture_ir("predicate_registry"));
    let compiled = compile_contract_to_zkir(&ir).expect("compile predicate_registry to ZKIR v3.2");

    let country = [0x11u8; 32];
    let verifier_id = [0x22u8; 32];
    let root_hash_age = [0x33u8; 32];
    let root_hash_res = [0x44u8; 32];
    let root_hash_nat = [0x55u8; 32];

    // Build a depth-8 Merkle path and compute its exact root digest + setHash.
    let steps: Vec<(Fr, bool)> = (0..8).map(|i| (Fr::from(100u64 + i), i % 2 == 0)).collect();
    let lh = leaf_hash(&ValueReprAlignedValue(AlignedValue::from(country)));
    let mut acc = degrade_to_transient(lh);
    for &(sib, goes_left) in &steps {
        acc = if goes_left {
            transient_hash(&[acc, sib])
        } else {
            transient_hash(&[sib, acc])
        };
    }
    let root_bytes: [u8; 32] = acc.as_le_bytes().try_into().expect("Fr LE bytes len 32");
    let pair_av = AlignedValue::concat([
        &AlignedValue::from(verifier_id),
        &AlignedValue::from(root_bytes),
    ]);
    let mut hasher = PersistentHashWriter::default();
    ValueReprAlignedValue(pair_av).binary_repr(&mut hasher);
    let HashOutput(set_hash) = hasher.finalize();

    let path_val = merkle_path_value(country, steps);
    let witnesses = Arc::new(
        ScriptedWitnesses::new()
            .with_const("ageValue", RuntimeValue::Int(25), RuntimeValue::Null)
            .with_const(
                "residentCountry",
                RuntimeValue::Bytes(country.to_vec()),
                RuntimeValue::Null,
            )
            .with_const(
                "nationalityCode",
                RuntimeValue::Bytes(country.to_vec()),
                RuntimeValue::Null,
            )
            .with_const(
                "verifierIdHash",
                RuntimeValue::Bytes(verifier_id.to_vec()),
                RuntimeValue::Null,
            )
            .with_const("allowedCountryPath", path_val, RuntimeValue::Null),
    );

    let mut right_addr = BTreeMap::new();
    right_addr.insert("bytes".to_owned(), RuntimeValue::Bytes(vec![0u8; 32]));
    let mut owner_either = BTreeMap::new();
    owner_either.insert("is_left".to_owned(), RuntimeValue::Bool(true));
    owner_either.insert("left".to_owned(), RuntimeValue::Bytes(vec![0x01u8; 32]));
    owner_either.insert("right".to_owned(), RuntimeValue::Object(right_addr));

    let exec = Arc::new(IrExecutable::new(Arc::clone(&ir), witnesses));
    let mut sim = CircuitSimulator::deploy(exec, RuntimeValue::Object(owner_either))
        .await
        .expect("deploy predicate_registry contract");

    // 1. `attestAgeGte(rootHash, 18)`
    let mut age_args = BTreeMap::new();
    age_args.insert(
        "rootHash".to_owned(),
        RuntimeValue::Bytes(root_hash_age.to_vec()),
    );
    age_args.insert("threshold".to_owned(), RuntimeValue::Int(18));
    let age_res = sim
        .call("attestAgeGte", RuntimeValue::Object(age_args))
        .await
        .expect("execute predicate_registry::attestAgeGte");
    let (age_preimage, age_ops) = build_preimage(&age_res, "attestAgeGte");
    let age_skips = compiled
        .get("attestAgeGte")
        .expect("attestAgeGte ZKIR")
        .ir_source
        .check(&age_preimage)
        .expect("LIVE midnight-zkir 3.2.1 IrSource::check FAILED on attestAgeGte!");
    assert_eq!(age_skips.iter().filter(|s| s.is_none()).count(), age_ops);

    // 2. `attestResidencyIn(rootHash, setHash)`
    let mut res_args = BTreeMap::new();
    res_args.insert(
        "rootHash".to_owned(),
        RuntimeValue::Bytes(root_hash_res.to_vec()),
    );
    res_args.insert("setHash".to_owned(), RuntimeValue::Bytes(set_hash.to_vec()));
    let res_out = sim
        .call("attestResidencyIn", RuntimeValue::Object(res_args))
        .await
        .expect("execute predicate_registry::attestResidencyIn");
    let (res_preimage, res_ops) = build_preimage(&res_out, "attestResidencyIn");
    let res_skips = compiled
        .get("attestResidencyIn")
        .expect("attestResidencyIn ZKIR")
        .ir_source
        .check(&res_preimage)
        .expect("LIVE midnight-zkir 3.2.1 IrSource::check FAILED on attestResidencyIn!");
    assert_eq!(res_skips.iter().filter(|s| s.is_none()).count(), res_ops);

    // 3. `attestNationalityIn(rootHash, setHash)`
    let mut nat_args = BTreeMap::new();
    nat_args.insert(
        "rootHash".to_owned(),
        RuntimeValue::Bytes(root_hash_nat.to_vec()),
    );
    nat_args.insert("setHash".to_owned(), RuntimeValue::Bytes(set_hash.to_vec()));
    let nat_out = sim
        .call("attestNationalityIn", RuntimeValue::Object(nat_args))
        .await
        .expect("execute predicate_registry::attestNationalityIn");
    let (nat_preimage, nat_ops) = build_preimage(&nat_out, "attestNationalityIn");
    let nat_skips = compiled
        .get("attestNationalityIn")
        .expect("attestNationalityIn ZKIR")
        .ir_source
        .check(&nat_preimage)
        .expect("LIVE midnight-zkir 3.2.1 IrSource::check FAILED on attestNationalityIn!");
    assert_eq!(nat_skips.iter().filter(|s| s.is_none()).count(), nat_ops);
}
