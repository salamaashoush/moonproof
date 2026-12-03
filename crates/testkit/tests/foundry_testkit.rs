//! Foundry-grade testkit integration tests covering all six canonical
//! capabilities consolidated onto `Chain` and `ContractChain`:
//!
//! 1. Live ZKIR v3.2 verification (`set_zkir_check(true)`) across single and
//!    cross-contract call trees.
//! 2. Layered dynamic witnesses (`set_witness`, `set_witness_with_state`,
//!    `set_witness_sequence`, `remove_witness`, `clear_witnesses`,
//!    `snapshot_witnesses`, `revert_witnesses`, `witness_calls`,
//!    `clear_witness_log`) composing cleanly with host callbacks and chain
//!    snapshots.
//! 3. Structured per-contract state diffs (`call_with_diff`, `diff_since`,
//!    `CallOutcome::state_diffs`, `inspect_all_ledgers`).
//! 4. Static `MP001`–`MP005` privacy auditing (`static_audit`,
//!    `assert_privacy_clean`) on `Artifact`, `Chain`, and `ContractChain`.
//! 5. Execution profiling (`profiler_summary`, `profiler_table`,
//!    `profiler_json`, `reset_profiler`), cheatcodes (`warp`, `deal`, `prank`,
//!    `start_prank`, `stop_prank`), and `with_snapshot`.
//! 6. Chain-agnostic invariant fuzzing + delta-debugging shrinking via both
//!    `ChainInvariantSession` (pull-stepper) and `Chain::invariants()` (Rust
//!    async builder).

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::Arc;

use moonproof_ledger::base_crypto::hash::{HashOutput, PersistentHashWriter};
use moonproof_ledger::base_crypto::repr::BinaryHashRepr;
use moonproof_runtime::ir::error::Result as IrResult;
use moonproof_runtime::witnesses::{WitnessResult, Witnesses};
use moonproof_runtime_ir::ir::{
    CircuitBody, Expression, MoonIr, Statement, TypeDescriptor, Witness,
};
use moonproof_testkit::{
    Account, Artifact, AuditRule, Chain, ChainInvariantSession, ContractChain, FieldChange, Holder,
    HostInvariantStep, InvariantConfig, LedgerValue, RuntimeValue, Token,
};

const PACT_SHIELDED_VAULT_MPIR: &[u8] =
    include_bytes!("../../zkir-compiler/tests/fixtures/pact_shielded_vault.mpir");

fn fixture(name: &str) -> Artifact {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../test-fixtures/contracts")
        .join(name);
    Artifact::from_dir(name, &dir).expect("fixture loads")
}

fn alice() -> Account {
    Account::named(None, "alice").expect("alice account")
}

fn bob() -> Account {
    Account::named(None, "bob").expect("bob account")
}

fn contract_ref(address: [u8; 32]) -> RuntimeValue {
    RuntimeValue::Object(
        [("bytes".to_owned(), RuntimeValue::Bytes(address.to_vec()))]
            .into_iter()
            .collect(),
    )
}

fn persistent_hash_bytes32(bytes: &[u8; 32]) -> [u8; 32] {
    let mut hasher = PersistentHashWriter::default();
    bytes.binary_repr(&mut hasher);
    let HashOutput(digest) = hasher.finalize();
    digest
}

#[derive(Debug)]
struct NoWitnesses;

impl Witnesses for NoWitnesses {
    fn invoke(
        &self,
        name: &str,
        _args: &RuntimeValue,
        _private: &RuntimeValue,
    ) -> IrResult<WitnessResult> {
        panic!("unexpected fallback witness `{name}`")
    }
}

/// Host fallback witness for `registry`: returns the current integer private
/// state and increments it by 1.
#[derive(Debug)]
struct LocalCount;

impl Witnesses for LocalCount {
    fn invoke(
        &self,
        name: &str,
        _args: &RuntimeValue,
        private: &RuntimeValue,
    ) -> IrResult<WitnessResult> {
        assert_eq!(name, "localCount");
        let RuntimeValue::Int(count) = private else {
            panic!("expected integer private state, got {private:?}");
        };
        Ok(WitnessResult {
            observed: RuntimeValue::Int(*count),
            next_private_state: RuntimeValue::Int(count + 1),
        })
    }
}

