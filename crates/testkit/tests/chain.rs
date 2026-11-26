//! The in-process chain against the compiled fixture contracts.

use std::path::PathBuf;
use std::sync::Arc;

use moonproof_runtime::ir::error::Result as IrResult;
use moonproof_runtime::witnesses::{WitnessResult, Witnesses};
use moonproof_testkit::{Account, Artifact, Chain, Error, Holder, RuntimeValue, Token};

fn fixture(name: &str) -> Artifact {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../test-fixtures/contracts")
        .join(name);
    Artifact::from_dir(name, &dir).expect("fixture loads")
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
        panic!("unexpected witness {name}")
    }
}

/// `localCount()` answers what the private state holds, and counts its
/// own calls there.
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
            panic!("private state is the count, got {private:?}")
        };
        Ok(WitnessResult {
            observed: RuntimeValue::Int(*count),
            next_private_state: RuntimeValue::Int(count + 1),
        })
    }
}

fn alice() -> Account {
    Account::named(None, "alice").unwrap()
}

#[tokio::test]
async fn a_call_changes_the_ledger_it_reads_back() {
    let chain = Chain::simulator();
    let counter = fixture("counter");
    let id = chain
        .deploy(
            &counter,
            RuntimeValue::Null,
            Arc::new(NoWitnesses),
            RuntimeValue::Null,
            &alice(),
        )
        .await
        .unwrap();
    assert_eq!(chain.read(id, "round").await.unwrap(), RuntimeValue::Int(0));
    chain
        .call(id, "increment", RuntimeValue::Null, &alice())
        .await
        .unwrap();
    chain
        .call(id, "increment", RuntimeValue::Null, &alice())
        .await
        .unwrap();
    assert_eq!(chain.read(id, "round").await.unwrap(), RuntimeValue::Int(2));
    let RuntimeValue::Object(ledger) = chain.ledger(id).await.unwrap() else {
        panic!("the ledger is an object")
    };
    assert_eq!(ledger.get("round"), Some(&RuntimeValue::Int(2)));
}

#[tokio::test]
async fn a_circuit_returns_its_value() {
    let chain = Chain::simulator();
    let id = chain
        .deploy(
            &fixture("adder"),
            RuntimeValue::Null,
            Arc::new(NoWitnesses),
            RuntimeValue::Null,
            &alice(),
        )
        .await
        .unwrap();
    chain
        .call(id, "add", RuntimeValue::Int(3), &alice())
        .await
        .unwrap();
    let outcome = chain
        .call(id, "add", RuntimeValue::Int(4), &alice())
        .await
        .unwrap();
    let total = chain.read(id, "total").await.unwrap();
    assert_eq!(outcome.result, total);
    assert_ne!(total, RuntimeValue::Null);
}

#[tokio::test]
async fn witnesses_see_and_rotate_the_private_state() {
    let chain = Chain::simulator();
    let id = chain
        .deploy(
            &fixture("registry"),
            RuntimeValue::Null,
            Arc::new(LocalCount),
            RuntimeValue::Int(10),
            &alice(),
        )
        .await
        .unwrap();
    let first = chain
        .call(id, "incrementBy", RuntimeValue::Int(5), &alice())
        .await
        .unwrap();
    let second = chain
        .call(id, "incrementBy", RuntimeValue::Int(5), &alice())
        .await
        .unwrap();
    assert_eq!(first.result, RuntimeValue::Int(10));
    assert_eq!(second.result, RuntimeValue::Int(11));
    assert_eq!(
        chain.private_state(id).await.unwrap(),
        RuntimeValue::Int(12)
    );
    assert_eq!(
        chain.read(id, "round").await.unwrap(),
        RuntimeValue::Int(10)
    );
}

#[tokio::test]
async fn an_unknown_circuit_or_field_names_what_exists() {
    let chain = Chain::simulator();
    let id = chain
        .deploy(
            &fixture("counter"),
            RuntimeValue::Null,
            Arc::new(NoWitnesses),
            RuntimeValue::Null,
            &alice(),
        )
        .await
        .unwrap();
    let err = chain
        .call(id, "decrement", RuntimeValue::Null, &alice())
        .await
        .unwrap_err();
    assert!(
        matches!(&err, Error::UnknownCircuit { available, .. } if available == "increment"),
        "{err}"
    );
    let err = chain.read(id, "rounds").await.unwrap_err();
    assert!(
        matches!(&err, Error::UnknownField { available, .. } if available == "round"),
        "{err}"
    );
}

