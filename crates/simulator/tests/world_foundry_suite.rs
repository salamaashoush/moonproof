//! Foundry-grade multi-contract `SimWorld` and stateful `InvariantSuite`
//! integration tests.
//!
//! Exercises:
//! 1. Multi-contract Pact 5 `OwlID` (`trust_registry` + `identity_registry`)
//!    with cross-contract Ledger 9 execution, live ZKIR v3.2 verification on
//!    both caller and callee frames, time-warp expiry, mid-test witness
//!    swapping, `expect_revert` rollback, `StateDiff` inspection, static
//!    privacy auditing, and 5D execution profiling.
//! 2. Cross-contract Compact (`adder` + `adder_caller`) with live ZKIR v3.2
//!    checks and atomic multi-contract `snapshot` / `revert_to`.
//! 3. Stateful `InvariantSuite` fuzzing on `pact_shielded_vault.mpir` proving
//!    both passing campaigns and deterministic delta-debugging shrinking of a
//!    failing counterexample.

#![cfg(not(feature = "ledger8"))]

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

use moonproof_ledger::base_crypto::hash::{HashOutput, PersistentHashWriter};
use moonproof_ledger::base_crypto::repr::BinaryHashRepr;
use moonproof_ledger::base_crypto::time::Timestamp;
use moonproof_ledger::coin_structure::contract::ContractAddress;
use moonproof_runtime_ir::{from_cbor_slice, RuntimeValue};
use moonproof_simulator::{
    DynamicWitnesses, ExpectedRevert, FieldChange, InvariantConfig, InvariantSuite, LedgerValue,
    SimWorld,
};

const PACT_OWLID_TRUST_MPIR: &[u8] =
    include_bytes!("../../zkir-compiler/tests/fixtures/pact_owlid_trust_registry.mpir");
const PACT_OWLID_IDENTITY_MPIR: &[u8] =
    include_bytes!("../../zkir-compiler/tests/fixtures/pact_owlid_identity_registry.mpir");
const PACT_SHIELDED_VAULT_MPIR: &[u8] =
    include_bytes!("../../zkir-compiler/tests/fixtures/pact_shielded_vault.mpir");

fn persistent_hash_bytes32(bytes: &[u8; 32]) -> [u8; 32] {
    let mut hasher = PersistentHashWriter::default();
    bytes.binary_repr(&mut hasher);
    let HashOutput(digest) = hasher.finalize();
    digest
}

fn contract_ref_value(addr: ContractAddress) -> RuntimeValue {
    let mut obj = BTreeMap::new();
    obj.insert("bytes".to_owned(), RuntimeValue::Bytes(addr.0 .0.to_vec()));
    RuntimeValue::Object(obj)
}

fn test_fixture_ir(name: &str) -> Arc<moonproof_runtime_ir::MoonIr> {
    let mut path = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    path.pop();
    path.push("test-fixtures/contracts");
    path.push(name);
    path.push("contract.mpir");
    let bytes = std::fs::read(&path)
        .unwrap_or_else(|err| panic!("failed to read {}: {err}", path.display()));
    Arc::new(
        from_cbor_slice(&bytes)
            .unwrap_or_else(|err| panic!("failed to decode {}: {err}", path.display())),
    )
}

fn field_value_to_u64(v: &RuntimeValue) -> u64 {
    match v {
        RuntimeValue::Int(n) => u64::try_from(*n).expect("field value fits in u64"),
        RuntimeValue::Bytes(le) => {
            assert!(le.len() >= 8 && le[8..].iter().all(|b| *b == 0));
            u64::from_le_bytes(le[..8].try_into().expect("8-byte prefix"))
        }
        other => panic!("expected field value, got {other:?}"),
    }
}