/// Host fallback witness for `timelock`: returns and increments a nonce.
#[derive(Debug)]
struct NextNonce;

impl Witnesses for NextNonce {
    fn invoke(
        &self,
        name: &str,
        _args: &RuntimeValue,
        private: &RuntimeValue,
    ) -> IrResult<WitnessResult> {
        assert_eq!(name, "nextNonce");
        let RuntimeValue::Int(nonce) = private else {
            panic!("expected integer nonce, got {private:?}");
        };
        Ok(WitnessResult {
            observed: RuntimeValue::Int(*nonce),
            next_private_state: RuntimeValue::Int(nonce + 1),
        })
    }
}

fn dummy_shielded_coin(value: u128) -> RuntimeValue {
    let mut obj = BTreeMap::new();
    obj.insert("nonce".to_owned(), RuntimeValue::Bytes(vec![0x11; 32]));
    obj.insert("color".to_owned(), RuntimeValue::Bytes(vec![0x22; 32]));
    obj.insert(
        "value".to_owned(),
        RuntimeValue::Int(i128::try_from(value).unwrap()),
    );
    RuntimeValue::Object(obj)
}

// =========================================================================
// 1. Live ZKIR v3.2 verification on root and cross-contract callees
// =========================================================================

#[cfg(all(feature = "zkir-check", not(feature = "ledger8")))]
#[tokio::test]
async fn live_zkir_check_verifies_single_and_cross_contract_calls() {
    let chain = Chain::simulator();
    assert!(!chain.zkir_check_enabled());
    chain.set_zkir_check(true).expect("enable zkir_check");
    assert!(chain.zkir_check_enabled());

    let alice = alice();
    let adder = chain
        .deploy(
            &fixture("adder"),
            RuntimeValue::Null,
            Arc::new(NoWitnesses),
            RuntimeValue::Null,
            &alice,
        )
        .await
        .expect("deploy adder");
    let Holder::Contract(adder_addr) = chain.holder(adder).await.expect("adder holder") else {
        panic!("expected contract holder");
    };

    let caller = chain
        .deploy(
            &fixture("adder_caller"),
            contract_ref(adder_addr),
            Arc::new(NoWitnesses),
            RuntimeValue::Null,
            &alice,
        )
        .await
        .expect("deploy adder_caller");

    // Direct call verified with live ZKIR v3.2.
    let direct = chain
        .call(adder, "add", RuntimeValue::Int(5), &alice)
        .await
        .expect("verified direct call");
    assert_eq!(direct.zkir_reports.len(), 1);
    assert_eq!(direct.zkir_reports[0].circuit, "add");
    assert!(direct.zkir_reports[0].instruction_count > 0);
    assert!(direct.zkir_reports[0].halo2_k > 0);

    // Cross-contract call verifies BOTH `adder_caller::add` and callee `adder::add`.
    let cross = chain
        .call(caller, "add", RuntimeValue::Int(7), &alice)
        .await
        .expect("verified cross-contract call");
    assert_eq!(cross.calls.len(), 1);
    assert_eq!(cross.zkir_reports.len(), 2);
    assert_eq!(cross.zkir_reports[0].circuit, "add");
    assert_eq!(cross.zkir_reports[1].circuit, "add");
    assert!(cross.zkir_reports.iter().all(|r| r.instruction_count > 0));
    assert!(cross.zkir_reports.iter().all(|r| r.halo2_k > 0));

    // Profiler captures ZKIR instruction counts and Halo2 k for both contracts.
    let summary = chain.profiler_summary().await;
    assert_eq!(summary.len(), 2);
    assert!(summary.iter().all(|p| p.zkir_instructions.is_some()));
    assert!(summary.iter().all(|p| p.halo2_k.is_some()));

    // Disabling zkir_check leaves `zkir_reports` empty again.
    chain.set_zkir_check(false).expect("disable zkir_check");
    assert!(!chain.zkir_check_enabled());
    let unchecked = chain
        .call(adder, "add", RuntimeValue::Int(1), &alice)
        .await
        .expect("unchecked call");
    assert_eq!(unchecked.zkir_reports.len(), 0);
}