#[tokio::test]
async fn a_snapshot_restores_contracts_the_clock_and_forgets_later_deploys() {
    let chain = Chain::simulator();
    let counter = fixture("counter");
    let id = chain
        .deploy(
            &counter,
            RuntimeValue::Null,
            Arc::new(NoWitnesses),
            RuntimeValue::Null,
            &alice(),
        )
        .await
        .unwrap();
    chain
        .call(id, "increment", RuntimeValue::Null, &alice())
        .await
        .unwrap();
    let start = chain.now().await;
    let saved = chain.snapshot().await;

    chain
        .call(id, "increment", RuntimeValue::Null, &alice())
        .await
        .unwrap();
    chain.advance(3_600).await;
    let later = chain
        .deploy(
            &counter,
            RuntimeValue::Null,
            Arc::new(NoWitnesses),
            RuntimeValue::Null,
            &alice(),
        )
        .await
        .unwrap();
    assert_eq!(chain.now().await, start + 3_600);

    chain.revert(saved).await.unwrap();
    assert_eq!(chain.read(id, "round").await.unwrap(), RuntimeValue::Int(1));
    assert_eq!(chain.now().await, start);
    assert!(matches!(
        chain.read(later, "round").await,
        Err(Error::UnknownContractId(_))
    ));

    // The snapshot is reusable: one setup, returned to before each test.
    chain
        .call(id, "increment", RuntimeValue::Null, &alice())
        .await
        .unwrap();
    chain.revert(saved).await.unwrap();
    assert_eq!(chain.read(id, "round").await.unwrap(), RuntimeValue::Int(1));
}

#[tokio::test]
async fn contracts_get_distinct_addresses() {
    let chain = Chain::simulator();
    let counter = fixture("counter");
    let a = chain
        .deploy(
            &counter,
            RuntimeValue::Null,
            Arc::new(NoWitnesses),
            RuntimeValue::Null,
            &alice(),
        )
        .await
        .unwrap();
    let b = chain
        .deploy(
            &counter,
            RuntimeValue::Null,
            Arc::new(NoWitnesses),
            RuntimeValue::Null,
            &alice(),
        )
        .await
        .unwrap();
    assert_ne!(
        chain.address(a).await.unwrap(),
        chain.address(b).await.unwrap()
    );
}

/// `nextNonce()` answers what the private state holds, and counts its
/// own calls there.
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
            panic!("private state is the nonce, got {private:?}")
        };
        Ok(WitnessResult {
            observed: RuntimeValue::Int(*nonce),
            next_private_state: RuntimeValue::Int(nonce + 1),
        })
    }
}

/// An hour after the chain's genesis.
const AN_HOUR_IN: i128 = 1_767_225_600 + 3600;

#[tokio::test]
async fn a_constructor_runs_on_the_chain_clock_and_keeps_its_witnesses_private_state() {
    let chain = Chain::simulator();
    let id = chain
        .deploy(
            &fixture("timelock"),
            RuntimeValue::Int(AN_HOUR_IN),
            Arc::new(NextNonce),
            RuntimeValue::Int(7),
            &alice(),
        )
        .await
        .unwrap();
    assert_eq!(
        chain.read(id, "deployedBeforeFebruary").await.unwrap(),
        RuntimeValue::Bool(true)
    );
    assert_eq!(
        chain.read(id, "firstNonce").await.unwrap(),
        RuntimeValue::Int(7)
    );
    assert_eq!(chain.private_state(id).await.unwrap(), RuntimeValue::Int(8));
}

#[tokio::test]
async fn a_time_lock_opens_once_the_clock_passes_it() {
    let chain = Chain::simulator();
    let id = chain
        .deploy(
            &fixture("timelock"),
            RuntimeValue::Int(AN_HOUR_IN),
            Arc::new(NextNonce),
            RuntimeValue::Int(0),
            &alice(),
        )
        .await
        .unwrap();
    let locked = chain
        .call(id, "open", RuntimeValue::Null, &alice())
        .await
        .unwrap_err();
    assert!(locked.to_string().contains("still locked"), "{locked}");
    chain.advance(3600).await;
    chain
        .call(id, "open", RuntimeValue::Null, &alice())
        .await
        .unwrap();
    assert_eq!(
        chain.read(id, "opened").await.unwrap(),
        RuntimeValue::Int(1)
    );
}