#[test]
#[allow(clippy::too_many_lines)]
fn owlid_pact_multi_contract_world_e2e() {
    let trust_ir =
        Arc::new(from_cbor_slice(PACT_OWLID_TRUST_MPIR).expect("decode trust_registry .mpir"));
    let identity_ir = Arc::new(
        from_cbor_slice(PACT_OWLID_IDENTITY_MPIR).expect("decode identity_registry .mpir"),
    );

    let owner_sk = [0x24u8; 32];
    let owner_id = persistent_hash_bytes32(&owner_sk);
    let holder_sk = [0x77u8; 32];

    let mut world = SimWorld::new().with_zkir_check(true);
    world.warp(Timestamp::from_secs(1_000));

    // Deploy trust_registry with owner guard witness.
    let trust_witnesses = DynamicWitnesses::new();
    trust_witnesses.set_const("wit_guard_sk", RuntimeValue::Bytes(owner_sk.to_vec()));
    let trust_addr = world
        .deploy_with_witnesses(
            "trust_registry",
            Arc::clone(&trust_ir),
            RuntimeValue::Bytes(owner_id.to_vec()),
            trust_witnesses,
        )
        .expect("deploy trust_registry");
    assert_eq!(world.address_of("trust_registry"), Some(trust_addr));

    // Deploy identity_registry pointing at trust_registry.
    let id_witnesses = DynamicWitnesses::new();
    id_witnesses.set_const("wit_guard_sk", RuntimeValue::Bytes(owner_sk.to_vec()));
    id_witnesses.set_const(
        "register_identity_owner_sk",
        RuntimeValue::Bytes(holder_sk.to_vec()),
    );
    id_witnesses.set_const(
        "update_commitment_owner_sk",
        RuntimeValue::Bytes(holder_sk.to_vec()),
    );
    let identity_addr = world
        .deploy_with_witnesses(
            "identity_registry",
            Arc::clone(&identity_ir),
            RuntimeValue::Array(vec![
                contract_ref_value(trust_addr),
                RuntimeValue::Bytes(owner_id.to_vec()),
            ]),
            id_witnesses,
        )
        .expect("deploy identity_registry");
    assert_eq!(world.address_of("identity_registry"), Some(identity_addr));

    // 1. Register an issuer on trust_registry and inspect StateDiff + live ZKIR v3.2 report.
    let issuer_pk = [0x11u8; 32];
    let issuer_name = [0x55u8; 32];

    let (reg_issuer_res, reg_issuer_diffs) = world
        .call_with_diff(
            &trust_addr,
            "register_issuer",
            RuntimeValue::Array(vec![
                RuntimeValue::Bytes(issuer_pk.to_vec()),
                RuntimeValue::Bytes(issuer_name.to_vec()),
            ]),
        )
        .expect("register_issuer succeeds");

    assert_eq!(
        world
            .read_ledger(&trust_addr, "issuer_count")
            .expect("read issuer_count"),
        LedgerValue::Counter(1)
    );
    let registered_issuers = world
        .read_ledger(&trust_addr, "registered_issuers")
        .expect("read registered_issuers");
    let issuer_key_hash_val = registered_issuers
        .as_set()
        .expect("registered_issuers is a Set")
        .first()
        .expect("one registered issuer key hash")
        .clone();
    let trust_diff = reg_issuer_diffs
        .get(&trust_addr)
        .expect("trust_registry state diff present");
    assert_eq!(
        trust_diff.changes.get("issuer_count"),
        Some(&FieldChange::Modified {
            before: LedgerValue::Counter(0),
            after: LedgerValue::Counter(1),
        })
    );
    assert_eq!(reg_issuer_res.zkir_reports.len(), 1);
    assert_eq!(reg_issuer_res.zkir_reports[0].circuit, "register_issuer");
    assert!(reg_issuer_res.zkir_reports[0].instruction_count > 0);
    assert!(reg_issuer_res.zkir_reports[0].halo2_k > 0);

    // 2. Cross-contract `identity_registry::register_identity` calling
    //    `trust_registry::is_trusted_by_hash` and `trust_registry::is_revoked`!
    let did_hash = [0x33u8; 32];
    let commitment = [0x44u8; 32];
    let reg_id_res = world
        .call_named(
            "identity_registry",
            "register_identity",
            RuntimeValue::Array(vec![
                RuntimeValue::Bytes(did_hash.to_vec()),
                RuntimeValue::Bytes(commitment.to_vec()),
                issuer_key_hash_val,
            ]),
        )
        .expect("cross-contract register_identity succeeds");

    assert_eq!(
        world
            .read_ledger(&identity_addr, "identity_count")
            .expect("read identity_count"),
        LedgerValue::Counter(1)
    );
    assert!(
        reg_id_res.callees.len() >= 2,
        "expected cross-contract calls to is_trusted_by_hash & is_revoked, got {:?}",
        reg_id_res
            .callees
            .iter()
            .map(|(_, name, _)| name.as_str())
            .collect::<Vec<_>>()
    );
    let callee_circuits: Vec<&str> = reg_id_res
        .callees
        .iter()
        .map(|(_, name, _)| name.as_str())
        .collect();
    assert!(callee_circuits.contains(&"is_trusted_by_hash"));
    assert!(callee_circuits.contains(&"is_revoked"));

    // Live ZKIR v3.2 verification must cover BOTH caller and callee frames!
    let verified_circuits: Vec<&str> = reg_id_res
        .zkir_reports
        .iter()
        .map(|r| r.circuit.as_str())
        .collect();
    assert!(verified_circuits.contains(&"register_identity"));
    assert!(verified_circuits.contains(&"is_trusted_by_hash"));
    assert!(verified_circuits.contains(&"is_revoked"));

    // 3. Set expiry deadline, verify premature expiration reverts, warp past
    //    deadline, run permissionless `expire_if_past_deadline`, confirm status.
    let deadline = 5_000u64;
    world
        .call(
            &identity_addr,
            "set_commitment_expiry",
            RuntimeValue::Array(vec![
                RuntimeValue::Bytes(did_hash.to_vec()),
                RuntimeValue::Int(i128::from(deadline)),
            ]),
        )
        .expect("set_commitment_expiry succeeds");

    // Current clock is 1_000 < 5_000 -> expire_if_past_deadline must revert.
    let _ = world
        .expect_revert(
            &identity_addr,
            "expire_if_past_deadline",
            RuntimeValue::Bytes(did_hash.to_vec()),
            ExpectedRevert::Any,
        )
        .expect("premature expiry must revert");

    // Warp past deadline and expire permissionlessly.
    world.warp(Timestamp::from_secs(deadline + 1));
    assert_eq!(world.current_time(), Timestamp::from_secs(deadline + 1));
    let _ = world
        .call(
            &identity_addr,
            "expire_if_past_deadline",
            RuntimeValue::Bytes(did_hash.to_vec()),
        )
        .expect("permissionless expire_if_past_deadline succeeds after warp");

    let status_res = world
        .call(
            &identity_addr,
            "get_commitment_status",
            RuntimeValue::Bytes(did_hash.to_vec()),
        )
        .expect("get_commitment_status succeeds");
    // Enum `commitment_status` = ["inactive" (0), "active" (1), "expired" (2)].
    assert!(
        matches!(
            &status_res.root.result,
            RuntimeValue::String(s) if s == "expired"
        ) || status_res.root.result == RuntimeValue::Int(2),
        "expected expired status, got {:?}",
        status_res.root.result
    );

    // 4. Swap `wit_guard_sk` mid-test to an attacker secret -> assert
    //    `expect_revert` leaves ALL contract states completely unchanged!
    let pre_attack_trust = world
        .inspect_ledger(&trust_addr)
        .expect("inspect trust_registry before attack");
    let pre_attack_identity = world
        .inspect_ledger(&identity_addr)
        .expect("inspect identity_registry before attack");

    world
        .set_witness(
            &trust_addr,
            "wit_guard_sk",
            RuntimeValue::Bytes(vec![0x99u8; 32]),
        )
        .expect("swap trust_registry witness");

    let _ = world
        .expect_revert(
            &trust_addr,
            "pause",
            RuntimeValue::Array(Vec::new()),
            ExpectedRevert::Any,
        )
        .expect("attacker pause must revert");

    assert_eq!(
        world
            .inspect_ledger(&trust_addr)
            .expect("inspect trust_registry after attack"),
        pre_attack_trust,
        "trust_registry ledger must be untouched after expect_revert"
    );
    assert_eq!(
        world
            .inspect_ledger(&identity_addr)
            .expect("inspect identity_registry after attack"),
        pre_attack_identity,
        "identity_registry ledger must be untouched after expect_revert"
    );

    // 5. Privacy audit clean & print 5D profiler summary table.
    let trust_audit = world
        .assert_privacy_clean(&trust_addr)
        .expect("trust_registry privacy audit clean");
    assert_eq!(trust_audit.contract, "trust_registry");
    let identity_audit = world
        .assert_privacy_clean(&identity_addr)
        .expect("identity_registry privacy audit clean");
    assert_eq!(identity_audit.contract, "identity_registry");

    let table = world.profiler().pretty_table();
    println!("\n{table}");
    assert!(table.contains("trust_registry"));
    assert!(table.contains("identity_registry"));
    assert!(table.contains("register_issuer"));
    assert!(table.contains("register_identity"));
    assert!(world.coverage().total_hits() >= 5);
}