// =========================================================================
// 2. LayeredWitnesses: dynamic overrides + fallback + snapshot/revert + log
// =========================================================================

#[tokio::test]
#[allow(clippy::too_many_lines)]
async fn layered_witnesses_compose_overrides_fallback_snapshots_and_logs() {
    let chain = Chain::simulator();
    let alice = alice();
    let id = chain
        .deploy(
            &fixture("registry"),
            RuntimeValue::Null,
            Arc::new(LocalCount),
            RuntimeValue::Int(10),
            &alice,
        )
        .await
        .expect("deploy registry");

    // 1. No override configured -> falls back to host `LocalCount` AND logs call!
    let r1 = chain
        .call(id, "incrementBy", RuntimeValue::Int(2), &alice)
        .await
        .expect("fallback call");
    assert_eq!(r1.result, RuntimeValue::Int(10));
    assert_eq!(
        chain.private_state(id).await.unwrap(),
        RuntimeValue::Int(11)
    );
    let calls = chain.witness_calls(id).await.unwrap();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].name, "localCount");
    assert_eq!(calls[0].observed, RuntimeValue::Int(10));
    assert_eq!(calls[0].next_private_state, RuntimeValue::Int(11));

    // 2. Constant override supersedes host callback while preserving private state.
    chain
        .set_witness(id, "localCount", RuntimeValue::Int(777))
        .await
        .unwrap();
    let r2 = chain
        .call(id, "incrementBy", RuntimeValue::Int(2), &alice)
        .await
        .expect("const override call");
    assert_eq!(r2.result, RuntimeValue::Int(777));
    assert_eq!(
        chain.private_state(id).await.unwrap(),
        RuntimeValue::Int(11)
    );

    // 3. `set_witness_with_state` rotates private state explicitly.
    chain
        .set_witness_with_state(
            id,
            "localCount",
            RuntimeValue::Int(888),
            RuntimeValue::Int(50),
        )
        .await
        .unwrap();
    let r3 = chain
        .call(id, "incrementBy", RuntimeValue::Int(1), &alice)
        .await
        .expect("const_with_state call");
    assert_eq!(r3.result, RuntimeValue::Int(888));
    assert_eq!(
        chain.private_state(id).await.unwrap(),
        RuntimeValue::Int(50)
    );

    // 4. Scripted sequence + witness snapshot/revert restores sequence cursor and log!
    chain
        .set_witness_sequence(
            id,
            "localCount",
            vec![RuntimeValue::Int(100), RuntimeValue::Int(200)],
        )
        .await
        .unwrap();
    let r4 = chain
        .call(id, "incrementBy", RuntimeValue::Int(1), &alice)
        .await
        .unwrap();
    assert_eq!(r4.result, RuntimeValue::Int(100));

    let wsnap = chain.snapshot_witnesses(id).await.unwrap();
    let log_len_at_snap = chain.witness_calls(id).await.unwrap().len();
    assert_eq!(log_len_at_snap, 4);

    let r5 = chain
        .call(id, "incrementBy", RuntimeValue::Int(1), &alice)
        .await
        .unwrap();
    assert_eq!(r5.result, RuntimeValue::Int(200));
    // Sequence is now exhausted; reverting witness snapshot rewinds cursor to index 1!
    chain.revert_witnesses(id, wsnap).await.unwrap();
    assert_eq!(
        chain.witness_calls(id).await.unwrap().len(),
        log_len_at_snap
    );
    let r5_again = chain
        .call(id, "incrementBy", RuntimeValue::Int(1), &alice)
        .await
        .unwrap();
    assert_eq!(r5_again.result, RuntimeValue::Int(200));

    // 5. Chain-level snapshot/revert also saves and restores witness overrides & logs.
    let chain_snap = chain.snapshot().await;
    chain
        .set_witness(id, "localCount", RuntimeValue::Int(999))
        .await
        .unwrap();
    let _ = chain
        .call(id, "incrementBy", RuntimeValue::Int(1), &alice)
        .await
        .unwrap();
    chain.revert(chain_snap).await.unwrap();

    // 6. `remove_witness` / `clear_witnesses` restore fallback to host `LocalCount`
    //    (using the rotated private state 50).
    chain.remove_witness(id, "localCount").await.unwrap();
    let r6 = chain
        .call(id, "incrementBy", RuntimeValue::Int(1), &alice)
        .await
        .unwrap();
    assert_eq!(r6.result, RuntimeValue::Int(50));
    assert_eq!(
        chain.private_state(id).await.unwrap(),
        RuntimeValue::Int(51)
    );

    chain.clear_witnesses(id).await.unwrap();
    chain.clear_witness_log(id).await.unwrap();
    assert_eq!(chain.witness_calls(id).await.unwrap().len(), 0);
}