fn user(account: &Account) -> RuntimeValue {
    RuntimeValue::Object(
        [(
            "bytes".to_owned(),
            RuntimeValue::Bytes(account.user_address().to_vec()),
        )]
        .into_iter()
        .collect(),
    )
}

#[tokio::test]
async fn minted_tokens_land_in_the_contract_and_pay_out_to_a_user() {
    let chain = Chain::simulator();
    let alice = alice();
    let id = chain
        .deploy(
            &fixture("unshielded_payout"),
            RuntimeValue::Null,
            Arc::new(NoWitnesses),
            RuntimeValue::Null,
            &alice,
        )
        .await
        .unwrap();
    let domain_sep = [7u8; 32];
    let token = chain.minted_token(id, domain_sep).await.unwrap();
    let contract = chain.holder(id).await.unwrap();

    let minted = chain
        .call(
            id,
            "deposit",
            RuntimeValue::Array(vec![
                RuntimeValue::Bytes(domain_sep.to_vec()),
                RuntimeValue::Int(100),
            ]),
            &alice,
        )
        .await
        .unwrap();
    assert_eq!(minted.effects.unshielded_mints, [(domain_sep, 100)]);
    assert_eq!(chain.balance(contract, token).await, 100);
    let Token::Unshielded(color) = token else {
        panic!("minted unshielded")
    };

    let paid = chain
        .call(
            id,
            "withdraw",
            RuntimeValue::Array(vec![
                RuntimeValue::Bytes(color.to_vec()),
                RuntimeValue::Int(30),
                user(&alice),
            ]),
            &alice,
        )
        .await
        .unwrap();
    assert_eq!(
        paid.effects.claimed_unshielded_spends,
        [(token, Holder::User(alice.user_address()), 30)]
    );
    assert_eq!(chain.balance(contract, token).await, 70);
    assert_eq!(
        chain
            .balance(Holder::User(alice.user_address()), token)
            .await,
        30
    );

    let overspent = chain
        .call(
            id,
            "withdraw",
            RuntimeValue::Array(vec![
                RuntimeValue::Bytes(color.to_vec()),
                RuntimeValue::Int(100),
                user(&alice),
            ]),
            &alice,
        )
        .await
        .unwrap_err();
    assert!(
        overspent.to_string().contains("would overspend"),
        "{overspent}"
    );
    assert_eq!(
        chain.balance(contract, token).await,
        70,
        "a failed call moves nothing"
    );
}

#[tokio::test]
async fn funding_and_reverting_restore_balances() {
    let chain = Chain::simulator();
    let alice = Holder::User(alice().user_address());
    let saved = chain.snapshot().await;
    chain.fund(alice, Token::NIGHT, 5_000).await.unwrap();
    assert_eq!(chain.balance(alice, Token::NIGHT).await, 5_000);
    chain.revert(saved).await.unwrap();
    assert_eq!(chain.balance(alice, Token::NIGHT).await, 0);
}

fn contract_ref(address: [u8; 32]) -> RuntimeValue {
    RuntimeValue::Object(
        [("bytes".to_owned(), RuntimeValue::Bytes(address.to_vec()))]
            .into_iter()
            .collect(),
    )
}