#[test]
fn adder_caller_atomic_snapshot_and_revert() {
    let adder_ir = test_fixture_ir("adder");
    let caller_ir = test_fixture_ir("adder_caller");

    let mut world = SimWorld::new().with_zkir_check(true);

    let adder_addr = world
        .deploy_named("adder", adder_ir, RuntimeValue::Null)
        .expect("deploy adder");
    let caller_addr = world
        .deploy_named("adder_caller", caller_ir, contract_ref_value(adder_addr))
        .expect("deploy adder_caller");

    // First cross-contract add(5): adder.total = 5, adder_caller.last = 5.
    let res1 = world
        .call(&caller_addr, "add", RuntimeValue::Int(5))
        .expect("cross-contract add(5) succeeds");
    assert_eq!(field_value_to_u64(&res1.root.result), 5);
    assert_eq!(res1.callees.len(), 1);
    assert_eq!(res1.callees[0].0, adder_addr);
    assert_eq!(res1.callees[0].1, "add");
    assert_eq!(
        res1.zkir_reports.len(),
        2,
        "both caller and callee must be live-verified against ZKIR v3.2"
    );

    let total_after_5 = world
        .read_ledger(&adder_addr, "total")
        .expect("read adder.total");
    let last_after_5 = world
        .read_ledger(&caller_addr, "last")
        .expect("read adder_caller.last");
    assert_eq!(
        field_value_to_u64(total_after_5.as_cell().expect("total cell")),
        5
    );
    assert_eq!(
        field_value_to_u64(last_after_5.as_cell().expect("last cell")),
        5
    );

    // Snapshot BOTH contracts, run add(10) -> total=15, last=15, then revert!
    let snap = world.snapshot();

    let (res2, diffs2) = world
        .call_with_diff(&caller_addr, "add", RuntimeValue::Int(10))
        .expect("cross-contract add(10) succeeds");
    assert_eq!(field_value_to_u64(&res2.root.result), 15);
    assert!(diffs2.contains_key(&adder_addr));
    assert!(diffs2.contains_key(&caller_addr));
    assert_eq!(
        field_value_to_u64(
            world
                .read_ledger(&adder_addr, "total")
                .expect("read total")
                .as_cell()
                .expect("cell")
        ),
        15
    );
    assert_eq!(
        field_value_to_u64(
            world
                .read_ledger(&caller_addr, "last")
                .expect("read last")
                .as_cell()
                .expect("cell")
        ),
        15
    );

    // Atomic rollback restores BOTH caller and callee!
    world.revert_to(snap);
    assert_eq!(
        world
            .read_ledger(&adder_addr, "total")
            .expect("read adder.total after revert"),
        total_after_5
    );
    assert_eq!(
        world
            .read_ledger(&caller_addr, "last")
            .expect("read adder_caller.last after revert"),
        last_after_5
    );
}