// =========================================================================
// 3. Structured State Diffs: `call_with_diff`, `diff_since`, `inspect_all_ledgers`
// =========================================================================

#[tokio::test]
async fn call_with_diff_and_diff_since_report_exact_contract_state_diffs() {
    let chain = Chain::simulator();
    let alice = alice();

    let adder = chain
        .deploy(
            &fixture("adder"),
            RuntimeValue::Null,
            Arc::new(NoWitnesses),
            RuntimeValue::Null,
            &alice,
        )
        .await
        .unwrap();
    let Holder::Contract(adder_addr) = chain.holder(adder).await.unwrap() else {
        panic!("expected contract holder");
    };
    let caller = chain
        .deploy(
            &fixture("adder_caller"),
            contract_ref(adder_addr),
            Arc::new(NoWitnesses),
            RuntimeValue::Null,
            &alice,
        )
        .await
        .unwrap();

    let baseline = chain.snapshot().await;

    // Cross-contract call mutates both `adder_caller.last` and `adder.total`.
    let (outcome, diffs) = chain
        .call_with_diff(caller, "add", RuntimeValue::Int(4), &alice)
        .await
        .expect("call_with_diff succeeds");
    assert_eq!(outcome.state_diffs, diffs);
    assert_eq!(diffs.len(), 2, "both caller and callee changed state");

    let adder_diff = diffs
        .iter()
        .find(|d| d.contract_name == "adder")
        .expect("adder diff present");
    assert!(!adder_diff.is_empty());
    assert!(matches!(
        adder_diff.diff.changes.get("total"),
        Some(FieldChange::Modified { .. })
    ));
    let pretty = adder_diff.pretty();
    assert!(pretty.contains("adder ("), "unexpected pretty: {pretty}");
    assert!(pretty.contains("~ total:"), "unexpected pretty: {pretty}");

    // Deploy a fresh `counter` after `baseline` and increment it.
    let counter = chain
        .deploy(
            &fixture("counter"),
            RuntimeValue::Null,
            Arc::new(NoWitnesses),
            RuntimeValue::Null,
            &alice,
        )
        .await
        .unwrap();
    chain
        .call(counter, "increment", RuntimeValue::Null, &alice)
        .await
        .unwrap();

    // `diff_since(baseline)` reports modified `adder` + `adder_caller` AND newly added `counter` fields (`+`).
    let since = chain.diff_since(baseline).await.unwrap();
    let counter_diff = since
        .iter()
        .find(|d| d.contract_name == "counter")
        .expect("counter diff present");
    assert_eq!(
        counter_diff.diff.changes.get("round"),
        Some(&FieldChange::Added(LedgerValue::Counter(1)))
    );
    assert!(counter_diff.pretty().contains("+ round: 1"));

    // `inspect_all_ledgers` returns all 3 primary deployments.
    let all = chain.inspect_all_ledgers().await.unwrap();
    assert_eq!(all.len(), 3);
    assert!(all.iter().any(|(name, _, fields)| {
        name == "counter" && fields.get("round") == Some(&LedgerValue::Counter(1))
    }));
}

// =========================================================================
// 4. Static Privacy Audit (`MP001`–`MP005`) on Artifact, Chain & ContractChain
// =========================================================================