#[tokio::test]
async fn a_contract_calls_another_and_both_states_move() {
    let chain = Chain::simulator();
    let adder = chain
        .deploy(
            &fixture("adder"),
            RuntimeValue::Null,
            Arc::new(NoWitnesses),
            RuntimeValue::Null,
            &alice(),
        )
        .await
        .unwrap();
    let Holder::Contract(adder_address) = chain.holder(adder).await.unwrap() else {
        panic!("a contract")
    };
    let caller = chain
        .deploy(
            &fixture("adder_caller"),
            contract_ref(adder_address),
            Arc::new(NoWitnesses),
            RuntimeValue::Null,
            &alice(),
        )
        .await
        .unwrap();

    let once = chain
        .call(caller, "add", RuntimeValue::Int(3), &alice())
        .await
        .unwrap();
    assert_eq!(once.calls.len(), 1);
    assert_eq!(once.calls[0].contract, adder_address);
    assert_eq!(once.calls[0].circuit, "add");
    assert_eq!(once.effects.claimed_contract_calls.len(), 1);
    assert_eq!(
        chain.read(adder, "total").await.unwrap(),
        chain.read(caller, "last").await.unwrap()
    );

    let twice = chain
        .call(caller, "addTwice", RuntimeValue::Int(2), &alice())
        .await
        .unwrap();
    assert_eq!(twice.calls.len(), 2);
    let total = chain.read(adder, "total").await.unwrap();
    assert_eq!(twice.result, total);
    let direct = chain
        .call(adder, "add", RuntimeValue::Int(0), &alice())
        .await
        .unwrap();
    assert_eq!(
        direct.result, total,
        "the callee's state persisted between calls"
    );
}

#[tokio::test]
async fn a_call_to_an_address_with_no_contract_fails_and_changes_nothing() {
    let chain = Chain::simulator();
    let caller = chain
        .deploy(
            &fixture("adder_caller"),
            contract_ref([9; 32]),
            Arc::new(NoWitnesses),
            RuntimeValue::Null,
            &alice(),
        )
        .await
        .unwrap();
    let before = chain.read(caller, "last").await.unwrap();
    let error = chain
        .call(caller, "add", RuntimeValue::Int(1), &alice())
        .await
        .unwrap_err();
    assert!(
        error.to_string().contains("no contract is deployed"),
        "{error}"
    );
    assert_eq!(chain.read(caller, "last").await.unwrap(), before);
}

#[tokio::test]
async fn a_callee_sees_the_calling_contract_and_a_top_level_call_sees_no_caller() {
    let chain = Chain::simulator();
    let probe = chain
        .deploy(
            &fixture("caller_probe"),
            RuntimeValue::Null,
            Arc::new(NoWitnesses),
            RuntimeValue::Null,
            &alice(),
        )
        .await
        .unwrap();
    let Holder::Contract(probe_address) = chain.holder(probe).await.unwrap() else {
        panic!("a contract")
    };
    let proxy = chain
        .deploy(
            &fixture("caller_proxy"),
            contract_ref(probe_address),
            Arc::new(NoWitnesses),
            RuntimeValue::Null,
            &alice(),
        )
        .await
        .unwrap();
    let Holder::Contract(proxy_address) = chain.holder(proxy).await.unwrap() else {
        panic!("a contract")
    };

    let direct = chain
        .call(probe, "capture", RuntimeValue::Null, &alice())
        .await
        .unwrap();
    let RuntimeValue::Object(direct) = direct.result else {
        panic!("a Maybe")
    };
    assert_eq!(direct.get("is_some"), Some(&RuntimeValue::Bool(false)));

    let forwarded = chain
        .call(proxy, "forward", RuntimeValue::Null, &alice())
        .await
        .unwrap();
    let RuntimeValue::Object(maybe) = forwarded.result else {
        panic!("a Maybe")
    };
    assert_eq!(maybe.get("is_some"), Some(&RuntimeValue::Bool(true)));
    let Some(RuntimeValue::Object(either)) = maybe.get("value") else {
        panic!("an Either")
    };
    assert_eq!(either.get("is_left"), Some(&RuntimeValue::Bool(true)));
    assert_eq!(either.get("left"), Some(&contract_ref(proxy_address)));
}

/// `membership(member)` answers whatever path the test last put in it.
#[derive(Debug)]
struct Membership(std::sync::Mutex<RuntimeValue>);

impl Witnesses for Membership {
    fn invoke(
        &self,
        name: &str,
        _args: &RuntimeValue,
        private: &RuntimeValue,
    ) -> IrResult<WitnessResult> {
        assert_eq!(name, "membership");
        Ok(WitnessResult {
            observed: self.0.lock().unwrap().clone(),
            next_private_state: private.clone(),
        })
    }
}

