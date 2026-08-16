//! End-to-end test: drive the OwlID issuer-registry contract through
//! the IR-driven `ContractExecutable`. Exercises construct extensions
//! that the registry-shape contract doesn't reach — `Cell.write`
//! constructor body, native callbacks (`ownPublicKey`,
//! `persistentHash`), Map/Set/Counter ADT-ops, the cross-circuit
//! helper dispatch (`left`, `assertOnlyOwner`, `assertNotPaused`),
//! struct-typed args + return values.

use std::sync::Arc;

use moonproof_ledger::base_crypto::hash::HashOutput;
use moonproof_ledger::base_crypto::time::Timestamp;
use moonproof_ledger::coin_structure::contract::ContractAddress;
use moonproof_runtime::executable::{CircuitCallContext, ConstructorContext};
use moonproof_runtime::CompactZswapLocalState;
use moonproof_runtime::{IrDriverError, IrExecutable, Witnesses};
use moonproof_runtime_ir::RuntimeValue as Value;

/// Witness provider for issuer_registry. The contract has no entries
/// in `witnesses[]`, but the IR has `natives[]` with class=witness
/// (`ownPublicKey`) — host-injected at call-time.
#[derive(Debug)]
struct IssuerRegistryWitnesses {
    /// 32-byte caller public key (raw bytes).
    own_pk: Vec<u8>,
}

impl Witnesses for IssuerRegistryWitnesses {
    fn invoke(
        &self,
        witness_name: &str,
        _args: &Value,
        private_state: &Value,
    ) -> Result<moonproof_runtime::witnesses::WitnessResult, IrDriverError> {
        match witness_name {
            "ownPublicKey" => {
                let mut obj = std::collections::BTreeMap::new();
                obj.insert("bytes".to_string(), Value::Bytes(self.own_pk.clone()));
                Ok(moonproof_runtime::witnesses::WitnessResult {
                    observed: Value::Object(obj),
                    next_private_state: private_state.clone(),
                })
            }
            other => Err(IrDriverError::Witness(format!(
                "unexpected witness '{other}' (issuer_registry only uses ownPublicKey)"
            ))),
        }
    }
}

fn fixture_path() -> std::path::PathBuf {
    let mut p = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    p.push("..");
    p.push("runtime-ir");
    p.push("tests/fixtures/issuer_registry.cbor");
    p
}

fn caller_pk_bytes() -> Vec<u8> {
    vec![0x01u8; 32]
}

fn make_executable() -> IrExecutable<IssuerRegistryWitnesses> {
    IrExecutable::from_path(
        fixture_path(),
        Arc::new(IssuerRegistryWitnesses {
            own_pk: caller_pk_bytes(),
        }),
    )
    .expect("issuer_registry IR loads")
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
    // Either<ZswapCoinPublicKey, ContractAddress> with is_left=true,
    // left=caller_pk. The right branch must still carry a default
    // ContractAddress for the IR boundary, since the struct's wire
    // shape always has all fields.
    let mut left_obj = std::collections::BTreeMap::new();
    left_obj.insert("bytes".to_string(), Value::Bytes(caller_pk_bytes()));
    let mut right_obj = std::collections::BTreeMap::new();
    right_obj.insert("bytes".to_string(), Value::Bytes(vec![0u8; 32]));
    let mut obj = std::collections::BTreeMap::new();
    obj.insert("is_left".to_string(), Value::Bool(true));
    obj.insert("left".to_string(), Value::Object(left_obj));
    obj.insert("right".to_string(), Value::Object(right_obj));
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
    let expected: Vec<&str> = vec![
        "deactivateIssuer",
        "getIssuerKey",
        "getIssuerStatus",
        "isTrusted",
        "isTrustedByHash",
        "pause",
        "reactivateIssuer",
        "registerIssuer",
        "transferOwnership",
        "unpause",
    ];
    for e in &expected {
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
async fn ir_executable_pause_advances_state() {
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
        .execute_circuit("pause", call_ctx, Value::Null)
        .await
        .expect("pause succeeds");

    let mut init_bytes = Vec::new();
    let mut post_bytes = Vec::new();
    moonproof_ledger::serialize::tagged_serialize(&init.initial_contract_state, &mut init_bytes)
        .expect("init state serializes");
    moonproof_ledger::serialize::tagged_serialize(&result.next_contract_state, &mut post_bytes)
        .expect("post state serializes");
    assert_ne!(init_bytes, post_bytes, "pause must flip the paused cell");
    assert!(
        post_bytes.len() >= init_bytes.len() / 2,
        "post-pause state ({} bytes) shrank suspiciously vs pre-state ({} bytes)",
        post_bytes.len(),
        init_bytes.len(),
    );
}

#[tokio::test]
async fn ir_executable_register_issuer_inserts_into_map() {
    // registerIssuer(publicKey: Bytes<32>, name: Opaque<string>):
    // calls assertOnlyOwner + assertNotPaused, persistentHash(publicKey),
    // Map.member(issuerStatuses, keyHash), Map.insert × 3,
    // Set.insert(registeredIssuers), Counter.increment(issuerCount).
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
            "registerIssuer",
            call_ctx,
            {
                let mut obj = std::collections::BTreeMap::new();
                obj.insert("publicKey".to_string(), Value::Bytes(vec![0xabu8; 32]));
                obj.insert("name".to_string(), Value::String("issuer-1".to_string()));
                Value::Object(obj)
            },
        )
        .await
        .expect("registerIssuer succeeds");

    let mut init_bytes = Vec::new();
    let mut post_bytes = Vec::new();
    moonproof_ledger::serialize::tagged_serialize(&init.initial_contract_state, &mut init_bytes)
        .expect("init state serializes");
    moonproof_ledger::serialize::tagged_serialize(&result.next_contract_state, &mut post_bytes)
        .expect("post state serializes");
    assert_ne!(
        init_bytes, post_bytes,
        "registerIssuer must advance the on-chain state"
    );
    assert!(
        post_bytes.len() >= init_bytes.len() / 2,
        "post-registerIssuer state ({} bytes) shrank suspiciously vs pre-state ({} bytes)",
        post_bytes.len(),
        init_bytes.len(),
    );
}

#[tokio::test]
async fn ir_executable_get_issuer_status_returns_inactive_for_unknown_key() {
    // getIssuerStatus(keyHash: Bytes<32>) returns Enum<IssuerStatus>
    // (0=INACTIVE, 1=ACTIVE, 2=DEACTIVATED). For a fresh contract
    // every key hashes to INACTIVE. Drives Map.member + Map.lookup
    // ADT ops + Enum result encoding.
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
            "getIssuerStatus",
            call_ctx,
            Value::Bytes(vec![0xabu8; 32]),
        )
        .await
        .expect("getIssuerStatus succeeds");
    // For an unknown key the contract returns IssuerStatus::INACTIVE
    // (variant 0). Read circuits don't advance state.
    assert_eq!(result.result, Value::String("INACTIVE".to_string()));
}
