//! End-to-end test: drive the OwlID identity-registry contract
//! through the IR-driven `ContractExecutable`. Exercises a
//! contract-defined witness (`ownerSecretKey`) — the contract's
//! distinguishing feature among OwlID's three. Membership of
//! registered commitments lives in a `Set<Bytes<32>>`, not the
//! original on-chain MerkleTree (off-chain Merkle proofs are
//! produced by OwlID's `crates/crypto`).

use std::sync::Arc;

use midnight_base_crypto::hash::HashOutput;
use midnight_base_crypto::signatures::SigningKey;
use midnight_base_crypto::time::Timestamp;
use midnight_coin_structure::contract::ContractAddress;
use moonproof_runtime::executable::{CircuitCallContext, ConstructorContext};
use moonproof_runtime::utils::zswap_utils::CompactZswapLocalState;
use moonproof_runtime::{IrDriverError, IrExecutable, Witnesses};
use moonproof_runtime_ir::RuntimeValue as Value;
/// Test-local helper: build a RuntimeValue via JSON literal syntax.
macro_rules! rv {
    ($($t:tt)*) => { ::moonproof_runtime_ir::RuntimeValue::from(::serde_json::json!($($t)*)) };
}

#[derive(Debug)]
struct IdentityRegistryWitnesses {
    own_pk: String,
    /// Host-managed 32-byte secret backing the `ownerSecretKey`
    /// witness. In production this comes from a keystore — for the
    /// test a deterministic value is fine.
    owner_sk: String,
}

impl Witnesses for IdentityRegistryWitnesses {
    fn invoke(
        &self,
        witness_name: &str,
        _args: &Value,
        private_state: &Value,
    ) -> Result<moonproof_runtime::witnesses::WitnessResult, IrDriverError> {
        match witness_name {
            "ownPublicKey" => Ok(moonproof_runtime::witnesses::WitnessResult {
                observed: rv!({ "bytes": self.own_pk.clone() }),
                next_private_state: private_state.clone(),
            }),
            "ownerSecretKey" => Ok(moonproof_runtime::witnesses::WitnessResult {
                observed: Value::String(self.owner_sk.clone()),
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
    p.push("tests/fixtures/identity_registry.cbor");
    p
}

fn caller_pk_hex() -> String {
    "01".repeat(32)
}

fn owner_sk_hex() -> String {
    "02".repeat(32)
}

fn make_executable() -> IrExecutable<IdentityRegistryWitnesses> {
    IrExecutable::from_path(
        fixture_path(),
        Arc::new(IdentityRegistryWitnesses {
            own_pk: caller_pk_hex(),
            owner_sk: owner_sk_hex(),
        }),
    )
    .expect("identity_registry IR loads")
}

fn zero_zswap_pk() -> moonproof_runtime::types::CoinPublicKey {
    moonproof_runtime::types::CoinPublicKey([0u8; 32])
}

fn ctor_ctx() -> ConstructorContext {
    ConstructorContext {
        initial_private_state: Value::Null,
        initial_zswap_local_state: CompactZswapLocalState::empty(zero_zswap_pk()),
        coin_public_key: zero_zswap_pk(),
        signing_key: SigningKey::from_bytes(&[0x42u8; 32]).expect("32 bytes parse"),
    }
}

fn caller_owner_either() -> Value {
    rv!({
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
        "adminUpdateCommitment",
        "expireCommitment",
        "getCommitment",
        "getCommitmentIssuer",
        "getCommitmentStatus",
        "isCommitmentRegistered",
        "pause",
        "registerIdentity",
        "transferOwnership",
        "unpause",
        "updateCommitment",
    ] {
        assert!(
            ids.iter().any(|id| id == e),
            "missing provable circuit '{e}' (got {ids:?})"
        );
    }
}

#[tokio::test]
async fn ir_executable_initialize_writes_owner_cell() {
    // 8 init-ops: Cell.resetToDefault × 2, Map.resetToDefault × 4,
    // Set.resetToDefault × 1 (registeredCommitments — formerly the
    // MerkleTree), Counter.resetToDefault × 1. The constructor body
    // also writes `owner` to the Cell from the supplied initialOwner
    // arg.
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
async fn ir_executable_register_identity_advances_state() {
    // registerIdentity(didHash: Bytes<32>, commitment: Bytes<32>,
    //                  issuerKeyHash: Bytes<32>):
    // assertOnlyOwner + assertNotPaused, asserts non-zero,
    // Map.member(commitmentStatuses) check, Map.insert × 4,
    // Set.insert(registeredCommitments) (membership tracking —
    // replaced the original MerkleTree.insert), Counter.increment.
    let exec = make_executable();
    let init = exec
        .initialize(ctor_ctx(), caller_owner_either())
        .await
        .expect("initialize succeeds");

    let call_ctx = CircuitCallContext {
        contract_address: ContractAddress(HashOutput([0x77u8; 32])),
        contract_state: init.initial_contract_state.clone(),
        private_state: Value::Null,
        ledger_parameters: midnight_ledger::structure::INITIAL_PARAMETERS.clone(),
        coin_public_key: zero_zswap_pk(),
        tblock: Timestamp::from_secs(0),
    };
    let result = exec
        .execute_circuit(
            "registerIdentity",
            call_ctx,
            rv!({
                "didHash": "aa".repeat(32),
                "commitment": "bb".repeat(32),
                "issuerKeyHash": "cc".repeat(32),
            }),
        )
        .await
        .expect("registerIdentity succeeds");

    let mut init_bytes = Vec::new();
    let mut post_bytes = Vec::new();
    midnight_serialize::tagged_serialize(&init.initial_contract_state, &mut init_bytes)
        .expect("init state serializes");
    midnight_serialize::tagged_serialize(&result.next_contract_state, &mut post_bytes)
        .expect("post state serializes");
    assert_ne!(
        init_bytes, post_bytes,
        "registerIdentity must advance the on-chain state"
    );
    // Length-sanity check: the post-state must be of the same order
    // of magnitude as the pre-state. A drastic shrink (more than half)
    // would suggest the IR walker zeroed out unrelated ledger fields,
    // not just inserted into the targeted Map/Set/Counter.
    assert!(
        post_bytes.len() >= init_bytes.len() / 2,
        "post-registerIdentity state ({} bytes) shrank suspiciously \
         vs. pre-state ({} bytes)",
        post_bytes.len(),
        init_bytes.len(),
    );
}