#[tokio::test]
async fn a_merkle_path_proves_membership() {
    let chain = Chain::simulator();
    let witness = Arc::new(Membership(std::sync::Mutex::new(RuntimeValue::Null)));
    let id = chain
        .deploy(
            &fixture("members"),
            RuntimeValue::Null,
            witness.clone(),
            RuntimeValue::Null,
            &alice(),
        )
        .await
        .unwrap();
    let member = |n: u8| RuntimeValue::Bytes(vec![n; 32]);
    for n in 1..=3 {
        chain.call(id, "join", member(n), &alice()).await.unwrap();
    }
    let path = chain
        .merkle_path(id, "members", &member(2), None)
        .await
        .unwrap()
        .expect("a member");
    assert_eq!(
        chain
            .merkle_path(id, "members", &member(2), Some(1))
            .await
            .unwrap(),
        Some(path.clone())
    );
    assert_eq!(
        chain
            .merkle_path(id, "members", &member(9), None)
            .await
            .unwrap(),
        None
    );
    *witness.0.lock().unwrap() = path;
    chain.call(id, "prove", member(2), &alice()).await.unwrap();
    let wrong = chain
        .call(id, "prove", member(3), &alice())
        .await
        .unwrap_err();
    assert!(
        matches!(wrong, Error::Reverted { ref reason, .. } if reason == "the path is for another leaf"),
        "{wrong}"
    );
}

fn address_of(holder: Holder) -> [u8; 32] {
    let Holder::Contract(address) = holder else {
        panic!("a contract holds as a contract")
    };
    address
}

#[tokio::test]
async fn a_joined_contract_is_the_one_contract() {
    let chain = Chain::simulator();
    let counter = fixture("counter");
    let deployed = chain
        .deploy(
            &counter,
            RuntimeValue::Null,
            Arc::new(NoWitnesses),
            RuntimeValue::Null,
            &alice(),
        )
        .await
        .unwrap();
    let address = address_of(chain.holder(deployed).await.unwrap());
    let joined = chain
        .join(&counter, address, Arc::new(NoWitnesses), RuntimeValue::Null)
        .await
        .unwrap();
    chain
        .call(joined, "increment", RuntimeValue::Null, &alice())
        .await
        .unwrap();
    assert_eq!(
        chain.read(deployed, "round").await.unwrap(),
        RuntimeValue::Int(1)
    );
    chain
        .call(deployed, "increment", RuntimeValue::Null, &alice())
        .await
        .unwrap();
    assert_eq!(
        chain.read(joined, "round").await.unwrap(),
        RuntimeValue::Int(2)
    );
    assert_eq!(
        chain.address(joined).await.unwrap(),
        chain.address(deployed).await.unwrap()
    );
}

#[tokio::test]
async fn a_join_brings_its_own_witnesses_and_private_state() {
    let chain = Chain::simulator();
    let registry = fixture("registry");
    let deployed = chain
        .deploy(
            &registry,
            RuntimeValue::Null,
            Arc::new(LocalCount),
            RuntimeValue::Int(10),
            &alice(),
        )
        .await
        .unwrap();
    let address = address_of(chain.holder(deployed).await.unwrap());
    let joined = chain
        .join(
            &registry,
            address,
            Arc::new(LocalCount),
            RuntimeValue::Int(100),
        )
        .await
        .unwrap();
    let outcome = chain
        .call(joined, "incrementBy", RuntimeValue::Int(5), &alice())
        .await
        .unwrap();
    assert_eq!(outcome.result, RuntimeValue::Int(100));
    assert_eq!(
        chain.private_state(joined).await.unwrap(),
        RuntimeValue::Int(101)
    );
    assert_eq!(
        chain.private_state(deployed).await.unwrap(),
        RuntimeValue::Int(10)
    );
}

#[tokio::test]
async fn a_join_names_what_does_not_match() {
    let chain = Chain::simulator();
    let deployed = chain
        .deploy(
            &fixture("counter"),
            RuntimeValue::Null,
            Arc::new(NoWitnesses),
            RuntimeValue::Null,
            &alice(),
        )
        .await
        .unwrap();
    let address = address_of(chain.holder(deployed).await.unwrap());
    let err = chain
        .join(
            &fixture("adder"),
            address,
            Arc::new(NoWitnesses),
            RuntimeValue::Null,
        )
        .await
        .unwrap_err();
    assert!(
        matches!(&err, Error::Join { message, .. } if message.contains("add")),
        "{err}"
    );
    let err = chain
        .join(
            &fixture("counter"),
            [7; 32],
            Arc::new(NoWitnesses),
            RuntimeValue::Null,
        )
        .await
        .unwrap_err();
    assert!(
        matches!(&err, Error::Join { message, .. } if message.contains("no contract")),
        "{err}"
    );
}