fn leaky_artifact() -> Artifact {
    let mut ir = MoonIr::new_v3("0.36.1", "0.28.0", "0.14.0");
    ir.constructor.register_operations.push("leak".to_owned());
    ir.witnesses.push(Witness {
        name: "secret_key".to_owned(),
        arguments: Vec::new(),
        result_type: TypeDescriptor::Bytes { length: 32 },
    });
    ir.add_circuit(CircuitBody {
        name: "leak".to_owned(),
        internal_name: "_leak".to_owned(),
        internal_uniq: Some(1),
        exported: true,
        pure: false,
        proof: true,
        arguments: Vec::new(),
        result_type: TypeDescriptor::Bytes { length: 32 },
        body: Statement::Expr {
            value: Expression::Call {
                function: "secret_key".to_owned(),
                function_uniq: None,
                arguments: Vec::new(),
            },
        },
    });
    let cbor = moonproof_runtime_ir::to_cbor_vec(&ir);
    Artifact::from_bytes("leaky_vault", &cbor, HashMap::new()).expect("build leaky artifact")
}

#[tokio::test]
async fn static_audit_and_assert_privacy_clean_pass_clean_and_catch_leaky() {
    let clean_art =
        Artifact::from_bytes("shielded_vault", PACT_SHIELDED_VAULT_MPIR, HashMap::new())
            .expect("load shielded_vault artifact");
    let clean_report = clean_art
        .assert_privacy_clean()
        .expect("shielded_vault passes privacy audit");
    assert_eq!(clean_report.contract, "shielded_vault");
    assert_eq!(clean_report.findings.len(), 0);

    let leaky_art = leaky_artifact();
    let raw = leaky_art.static_audit();
    assert!(raw
        .findings
        .iter()
        .any(|f| f.rule == AuditRule::DirectWitnessDisclosure));
    let err = leaky_art
        .assert_privacy_clean()
        .expect_err("leaky artifact must fail privacy audit");
    assert!(err.to_string().contains("MP001"), "unexpected error: {err}");

    // Also works through `ContractChain` trait object on deployed contracts.
    let chain: Arc<dyn ContractChain> = Arc::new(Chain::simulator());
    let alice = alice();
    let owner_id = persistent_hash_bytes32(&[0x42u8; 32]);
    let clean_id = chain
        .deploy(
            &clean_art,
            RuntimeValue::Bytes(owner_id.to_vec()),
            Arc::new(NoWitnesses),
            RuntimeValue::Null,
            &alice,
        )
        .await
        .unwrap();
    let leaky_id = chain
        .deploy(
            &leaky_art,
            RuntimeValue::Null,
            Arc::new(NoWitnesses),
            RuntimeValue::Null,
            &alice,
        )
        .await
        .unwrap();

    assert_eq!(
        chain
            .assert_privacy_clean(clean_id)
            .await
            .unwrap()
            .findings
            .len(),
        0
    );
    let chain_err = chain
        .assert_privacy_clean(leaky_id)
        .await
        .expect_err("leaky contract fails via ContractChain");
    assert!(
        chain_err.to_string().contains("MP001"),
        "unexpected error: {chain_err}"
    );
    assert_ne!(
        chain.static_audit(leaky_id).await.unwrap().findings.len(),
        0
    );
}

// =========================================================================
// 5. Profiler + Cheatcodes (`warp`, `deal`, `prank`/`start_prank`/`stop_prank`) + `with_snapshot`
// =========================================================================

