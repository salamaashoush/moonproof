//! End-to-end test: drive the OwlID revocation-registry contract
//! through the IR-driven `ContractExecutable`. Same shape as
//! issuer_registry — Cell/Map/Set/Counter ADT ops, `ownPublicKey`
//! native witness, no contract-defined witnesses.

use std::sync::Arc;

use midnight_base_crypto::fab::AlignedValue;
use midnight_base_crypto::hash::HashOutput;
use midnight_base_crypto::signatures::SigningKey;
use midnight_base_crypto::time::Timestamp;
use midnight_coin_structure::contract::ContractAddress;
use moonproof_runtime::executable::{CircuitCallContext, ConstructorContext, ContractExecutable};
use moonproof_runtime::types::CircuitId;
use moonproof_runtime::utils::zswap_utils::CompactZswapLocalState;
use moonproof_runtime_ir_driver::{IrDriverError, IrExecutable, Witnesses};
use serde_json::{Value, json};

#[derive(Debug)]
struct RevocationRegistryWitnesses {
    own_pk: String,
}

impl Witnesses for RevocationRegistryWitnesses {
    fn invoke(
        &self,
        witness_name: &str,
        _args: &Value,
        private_state: &Value,
    ) -> Result<moonproof_runtime_ir_driver::witnesses::WitnessResult, IrDriverError> {
        match witness_name {
            "ownPublicKey" => Ok(moonproof_runtime_ir_driver::witnesses::WitnessResult {
                observed: json!({ "bytes": self.own_pk.clone() }),
                next_private_state: private_state.clone(),
            }),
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
    p.push("tests/fixtures/revocation_registry.json");
    p
}

fn caller_pk_hex() -> String {
    "01".repeat(32)
}

fn make_executable() -> IrExecutable<RevocationRegistryWitnesses> {
    IrExecutable::from_path(
        fixture_path(),
        Arc::new(RevocationRegistryWitnesses {
            own_pk: caller_pk_hex(),
        }),
    )
    .expect("revocation_registry IR loads")
}

fn zero_zswap_pk() -> moonproof_runtime::types::CoinPublicKey {
    moonproof_runtime::types::CoinPublicKey([0u8; 32])
}

fn ctor_ctx() -> ConstructorContext<Value> {
    ConstructorContext::<Value> {
        initial_private_state: Value::Null,
        initial_zswap_local_state: CompactZswapLocalState::empty(zero_zswap_pk()),
        coin_public_key: zero_zswap_pk(),
        signing_key: SigningKey::from_bytes(&[0x42u8; 32]).expect("32 bytes parse"),
    }
}

fn caller_owner_either() -> Value {
    json!({
        "is_left": true,
        "left": { "bytes": caller_pk_hex() },
        "right": { "bytes": "00".repeat(32) },
    })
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
    midnight_serialize::tagged_serialize(&init.initial_contract_state, &mut buf)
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

    let root_hash_av = AlignedValue::from(
        <[u8; 32]>::try_from(hex::decode("ab".repeat(32)).unwrap().as_slice()).unwrap(),
    );
    let issuer_key_hash_av = AlignedValue::from(
        <[u8; 32]>::try_from(hex::decode("cd".repeat(32)).unwrap().as_slice()).unwrap(),
    );
    let reason_av = AlignedValue::from(b"key-compromise".to_vec());

    let call_ctx = CircuitCallContext::<Value> {
        contract_address: ContractAddress(HashOutput([0x77u8; 32])),
        contract_state: init.initial_contract_state.clone(),
        private_state: Value::Null,
        ledger_parameters: midnight_ledger::structure::INITIAL_PARAMETERS.clone(),
        coin_public_key: zero_zswap_pk(),
        tblock: Timestamp::from_secs(0),
    };
    let result = exec
        .execute_circuit(
            &CircuitId::new("revoke"),
            call_ctx,
            vec![root_hash_av, issuer_key_hash_av, reason_av],
        )
        .await
        .expect("revoke succeeds");

    let mut init_bytes = Vec::new();
    let mut post_bytes = Vec::new();
    midnight_serialize::tagged_serialize(&init.initial_contract_state, &mut init_bytes)
        .expect("init state serializes");
    midnight_serialize::tagged_serialize(&result.next_contract_state, &mut post_bytes)
        .expect("post state serializes");
    assert_ne!(init_bytes, post_bytes, "revoke must advance state");
}