#[tokio::test]
async fn a_removed_verifier_key_rejects_calls_until_one_is_inserted() {
    let chain = Chain::simulator();
    let counter = fixture("counter");
    let id = chain
        .deploy(
            &counter,
            RuntimeValue::Null,
            Arc::new(NoWitnesses),
            RuntimeValue::Null,
            &alice(),
        )
        .await
        .unwrap();
    let key = counter.verifier_keys()["increment"].as_bytes().to_vec();
    chain.remove_verifier_key(id, "increment").await.unwrap();
    let err = chain
        .call(id, "increment", RuntimeValue::Null, &alice())
        .await
        .unwrap_err();
    assert!(
        matches!(&err, Error::Call { message, .. } if message.contains("no verifier key")),
        "{err}"
    );
    let err = chain
        .remove_verifier_key(id, "increment")
        .await
        .unwrap_err();
    assert!(
        matches!(&err, Error::Maintenance { message, .. } if message.contains("not present")),
        "{err}"
    );
    chain
        .insert_verifier_key(id, "increment", &key)
        .await
        .unwrap();
    let err = chain
        .insert_verifier_key(id, "increment", &key)
        .await
        .unwrap_err();
    assert!(
        matches!(&err, Error::Maintenance { message, .. } if message.contains("already present")),
        "{err}"
    );
    chain
        .call(id, "increment", RuntimeValue::Null, &alice())
        .await
        .unwrap();
    assert_eq!(chain.read(id, "round").await.unwrap(), RuntimeValue::Int(1));
}

#[tokio::test]
async fn a_replaced_authority_signs_from_then_on_and_a_revert_restores_the_old() {
    let chain = Chain::simulator();
    let id = chain
        .deploy(
            &fixture("counter"),
            RuntimeValue::Null,
            Arc::new(NoWitnesses),
            RuntimeValue::Null,
            &alice(),
        )
        .await
        .unwrap();
    let before = chain.snapshot().await;
    chain.replace_authority(id, [3; 32]).await.unwrap();
    chain.remove_verifier_key(id, "increment").await.unwrap();
    chain.revert(before).await.unwrap();
    chain
        .call(id, "increment", RuntimeValue::Null, &alice())
        .await
        .unwrap();
    chain.remove_verifier_key(id, "increment").await.unwrap();
}

#[tokio::test]
async fn maintenance_names_an_unknown_circuit() {
    let chain = Chain::simulator();
    let id = chain
        .deploy(
            &fixture("counter"),
            RuntimeValue::Null,
            Arc::new(NoWitnesses),
            RuntimeValue::Null,
            &alice(),
        )
        .await
        .unwrap();
    let err = chain
        .remove_verifier_key(id, "decrement")
        .await
        .unwrap_err();
    assert!(matches!(&err, Error::UnknownCircuit { .. }), "{err}");
}

#[tokio::test]
async fn a_batch_lands_its_calls_together_on_commit() {
    let chain = Chain::simulator();
    let id = chain
        .deploy(
            &fixture("counter"),
            RuntimeValue::Null,
            Arc::new(NoWitnesses),
            RuntimeValue::Null,
            &alice(),
        )
        .await
        .unwrap();
    let batch = chain.begin_batch().await;
    chain
        .call_in(&batch, id, "increment", RuntimeValue::Null, &alice())
        .await
        .unwrap();
    chain
        .call_in(&batch, id, "increment", RuntimeValue::Null, &alice())
        .await
        .unwrap();
    assert_eq!(
        chain.read(id, "round").await.unwrap(),
        RuntimeValue::Int(0),
        "nothing lands before commit"
    );
    chain.commit_batch(batch).await.unwrap();
    assert_eq!(chain.read(id, "round").await.unwrap(), RuntimeValue::Int(2));
}

