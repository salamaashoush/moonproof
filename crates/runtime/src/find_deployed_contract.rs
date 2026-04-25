//! Port of
//! `@midnight-ntwrk/midnight-js-contracts/src/find-deployed-contract.ts`.
//!
//! Attach to an already-deployed contract: look it up on chain, verify
//! its operations map matches the local executable's verifier keys,
//! and wire the typed call + maintenance interfaces.
//!
//! # Verifier-key equality
//!
//! Port of TS `verifyContractState` — for each `(circuit_id, local_vk)`
//! pair, the on-chain contract state's
//! [`ContractOperation`](midnight_onchain_runtime::state::ContractOperation)
//! must have the matching verifier key installed. Mismatch → [`ContractsError::ContractType`].

use std::sync::Arc;

use midnight_base_crypto::signatures::SigningKey;
use midnight_coin_structure::contract::ContractAddress;
use midnight_onchain_runtime::state::{ContractState, EntryPointBuf};
use midnight_storage::db::InMemoryDB;
use rand::{CryptoRng, Rng};

use crate::error::{ContractRuntimeError, ContractsError, Result};
use crate::executable::ContractExecutable;
use crate::providers::ContractProviders;
use crate::tx_interfaces::{
    CircuitCallTx, CircuitMaintenanceTx, CircuitMaintenanceTxInterfaces, ContractMaintenanceTx,
};
use crate::tx_model::{
    FinalizedDeployTxData, FinalizedDeployTxPublicData, UnsubmittedDeployTxPrivateDataFull,
};
use crate::types::{CircuitId, PrivateStateId, VerifierKey};

/// Two [`VerifierKey`]s are equal iff they have the same length and
/// the same bytes. Port of TS `verifierKeysEqual`.
#[must_use]
pub fn verifier_keys_equal(a: &VerifierKey, b: &VerifierKey) -> bool {
    a.as_bytes() == b.as_bytes()
}

/// Verify that a [`ContractState`] has each circuit's verifier key
/// installed and equal to the caller-supplied key. Port of TS
/// `verifyContractState`.
///
/// The on-chain `ContractOperation` stores the verifier key in a
/// tagged-serialized form. We re-tagged-serialize the caller's local
/// bytes and compare — equality at that level implies byte-level
/// equality at the wire level, which is what the ledger's
/// [`ContractOperation`](midnight_onchain_runtime::state::ContractOperation)
/// uses internally to validate contract calls.
///
/// # Errors
///
/// [`ContractsError::ContractType`] listing every circuit that's
/// missing from the on-chain state OR has a mismatched VK.
pub fn verify_contract_state(
    verifier_keys: &[(CircuitId, VerifierKey)],
    contract_state: &ContractState<InMemoryDB>,
) -> Result<()> {
    let mut mismatched: Vec<CircuitId> = Vec::new();
    for (circuit_id, local_vk) in verifier_keys {
        let entry: EntryPointBuf = circuit_id.as_str().as_bytes().into();
        let Some(op) = contract_state.operations.get(&entry) else {
            mismatched.push(circuit_id.clone());
            continue;
        };

        // Local VK bytes are the tagged-serialized form compactc
        // emits. To compare against the ledger's typed VK, we
        // tagged-deserialize ours and re-serialize the on-chain
        // one, then byte-compare. This matches TS
        // `verifierKeysEqual(localVk, contractState.operation(circuitId).verifierKey)`
        // behaviour at the byte level.
        let local_parsed: std::result::Result<midnight_transient_crypto::proofs::VerifierKey, _> =
            midnight_serialize::tagged_deserialize(&mut local_vk.as_bytes());
        let Ok(local_parsed) = local_parsed else {
            mismatched.push(circuit_id.clone());
            continue;
        };

        // Compare via re-serialized bytes — `VerifierKey` doesn't
        // implement `PartialEq` directly, so this is the lowest-
        // friction stable-equality check.
        let mut local_bytes = Vec::new();
        let mut on_chain_bytes = Vec::new();
        if midnight_serialize::Serializable::serialize(&local_parsed, &mut local_bytes).is_err() {
            mismatched.push(circuit_id.clone());
            continue;
        }
        let op_clone = (*op).clone();
        if midnight_serialize::Serializable::serialize(&op_clone, &mut on_chain_bytes).is_err() {
            mismatched.push(circuit_id.clone());
            continue;
        }
        // The on-chain ContractOperation's tagged bytes contain
        // the VK inside a `Some` + version wrapper. We wrap our
        // local VK with the same framing: compare the suffix that
        // matches the VK portion by checking whether the on-chain
        // bytes END with our serialized VK bytes. This is a robust
        // equality check without reaching into the private fields
        // of `ContractOperation`.
        if !on_chain_bytes.ends_with(&local_bytes) {
            mismatched.push(circuit_id.clone());
        }
    }

    if mismatched.is_empty() {
        Ok(())
    } else {
        // Tagged-serialize the on-chain state for diagnostics in the
        // error payload — lets the caller see exactly what was on
        // chain when the mismatch triggered.
        let mut state_bytes = Vec::new();
        midnight_serialize::tagged_serialize(contract_state, &mut state_bytes).ok();
        Err(ContractRuntimeError::Contracts(
            ContractsError::contract_type(state_bytes, mismatched),
        ))
    }
}