#[tokio::test]
#[allow(clippy::too_many_lines)]
async fn profiler_cheatcodes_warp_deal_prank_and_with_snapshot_work_end_to_end() {
    let chain = Chain::simulator();
    let alice = alice();
    let bob = bob();

    // 1. `warp` unlocks a timelock contract at an exact Unix timestamp.
    let start_now = chain.now().await;
    let unlock_at = start_now + 3_600;
    let lock = chain
        .deploy(
            &fixture("timelock"),
            RuntimeValue::Int(i128::from(unlock_at)),
            Arc::new(NextNonce),
            RuntimeValue::Int(0),
            &alice,
        )
        .await
        .unwrap();
    assert!(chain
        .call(lock, "open", RuntimeValue::Null, &alice)
        .await
        .is_err());
    chain.warp(unlock_at + 1).await;
    assert_eq!(chain.now().await, unlock_at + 1);
    chain
        .call(lock, "open", RuntimeValue::Null, &alice)
        .await
        .expect("timelock opens after warp");

    // 2. `deal` sets exact balances (replacing previous balance) + `prank` / `start_prank` / `stop_prank`.
    let deposit_contract = chain
        .deploy(
            &fixture("token_deposit"),
            RuntimeValue::Null,
            Arc::new(NoWitnesses),
            RuntimeValue::Null,
            &alice,
        )
        .await
        .unwrap();
    let bob_holder = Holder::User(bob.user_address());
    let alice_holder = Holder::User(alice.user_address());
    chain.deal(bob_holder, Token::NIGHT, 500).await.unwrap();
    assert_eq!(chain.balance(bob_holder, Token::NIGHT).await, 500);
    // Re-dealing replaces (not adds to) the balance.
    chain.deal(bob_holder, Token::NIGHT, 300).await.unwrap();
    assert_eq!(chain.balance(bob_holder, Token::NIGHT).await, 300);
    assert_eq!(chain.balance(alice_holder, Token::NIGHT).await, 0);

    let deposit_args =
        || RuntimeValue::Array(vec![dummy_shielded_coin(10), RuntimeValue::Int(100)]);

    // Without prank, alice has 0 NIGHT -> fails with overspend.
    assert!(chain
        .call(deposit_contract, "deposit", deposit_args(), &alice)
        .await
        .is_err());

    // One-shot `prank(bob)` pays from bob's balance even though `&alice` is passed.
    chain.prank(bob.clone()).await;
    chain
        .call(deposit_contract, "deposit", deposit_args(), &alice)
        .await
        .expect("one-shot prank succeeds as bob");
    assert_eq!(chain.balance(bob_holder, Token::NIGHT).await, 200);

    // Next call reverts to `&alice` automatically -> fails again.
    assert!(chain
        .call(deposit_contract, "deposit", deposit_args(), &alice)
        .await
        .is_err());

    // Persistent `start_prank(bob)` applies across multiple calls until `stop_prank()`.
    chain.start_prank(bob.clone()).await;
    chain
        .call(deposit_contract, "deposit", deposit_args(), &alice)
        .await
        .expect("persistent prank call 1");
    chain
        .call(deposit_contract, "deposit", deposit_args(), &alice)
        .await
        .expect("persistent prank call 2");
    assert_eq!(chain.balance(bob_holder, Token::NIGHT).await, 0);

    chain.stop_prank().await;
    chain.deal(bob_holder, Token::NIGHT, 100).await.unwrap();
    assert!(
        chain
            .call(deposit_contract, "deposit", deposit_args(), &alice)
            .await
            .is_err(),
        "after stop_prank, alice cannot spend bob's NIGHT"
    );

    // 3. `with_snapshot` executes mutations inside closure and always restores state afterward.
    let counter = chain
        .deploy(
            &fixture("counter"),
            RuntimeValue::Null,
            Arc::new(NoWitnesses),
            RuntimeValue::Null,
            &alice,
        )
        .await
        .unwrap();
    let inside = chain
        .with_snapshot(|c| async move {
            c.call(counter, "increment", RuntimeValue::Null, &alice)
                .await?;
            c.call(counter, "increment", RuntimeValue::Null, &alice)
                .await?;
            c.read(counter, "round").await
        })
        .await
        .expect("with_snapshot returns closure value");
    assert_eq!(inside, RuntimeValue::Int(2));
    assert_eq!(
        chain.read(counter, "round").await.unwrap(),
        RuntimeValue::Int(0),
        "with_snapshot rolled back counter state"
    );

    // 4. Profiler table, JSON, summary, and reset.
    let summary = chain.profiler_summary().await;
    assert_ne!(summary.len(), 0);
    let table = chain.profiler_table().await;
    assert!(table.contains("Contract") && table.contains("timelock") && table.contains("counter"));
    let json_str = chain.profiler_json().await;
    let parsed: serde_json::Value = serde_json::from_str(&json_str).expect("valid profiler JSON");
    assert!(parsed["total_calls"].as_u64().unwrap_or(0) >= 6);
    assert!(parsed["total_failures"].as_u64().unwrap_or(0) >= 3);

    chain.reset_profiler().await;
    assert_eq!(chain.profiler_summary().await.len(), 0);
}