#[tokio::test]
async fn an_aborted_batch_lands_nothing() {
    let chain = Chain::simulator();
    let id = chain
        .deploy(
            &fixture("registry"),
            RuntimeValue::Null,
            Arc::new(LocalCount),
            RuntimeValue::Int(10),
            &alice(),
        )
        .await
        .unwrap();
    let batch = chain.begin_batch().await;
    let first = chain
        .call_in(&batch, id, "incrementBy", RuntimeValue::Int(5), &alice())
        .await
        .unwrap();
    let second = chain
        .call_in(&batch, id, "incrementBy", RuntimeValue::Int(5), &alice())
        .await
        .unwrap();
    assert_eq!(
        (first.result, second.result),
        (RuntimeValue::Int(10), RuntimeValue::Int(11))
    );
    let id_of = batch.id();
    chain.abort_batch(batch).await.unwrap();
    assert_eq!(
        chain.private_state(id).await.unwrap(),
        RuntimeValue::Int(10)
    );
    assert_eq!(chain.read(id, "round").await.unwrap(), RuntimeValue::Int(0));
    let err = chain
        .commit_batch(moonproof_testkit::Batch::from_id(id_of))
        .await
        .unwrap_err();
    assert!(matches!(err, Error::UnknownBatch(_)), "{err}");
}

#[tokio::test]
async fn a_batch_moves_balances_only_when_committed() {
    let chain = Chain::simulator();
    let alice = alice();
    let id = chain
        .deploy(
            &fixture("unshielded_payout"),
            RuntimeValue::Null,
            Arc::new(NoWitnesses),
            RuntimeValue::Null,
            &alice,
        )
        .await
        .unwrap();
    let domain_sep = [7u8; 32];
    let token = chain.minted_token(id, domain_sep).await.unwrap();
    let Token::Unshielded(color) = token else {
        panic!("minted unshielded")
    };
    let contract = chain.holder(id).await.unwrap();
    let batch = chain.begin_batch().await;
    let deposit = RuntimeValue::Array(vec![
        RuntimeValue::Bytes(domain_sep.to_vec()),
        RuntimeValue::Int(100),
    ]);
    chain
        .call_in(&batch, id, "deposit", deposit, &alice)
        .await
        .unwrap();
    let withdraw = RuntimeValue::Array(vec![
        RuntimeValue::Bytes(color.to_vec()),
        RuntimeValue::Int(30),
        user(&alice),
    ]);
    chain
        .call_in(&batch, id, "withdraw", withdraw, &alice)
        .await
        .unwrap();
    assert_eq!(chain.balance(contract, token).await, 0);
    assert_eq!(
        chain
            .balance(Holder::User(alice.user_address()), token)
            .await,
        0
    );
    chain.commit_batch(batch).await.unwrap();
    assert_eq!(chain.balance(contract, token).await, 70);
    assert_eq!(
        chain
            .balance(Holder::User(alice.user_address()), token)
            .await,
        30
    );
}

#[test]
fn an_artifact_loads_from_its_directory_its_compiler_dir_or_its_ir() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../test-fixtures/contracts/counter");
    for path in [dir.clone(), dir.join("runtime-ir.cbor")] {
        let artifact = Artifact::load(&path).unwrap();
        assert_eq!(artifact.name(), "counter", "{}", path.display());
        assert!(artifact.circuits().iter().any(|c| c.name == "increment"));
    }
    let err = Artifact::load(&dir.join("no-such-dir")).unwrap_err();
    assert!(err.to_string().contains("no-such-dir"), "{err}");
}

#[tokio::test]
async fn an_artifact_loaded_from_bytes_deploys_and_is_maintained_like_one_on_disk() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../test-fixtures/contracts/counter");
    let ir = std::fs::read(dir.join("runtime-ir.cbor")).unwrap();
    let key = std::fs::read(dir.join("keys/increment.verifier")).unwrap();
    let counter = Artifact::from_bytes(
        "counter",
        &ir,
        [("increment".to_owned(), key)].into_iter().collect(),
    )
    .unwrap();
    assert_eq!(counter.summary().manifest.verifier_keys, 1);

    let chain = Chain::simulator();
    let id = chain
        .deploy(
            &counter,
            RuntimeValue::Null,
            Arc::new(NoWitnesses),
            RuntimeValue::Null,
            &alice(),
        )
        .await
        .unwrap();
    chain
        .call(id, "increment", RuntimeValue::Null, &alice())
        .await
        .unwrap();
    assert_eq!(chain.read(id, "round").await.unwrap(), RuntimeValue::Int(1));
}