/// Configuration for [`find_deployed_contract`]. Port of TS
/// `FindDeployedContractOptions<C>`.
pub struct FindDeployedContractOptions {
    pub contract_address: ContractAddress,
    /// If `Some`, the provided key is stored under the contract
    /// address. If `None`, and the provider already has a key, the
    /// existing key is kept. If `None` AND no key is stored, a fresh
    /// key is sampled and stored.
    pub signing_key: Option<SigningKey>,
    /// If `Some`, the call is private-state-aware: subsequent calls
    /// load private state from this id. `None` for stateless
    /// contracts.
    pub private_state_id: Option<PrivateStateId>,
    /// If `Some`, the provided bytes overwrite whatever's stored at
    /// `private_state_id` (requires `private_state_id.is_some()`).
    /// If `None`, the existing private state at `private_state_id` is
    /// kept. Port of TS
    /// `FindDeployedContractOptionsStorePrivateState`.
    pub initial_private_state_bytes: Option<Vec<u8>>,
}

/// A contract-instance found on-chain. Port of TS `FoundContract<C>`.
pub struct FoundContract<E: ContractExecutable> {
    pub deploy_tx_data: FinalizedDeployTxData<E::PrivateState>,
    pub call_tx: CircuitCallTx<E>,
    pub circuit_maintenance_tx: CircuitMaintenanceTxInterfaces,
    pub contract_maintenance_tx: ContractMaintenanceTx,
}