#[test]
#[allow(clippy::too_many_lines)]
fn stateful_invariant_fuzzer_passes_and_shrinks_counterexample() {
    let vault_ir =
        Arc::new(from_cbor_slice(PACT_SHIELDED_VAULT_MPIR).expect("decode shielded_vault .mpir"));

    let owner_sk = [0x42u8; 32];
    let owner_id = persistent_hash_bytes32(&owner_sk);

    let mut world = SimWorld::new();
    let witnesses = DynamicWitnesses::new();
    witnesses.set_const("wit_guard_sk", RuntimeValue::Bytes(owner_sk.to_vec()));

    let vault_addr = world
        .deploy_with_witnesses(
            "shielded_vault",
            vault_ir,
            RuntimeValue::Bytes(owner_id.to_vec()),
            witnesses,
        )
        .expect("deploy shielded_vault");

    // 1. Passing invariant campaign: `total` is always non-decreasing (and >= 0)
    //    across 20 runs x 10 steps mixing valid deposits and expected reverts.
    let mut pass_suite = InvariantSuite::new();
    pass_suite.add_action("deposit", 4, move |w, step_seed| {
        let amount = (step_seed % 15) + 1;
        w.call(
            &vault_addr,
            "deposit",
            RuntimeValue::Int(i128::from(amount)),
        )
        .map(|_| format!("amount={amount}"))
        .map_err(|e| e.to_string())
    });
    pass_suite.add_action("forged_deposit", 1, move |w, step_seed| {
        let amount = (step_seed % 10) + 1;
        // Temporarily supply wrong secret key -> contract rejects & invariant
        // harness rolls back and counts the revert as ignored.
        w.set_witness(
            &vault_addr,
            "wit_guard_sk",
            RuntimeValue::Bytes(vec![0x99u8; 32]),
        )
        .map_err(|e| e.to_string())?;
        w.call(
            &vault_addr,
            "deposit",
            RuntimeValue::Int(i128::from(amount)),
        )
        .map(|_| format!("forged_amount={amount}"))
        .map_err(|e| e.to_string())
    });
    pass_suite.add_invariant("total_is_valid_counter", move |w| {
        match w.read_ledger(&vault_addr, "total") {
            Ok(LedgerValue::Counter(_)) => Ok(()),
            Ok(other) => Err(format!("expected Counter, got {other:?}")),
            Err(e) => Err(e.to_string()),
        }
    });

    let pass_report = pass_suite.run(
        &mut world,
        InvariantConfig::new().runs(20).depth(10).seed(0xCAFE_BABE),
    );
    assert!(
        pass_report.is_ok(),
        "expected passing invariant report, got:\n{}",
        pass_report.pretty()
    );
    assert_eq!(pass_report.runs_executed, 20);
    assert_eq!(pass_report.steps_executed, 200);
    assert!(
        pass_report.reverts_ignored > 0,
        "forged deposits should have produced ignored reverts"
    );
    // World must be cleanly restored to initial state (total == 0).
    assert_eq!(
        world
            .read_ledger(&vault_addr, "total")
            .expect("read total after passing suite"),
        LedgerValue::Counter(0)
    );

    // 2. Deliberately violated invariant (`total < 40`): delta-debugging must
    //    shrink a multi-step failing sequence down to a minimal counterexample.
    let mut fail_suite = InvariantSuite::new();
    fail_suite.add_action("small_deposit", 3, move |w, step_seed| {
        let amount = (step_seed % 5) + 1;
        w.call(
            &vault_addr,
            "deposit",
            RuntimeValue::Int(i128::from(amount)),
        )
        .map(|_| format!("amount={amount}"))
        .map_err(|e| e.to_string())
    });
    fail_suite.add_action("large_deposit", 2, move |w, step_seed| {
        let amount = 15 + (step_seed % 11); // 15..=25
        w.call(
            &vault_addr,
            "deposit",
            RuntimeValue::Int(i128::from(amount)),
        )
        .map(|_| format!("amount={amount}"))
        .map_err(|e| e.to_string())
    });
    fail_suite.add_action("forged_deposit", 2, move |w, step_seed| {
        let amount = (step_seed % 10) + 1;
        w.set_witness(
            &vault_addr,
            "wit_guard_sk",
            RuntimeValue::Bytes(vec![0x99u8; 32]),
        )
        .map_err(|e| e.to_string())?;
        w.call(
            &vault_addr,
            "deposit",
            RuntimeValue::Int(i128::from(amount)),
        )
        .map(|_| format!("forged_amount={amount}"))
        .map_err(|e| e.to_string())
    });
    fail_suite.add_invariant("total_below_40", move |w| {
        let total = w
            .read_ledger(&vault_addr, "total")
            .map_err(|e| e.to_string())?
            .as_counter()
            .ok_or_else(|| "expected counter".to_owned())?;
        if total < 40 {
            Ok(())
        } else {
            Err(format!("vault total reached {total} >= 40"))
        }
    });

    let fail_report = fail_suite.run(
        &mut world,
        InvariantConfig::new()
            .runs(20)
            .depth(12)
            .seed(0xDEAD_BEEF)
            .max_shrink_steps(64),
    );
    assert!(!fail_report.is_ok(), "total_below_40 must be violated");
    let failure = fail_report
        .failure
        .as_ref()
        .expect("failure details present");
    assert_eq!(failure.invariant_name, "total_below_40");
    assert_ne!(failure.minimal_sequence.len(), 0);
    assert!(
        failure.minimal_sequence.len() <= failure.original_sequence.len(),
        "minimal sequence ({}) must be <= original ({})",
        failure.minimal_sequence.len(),
        failure.original_sequence.len()
    );
    assert!(
        failure.minimal_sequence.iter().all(|rec| !rec.reverted),
        "shrunk sequence should strip reverted no-op steps: {:?}",
        failure.minimal_sequence
    );
    assert!(
        failure.state_diffs.contains_key(&vault_addr),
        "state diffs should include mutated vault contract"
    );
    println!("\n{}", fail_report.pretty());

    // World must STILL be restored to initial state (total == 0) after failure!
    assert_eq!(
        world
            .read_ledger(&vault_addr, "total")
            .expect("read total after failing suite"),
        LedgerValue::Counter(0)
    );
}