// =========================================================================
// 6. `ChainInvariantSession` (pull-stepper) AND `Chain::invariants()` (Rust builder)
// =========================================================================

#[tokio::test]
#[allow(clippy::too_many_lines)]
async fn invariant_session_and_rust_builder_pass_and_shrink_counterexamples() {
    let vault_art =
        Artifact::from_bytes("shielded_vault", PACT_SHIELDED_VAULT_MPIR, HashMap::new())
            .expect("load shielded_vault artifact");
    let owner_sk = [0x42u8; 32];
    let owner_id = persistent_hash_bytes32(&owner_sk);
    let alice = alice();

    // --- Part A: Rust async `Chain::invariants()` builder (passing + failing/shrinking) ---
    let chain = Chain::simulator();
    let vault_id = chain
        .deploy(
            &vault_art,
            RuntimeValue::Bytes(owner_id.to_vec()),
            Arc::new(NoWitnesses),
            RuntimeValue::Null,
            &alice,
        )
        .await
        .expect("deploy shielded_vault");
    chain
        .set_witness(
            vault_id,
            "wit_guard_sk",
            RuntimeValue::Bytes(owner_sk.to_vec()),
        )
        .await
        .unwrap();

    let pass_report = chain
        .invariants()
        .action("deposit", 3, |c, seed| {
            let alice = alice.clone();
            async move {
                let amount = (seed % 10) + 1;
                c.call(
                    vault_id,
                    "deposit",
                    RuntimeValue::Int(i128::from(amount)),
                    &alice,
                )
                .await
                .map(|_| format!("amount={amount}"))
                .map_err(|e| e.to_string())
            }
        })
        .action("forged_deposit", 2, |c, seed| {
            let alice = alice.clone();
            async move {
                let amount = (seed % 5) + 1;
                c.set_witness(
                    vault_id,
                    "wit_guard_sk",
                    RuntimeValue::Bytes(vec![0x99u8; 32]),
                )
                .await
                .map_err(|e| e.to_string())?;
                c.call(
                    vault_id,
                    "deposit",
                    RuntimeValue::Int(i128::from(amount)),
                    &alice,
                )
                .await
                .map(|_| format!("forged={amount}"))
                .map_err(|e| e.to_string())
            }
        })
        .invariant("total_non_negative_and_bounded", |c| async move {
            let RuntimeValue::Int(total) =
                c.read(vault_id, "total").await.map_err(|e| e.to_string())?
            else {
                return Err("expected integer counter".to_owned());
            };
            if total <= 500 {
                Ok(())
            } else {
                Err(format!("unexpected total {total}"))
            }
        })
        .run(InvariantConfig::new().runs(8).depth(8).seed(0xCAFE_0001))
        .await
        .expect("passing invariant suite runs");
    assert!(pass_report.is_ok(), "{}", pass_report.pretty());
    assert_eq!(pass_report.runs_executed, 8);
    assert!(pass_report.reverts_ignored > 0);
    assert_eq!(
        chain.read(vault_id, "total").await.unwrap(),
        RuntimeValue::Int(0),
        "chain restored after passing invariant campaign"
    );

    // --- Part B: Pull-stepper `ChainInvariantSession` over `Arc<dyn ContractChain>` ---
    // Tests a deliberately violated invariant (`total < 40`) and asserts delta-debugging
    // shrinks the counterexample, strips reverted steps, attaches `ContractStateDiff`s,
    // and restores the chain to baseline afterwards.
    let shared_chain = Arc::new(Chain::simulator());
    let vault2 = shared_chain
        .deploy(
            &vault_art,
            RuntimeValue::Bytes(owner_id.to_vec()),
            Arc::new(NoWitnesses),
            RuntimeValue::Null,
            &alice,
        )
        .await
        .unwrap();
    shared_chain
        .set_witness(
            vault2,
            "wit_guard_sk",
            RuntimeValue::Bytes(owner_sk.to_vec()),
        )
        .await
        .unwrap();

    let dyn_chain: Arc<dyn ContractChain> = shared_chain.clone();
    let mut session = ChainInvariantSession::new(
        Arc::clone(&dyn_chain),
        vec![
            ("small_deposit".to_owned(), 3),
            ("large_deposit".to_owned(), 2),
            ("forged_deposit".to_owned(), 2),
        ],
        vec!["total_below_40".to_owned()],
        InvariantConfig::new()
            .runs(20)
            .depth(12)
            .seed(0xDEAD_BEEF)
            .max_shrink_steps(64),
    );

    let fail_report = loop {
        match session.next_step().await.expect("next_step succeeds") {
            HostInvariantStep::RunAction {
                action_index,
                step_seed,
                ..
            } => {
                let res = match action_index {
                    0 => {
                        let amount = (step_seed % 5) + 1;
                        dyn_chain
                            .call(
                                vault2,
                                "deposit",
                                RuntimeValue::Int(i128::from(amount)),
                                &alice,
                            )
                            .await
                            .map(|_| format!("amount={amount}"))
                            .map_err(|e| e.to_string())
                    }
                    1 => {
                        let amount = 15 + (step_seed % 11);
                        dyn_chain
                            .call(
                                vault2,
                                "deposit",
                                RuntimeValue::Int(i128::from(amount)),
                                &alice,
                            )
                            .await
                            .map(|_| format!("amount={amount}"))
                            .map_err(|e| e.to_string())
                    }
                    2 => {
                        let amount = (step_seed % 10) + 1;
                        let _ = dyn_chain
                            .set_witness(
                                vault2,
                                "wit_guard_sk",
                                RuntimeValue::Bytes(vec![0x99u8; 32]),
                            )
                            .await;
                        dyn_chain
                            .call(
                                vault2,
                                "deposit",
                                RuntimeValue::Int(i128::from(amount)),
                                &alice,
                            )
                            .await
                            .map(|_| format!("forged={amount}"))
                            .map_err(|e| e.to_string())
                    }
                    other => panic!("unexpected action_index {other}"),
                };
                match res {
                    Ok(detail) => session.submit_action(true, detail),
                    Err(reason) => session.submit_action(false, reason),
                }
            }
            HostInvariantStep::CheckInvariant {
                invariant_index, ..
            } => {
                assert_eq!(invariant_index, 0);
                let RuntimeValue::Int(total) = dyn_chain.read(vault2, "total").await.unwrap()
                else {
                    panic!("expected counter");
                };
                if total < 40 {
                    session.submit_invariant(None);
                } else {
                    session.submit_invariant(Some(format!("vault total reached {total} >= 40")));
                }
            }
            HostInvariantStep::Finished(report) => break report,
        }
    };

    assert!(!fail_report.is_ok(), "total_below_40 must fail");
    let failure = fail_report.failure.as_ref().expect("failure details");
    assert_eq!(failure.invariant_name, "total_below_40");
    assert_ne!(failure.minimal_sequence.len(), 0);
    assert!(failure.minimal_sequence.len() <= failure.original_sequence.len());
    assert!(
        failure.minimal_sequence.iter().all(|rec| !rec.reverted),
        "shrunk sequence must strip reverted steps: {:?}",
        failure.minimal_sequence
    );
    assert!(
        failure
            .state_diffs
            .iter()
            .any(|d| d.contract_name == "shielded_vault" && d.diff.changes.contains_key("total")),
        "failure must include ContractStateDiff for shielded_vault: {:?}",
        failure.state_diffs
    );
    let rendered = fail_report.pretty();
    assert!(rendered.contains("FAIL: invariant `total_below_40`"));
    assert!(rendered.contains("shielded_vault"));

    // Chain is restored to initial state (total == 0) after shrinking!
    assert_eq!(
        shared_chain.read(vault2, "total").await.unwrap(),
        RuntimeValue::Int(0)
    );
}
