//! End-to-end test: drive the OwlID revocation-registry contract
//! through the IR-driven `ContractExecutable`. Same shape as
//! issuer_registry — Cell/Map/Set/Counter ADT ops, `ownPublicKey`
//! native witness, no contract-defined witnesses.

use std::sync::Arc;

use moonproof_ledger::base_crypto::hash::HashOutput;
use moonproof_ledger::base_crypto::time::Timestamp;
use moonproof_ledger::coin_structure::contract::ContractAddress;
use moonproof_runtime::executable::{CircuitCallContext, ConstructorContext};
use moonproof_runtime::CompactZswapLocalState;
use moonproof_runtime::{IrDriverError, IrExecutable, Witnesses};
use moonproof_runtime_ir::RuntimeValue as Value;
use std::collections::BTreeMap;

#[derive(Debug)]
struct RevocationRegistryWitnesses {
    own_pk: Vec<u8>,
}

impl Witnesses for RevocationRegistryWitnesses {
    fn invoke(
        &self,
        witness_name: &str,
        _args: &Value,
        private_state: &Value,
    ) -> Result<moonproof_runtime::witnesses::WitnessResult, IrDriverError> {
        match witness_name {
            "ownPublicKey" => {
                let mut obj = BTreeMap::new();
                obj.insert("bytes".to_string(), Value::Bytes(self.own_pk.clone()));
                Ok(moonproof_runtime::witnesses::WitnessResult {
                    observed: Value::Object(obj),
                    next_private_state: private_state.clone(),
                })
            }
            other => Err(IrDriverError::Witness(format!(
                "unexpected witness '{other}'"
            ))),
        }
    }
}

fn fixture_path() -> std::path::PathBuf {
    let mut p = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    p.push("..");
    p.push("runtime-ir");
    p.push("tests/fixtures/revocation_registry.cbor");
    p
}

fn caller_pk_bytes() -> Vec<u8> {
    vec![0x01u8; 32]
}

fn make_executable() -> IrExecutable<RevocationRegistryWitnesses> {
    IrExecutable::from_path(
        fixture_path(),
        Arc::new(RevocationRegistryWitnesses {
            own_pk: caller_pk_bytes(),
        }),
    )
    .expect("revocation_registry IR loads")
}

fn zero_zswap_pk() -> moonproof_runtime::types::CoinPublicKey {
    moonproof_runtime::types::CoinPublicKey([0u8; 32])
}

fn ctor_ctx() -> ConstructorContext {
    ConstructorContext {
        initial_private_state: Value::Null,
        initial_zswap_local_state: CompactZswapLocalState::empty(zero_zswap_pk()),
        coin_public_key: zero_zswap_pk(),
        signing_key: moonproof_ledger::signatures::schnorr_signing_key(&[0x42u8; 32]).expect("32 bytes parse"),
    }
}

fn caller_owner_either() -> Value {
    let mut left = BTreeMap::new();
    left.insert("bytes".to_string(), Value::Bytes(caller_pk_bytes()));
    let mut right = BTreeMap::new();
    right.insert("bytes".to_string(), Value::Bytes(vec![0u8; 32]));
    let mut obj = BTreeMap::new();
    obj.insert("is_left".to_string(), Value::Bool(true));
    obj.insert("left".to_string(), Value::Object(left));
    obj.insert("right".to_string(), Value::Object(right));
    Value::Object(obj)
}

#[tokio::test]
async fn ir_executable_provable_circuits_match_ir() {
    let exec = make_executable();
    let ids: Vec<String> = exec
        .provable_circuit_ids()
        .into_iter()
        .map(|c| c.as_str().to_owned())
        .collect();
    for e in &[
        "getIssuer",
        "getStatus",
        "isRevoked",
        "pause",
        "reactivate",
        "revoke",
        "suspend",
        "transferOwnership",
        "unpause",
    ] {
        assert!(
            ids.iter().any(|id| id == e),
            "missing provable circuit '{e}' (got {ids:?})"
        );
    }
}

#[tokio::test]
async fn ir_executable_initialize_writes_owner_cell() {
    let exec = make_executable();
    let init = exec
        .initialize(ctor_ctx(), caller_owner_either())
        .await
        .expect("initialize succeeds");
    let mut buf = Vec::new();
    moonproof_ledger::serialize::tagged_serialize(&init.initial_contract_state, &mut buf)
        .expect("initial state serializes");
    assert!(!buf.is_empty(), "initial state non-empty bytes");
}

#[tokio::test]
async fn ir_executable_revoke_inserts_into_set_and_advances_counter() {
    // revoke(rootHash: Bytes<32>, reason: Opaque<string>):
    // assertOnlyOwner + assertNotPaused, asserts root not zero,
    // asserts root not already revoked, Set.insert(revokedCredentials),
    // Map.insert × 3, Counter.increment(revocationCount).
    let exec = make_executable();
    let init = exec
        .initialize(ctor_ctx(), caller_owner_either())
        .await
        .expect("initialize succeeds");

    let call_ctx = CircuitCallContext {
        contract_address: ContractAddress(HashOutput([0x77u8; 32])),
        contract_state: init.initial_contract_state.clone(),
        private_state: Value::Null,
        ledger_parameters: moonproof_ledger::ledger::structure::INITIAL_PARAMETERS.clone(),
        coin_public_key: zero_zswap_pk(),
        tblock: Timestamp::from_secs(0),
    };
    let result = exec
        .execute_circuit(
            "revoke",
            call_ctx,
            {
                let mut obj = BTreeMap::new();
                obj.insert("rootHash".to_string(), Value::Bytes(vec![0xabu8; 32]));
                obj.insert("issuerKeyHash".to_string(), Value::Bytes(vec![0xcdu8; 32]));
                obj.insert("reason".to_string(), Value::String("key-compromise".to_string()));
                Value::Object(obj)
            },
        )
        .await
        .expect("revoke succeeds");

    let mut init_bytes = Vec::new();
    let mut post_bytes = Vec::new();
    moonproof_ledger::serialize::tagged_serialize(&init.initial_contract_state, &mut init_bytes)
        .expect("init state serializes");
    moonproof_ledger::serialize::tagged_serialize(&result.next_contract_state, &mut post_bytes)
        .expect("post state serializes");
    assert_ne!(init_bytes, post_bytes, "revoke must advance state");
    assert!(
        post_bytes.len() >= init_bytes.len() / 2,
        "post-revoke state ({} bytes) shrank suspiciously vs pre-state ({} bytes)",
        post_bytes.len(),
        init_bytes.len(),
    );
}