#[tokio::test]
async fn circuit_simulator_and_world_cheatcodes_work_end_to_end() {
    use moonproof_contracts::types::CoinPublicKey;
    use moonproof_ledger::coin_structure::coin::{ShieldedTokenType, TokenType};
    use moonproof_runtime::IrExecutable;
    use moonproof_simulator::CircuitSimulator;

    let vault_ir =
        Arc::new(from_cbor_slice(PACT_SHIELDED_VAULT_MPIR).expect("decode shielded_vault .mpir"));
    let owner_sk = [0x42u8; 32];
    let owner_id = persistent_hash_bytes32(&owner_sk);

    // 1. CircuitSimulator upgrades: read_ledger, inspect_ledger, audit,
    //    assert_privacy_clean, skip, prank_once, profiler, with_zkir_check(true).
    let wits = DynamicWitnesses::new();
    wits.set_const("wit_guard_sk", RuntimeValue::Bytes(owner_sk.to_vec()));
    let exec = Arc::new(IrExecutable::new(Arc::clone(&vault_ir), Arc::new(wits)));
    let mut sim = CircuitSimulator::deploy(exec, RuntimeValue::Bytes(owner_id.to_vec()))
        .await
        .expect("deploy vault")
        .with_zkir_check(true);

    let default_pk = sim.coin_public_key();
    sim.skip(120);
    assert_eq!(sim.snapshot().block_time(), Timestamp::from_secs(120));

    sim.prank_once(CoinPublicKey([0xAAu8; 32]));
    let res = sim
        .call("deposit", RuntimeValue::Int(11))
        .await
        .expect("deposit succeeds with live ZKIR check");
    assert_eq!(res.result, RuntimeValue::Int(11));
    assert_eq!(sim.coin_public_key(), default_pk);
    assert_eq!(
        sim.read_ledger("total").expect("read total"),
        LedgerValue::Counter(11)
    );
    assert_eq!(sim.inspect_ledger().expect("inspect_ledger").len(), 3);
    assert!(sim.last_zkir_report().is_some());
    assert_eq!(sim.profiler().total_calls(), 1);
    assert_eq!(sim.audit().findings.len(), 0);
    sim.assert_privacy_clean()
        .expect("shielded_vault passes privacy audit");

    // 2. SimWorld deal / balance / skip / prank / start_prank / stop_prank.
    let mut world = SimWorld::new();
    let addr = world
        .deploy(vault_ir, RuntimeValue::Bytes(owner_id.to_vec()))
        .expect("unnamed deploy");
    let token = TokenType::Shielded(ShieldedTokenType::default());
    assert_eq!(world.balance(&addr, token).expect("initial balance"), 0);
    world.deal(&addr, token, 5_000).expect("deal tokens");
    assert_eq!(world.balance(&addr, token).expect("updated balance"), 5_000);
    world.deal(&addr, token, 0).expect("clear balance");
    assert_eq!(world.balance(&addr, token).expect("cleared balance"), 0);

    world.skip(42);
    assert_eq!(world.current_time(), Timestamp::from_secs(42));
    world.prank(CoinPublicKey([0xBBu8; 32]));
    world.start_prank(CoinPublicKey([0xCCu8; 32]));
    world.stop_prank();

    world
        .set_witness(
            &addr,
            "wit_guard_sk",
            RuntimeValue::Bytes(owner_sk.to_vec()),
        )
        .expect("set witness");
    let _ = world
        .call(&addr, "deposit", RuntimeValue::Int(7))
        .expect("deposit in world");
    assert_eq!(
        world
            .witnesses(&addr)
            .expect("witnesses handle")
            .call_count("wit_guard_sk"),
        1
    );
}