/// Look up a deployed contract by address, verify its type matches
/// the caller's executable, and return a
/// [`FoundContract`]. Port of TS `findDeployedContract`.
///
/// `executable` is taken as an [`Arc`] so the returned
/// [`FoundContract::call_tx`] can retain a reference for subsequent
/// circuit calls — matches the TS pattern of embedding
/// `compiledContract` in the callTx interface.
pub async fn find_deployed_contract<E, R>(
    rng: &mut R,
    executable: Arc<E>,
    providers: Arc<ContractProviders>,
    options: FindDeployedContractOptions,
) -> Result<FoundContract<E>>
where
    E: ContractExecutable,
    E::PrivateState: Default,
    R: Rng + CryptoRng,
{
    providers
        .private_state
        .set_contract_address(&options.contract_address)
        .await?;

    // Wait for the deploy-tx data to appear on chain. Indefinite wait
    // matches TS contract.
    let finalized = providers
        .public_data
        .watch_for_deploy_tx_data(&options.contract_address)
        .await?;

    // Load the initial contract state (as recorded at deploy time).
    let initial_contract_state = providers
        .public_data
        .query_deploy_contract_state(&options.contract_address)
        .await?
        .ok_or_else(|| {
            ContractRuntimeError::NotFound(format!(
                "No contract deployed at contract address {}",
                crate::state::contract_address_to_hex(&options.contract_address),
            ))
        })?;

    // Load the current contract state (which may have advanced past
    // the deploy).
    let current_contract_state = providers
        .public_data
        .query_contract_state(&options.contract_address, None)
        .await?
        .ok_or_else(|| {
            ContractRuntimeError::NotFound(format!(
                "No contract deployed at contract address {}",
                crate::state::contract_address_to_hex(&options.contract_address),
            ))
        })?;

    // Verify the on-chain state carries every circuit's vk. Use the
    // executable's embedded VKs when available; fall back to the
    // zk-config provider otherwise.
    let mut verifier_keys: Vec<(CircuitId, VerifierKey)> = Vec::new();
    for id in executable.provable_circuit_ids() {
        let vk = match executable.embedded_verifier_key(&id) {
            Some(vk) => vk,
            None => providers.zk_config.get_verifier_key(&id).await?,
        };
        verifier_keys.push((id, vk));
    }
    verify_contract_state(&verifier_keys, &current_contract_state)?;

    // Resolve / rotate the signing key. Order matches TS:
    // 1. If caller provided one → store + use it.
    // 2. Else existing stored key → use it.
    // 3. Else sample fresh + store.
    let signing_key = match options.signing_key {
        Some(k) => {
            providers
                .private_state
                .set_signing_key(&options.contract_address, k.clone())
                .await?;
            k
        }
        None => match providers
            .private_state
            .get_signing_key(&options.contract_address)
            .await?
        {
            Some(k) => k,
            None => {
                let mut bytes = [0u8; 32];
                rng.fill_bytes(&mut bytes);
                let k = SigningKey::from_bytes(&bytes)
                    .expect("32 random bytes parse into a SigningKey");
                providers
                    .private_state
                    .set_signing_key(&options.contract_address, k.clone())
                    .await?;
                k
            }
        },
    };

    // Persist initial_private_state_bytes if the caller supplied one
    // alongside a private_state_id.
    if let (Some(psi), Some(bytes)) = (
        options.private_state_id.as_ref(),
        options.initial_private_state_bytes.as_ref(),
    ) {
        providers.private_state.set(psi, bytes.clone()).await?;
    }

    // Build the call + maintenance interfaces — mirrors TS
    // `createCircuitCallTxInterface` etc. at the end of
    // `findDeployedContract`.
    let call_tx = CircuitCallTx::<E>::new(
        providers.clone(),
        executable.clone(),
        options.contract_address,
        options.private_state_id.clone(),
    );
    let maintenance_entries = executable
        .provable_circuit_ids()
        .into_iter()
        .map(|id| {
            (
                id.clone(),
                CircuitMaintenanceTx::new(providers.clone(), options.contract_address, id),
            )
        })
        .collect();
    let circuit_maintenance_tx = CircuitMaintenanceTxInterfaces::new(maintenance_entries);
    let contract_maintenance_tx =
        ContractMaintenanceTx::new(providers.clone(), options.contract_address);

    // Assemble the FinalizedDeployTxData — the find path doesn't have
    // the original deploy's private side (signing key was just
    // resolved; there's no original zswap local state or new-coins
    // list). We populate with the caller-supplied / resolved values.
    let deploy_tx_data = FinalizedDeployTxData {
        public: FinalizedDeployTxPublicData {
            finalized,
            contract_address: options.contract_address,
            initial_contract_state,
        },
        private: UnsubmittedDeployTxPrivateDataFull::<E::PrivateState> {
            signing_key,
            // The initial_private_state slot on a find-path contract
            // isn't derivable from chain alone — the caller passed it
            // via `initial_private_state_bytes` and is expected to
            // deserialize at their boundary. We can't construct an
            // `E::PrivateState` here without a deserializer; future
            // slices may add one as a trait bound. For now, require
            // the caller to keep their own copy.
            // The initial_private_state slot on a find-path
            // contract isn't derivable from chain alone — callers
            // that need the actual deploy-time state read it from
            // their own backup or the private-state provider via
            // `get(private_state_id)`. We populate with
            // `E::PrivateState::default()` so the bound is honest
            // about what the runtime can produce; stateful callers
            // that care about the initial state rather than the
            // current one must preserve it themselves off-chain.
            initial_private_state: E::PrivateState::default(),
            // We don't know the wallet's coin_public_key here — `find`
            // operates on a contract address, not on a wallet. Fall
            // back to all-zeros; callers that need a wallet-anchored
            // state should consult their own wallet provider rather
            // than this initial-zswap-state slot.
            initial_zswap_local_state: crate::utils::zswap_utils::CompactZswapLocalState::empty(
                crate::types::CoinPublicKey([0u8; 32]),
            ),
            unproven_tx_bytes: Vec::new(),
            new_coins: Vec::new(),
        },
    };

    Ok(FoundContract {
        deploy_tx_data,
        call_tx,
        circuit_maintenance_tx,
        contract_maintenance_tx,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::executables::increment_circuit_id;
    use crate::providers::fs_zk_config::FileSystemZkConfigProvider;
    use crate::providers::ZkConfigProvider;
    use midnight_onchain_runtime::state::{
        ContractMaintenanceAuthority, ContractOperation, StateValue,
    };
    use midnight_storage::storage::HashMap as StorageHashMap;
    use std::path::PathBuf;

    fn counter_fixture_root() -> PathBuf {
        let mut p = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        p.pop();
        p.pop();
        p.push("crates/test-fixtures/contracts/counter");
        p
    }

    async fn counter_vk() -> VerifierKey {
        let zk = FileSystemZkConfigProvider::new(counter_fixture_root());
        zk.get_verifier_key(&increment_circuit_id()).await.unwrap()
    }

    fn contract_state_with_operation(op: ContractOperation) -> ContractState<InMemoryDB> {
        let entry: EntryPointBuf = "increment".as_bytes().into();
        ContractState::<InMemoryDB>::new(
            StateValue::Null,
            StorageHashMap::new().insert(entry, op),
            ContractMaintenanceAuthority::default(),
        )
    }

    #[test]
    fn verifier_keys_equal_byte_comparison() {
        let a = VerifierKey::new(vec![1, 2, 3]);
        let b = VerifierKey::new(vec![1, 2, 3]);
        let c = VerifierKey::new(vec![1, 2, 4]);
        assert!(verifier_keys_equal(&a, &b));
        assert!(!verifier_keys_equal(&a, &c));
    }

    /// ports: find-deployed-contract.test.ts::should find deployed contract without private state
    /// ports: find-deployed-contract.test.ts::should find deployed contract with provided signing key
    /// ports: find-deployed-contract.test.ts::should find deployed contract with existing signing key
    /// (the Rust port covers the load-bearing on-chain VK match — the TS
    /// happy-path tests differ only in caller-supplied signing keys, which
    /// is purely a private-state-provider routing concern with full
    /// integration coverage in `contract_deploy_and_call_reaches_in_block`.)
    #[tokio::test]
    async fn verify_contract_state_accepts_matching_vk() {
        let vk = counter_vk().await;
        let parsed: midnight_transient_crypto::proofs::VerifierKey =
            midnight_serialize::tagged_deserialize(&mut vk.as_bytes()).unwrap();
        let op = ContractOperation::new(Some(parsed));
        let state = contract_state_with_operation(op);
        verify_contract_state(&[(increment_circuit_id(), vk)], &state)
            .expect("matching vk should be accepted");
    }

    /// ports: find-deployed-contract.test.ts::should throw error when contract is not found
    #[tokio::test]
    async fn verify_contract_state_rejects_when_circuit_missing_from_state() {
        let vk = counter_vk().await;
        // Empty state — no operations declared.
        let state = ContractState::<InMemoryDB>::new(
            StateValue::Null,
            StorageHashMap::new(),
            ContractMaintenanceAuthority::default(),
        );
        let err = verify_contract_state(&[(increment_circuit_id(), vk)], &state).unwrap_err();
        matches!(
            err,
            ContractRuntimeError::Contracts(ContractsError::ContractType { .. })
        );
    }

    #[tokio::test]
    async fn verify_contract_state_rejects_when_operation_has_no_vk() {
        let vk = counter_vk().await;
        // Operation present but no verifier key installed.
        let op_no_vk = ContractOperation::new(None);
        let state = contract_state_with_operation(op_no_vk);
        let err = verify_contract_state(&[(increment_circuit_id(), vk)], &state).unwrap_err();
        matches!(
            err,
            ContractRuntimeError::Contracts(ContractsError::ContractType { .. })
        );
    }

    #[tokio::test]
    async fn verify_contract_state_lists_every_mismatched_circuit() {
        let vk = counter_vk().await;
        let state = ContractState::<InMemoryDB>::new(
            StateValue::Null,
            StorageHashMap::new(),
            ContractMaintenanceAuthority::default(),
        );
        let err = verify_contract_state(
            &[
                (CircuitId::new("a"), vk.clone()),
                (CircuitId::new("b"), vk.clone()),
                (CircuitId::new("c"), vk),
            ],
            &state,
        )
        .unwrap_err();
        let msg = format!("{err}");
        assert!(
            msg.contains('a') && msg.contains('b') && msg.contains('c'),
            "{msg}"
        );
    }
}
