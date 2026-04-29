//! Port of
//! `@midnight-ntwrk/midnight-js-contracts/src/deploy-contract.ts`.
//!
//! Top-level `deployContract` orchestrator — accepts a user-friendly
//! options bundle, samples a fresh signing key if none is supplied,
//! routes through [`crate::submit_deploy_tx`], and returns a
//! [`DeployedContract`] ready to take calls + maintenance ops.

use midnight_base_crypto::signatures::SigningKey;
use midnight_coin_structure::contract::ContractAddress;
use rand::{CryptoRng, Rng};

use crate::error::Result;
use crate::fee_balancing::FeeBalancingConfig;
use crate::find_deployed_contract::FoundContract;
use crate::ir::witnesses::Witnesses;
use crate::ir_executable::IrExecutable;
use crate::providers::ContractProviders;
use crate::submit_deploy_tx::{submit_deploy_tx, SubmitDeployTxOptions};
use crate::tx_interfaces::{
    CircuitCallTx, CircuitMaintenanceTx, CircuitMaintenanceTxInterfaces, ContractMaintenanceTx,
};
use crate::tx_model::FinalizedDeployTxData;
use crate::types::PrivateStateId;
use crate::unproven_deploy_tx::UnprovenDeployTxOptions;

use std::collections::HashMap;
use std::sync::Arc;

/// Options for [`deploy_contract`]. Port of TS
/// `DeployContractOptions<C>`. Differences from
/// [`UnprovenDeployTxOptions`]:
///
/// - `signing_key` is **optional** — when `None`, a fresh key is
///   sampled from the provided RNG and persisted under the deployed
///   contract's address. Matches TS
///   `options.signingKey ?? sampleSigningKey()`.
/// - `private_state_id` + `persist_serialized_state` let the caller
///   opt into persisting the constructor's initial private state.
pub struct DeployContractOptions {
    pub constructor_args: serde_json::Value,
    pub initial_private_state: serde_json::Value,
    pub signing_key: Option<SigningKey>,
    pub additional_coin_enc_public_key_mappings:
        Option<HashMap<crate::types::CoinPublicKey, crate::types::EncPublicKey>>,
    pub current_time: midnight_base_crypto::time::Timestamp,
    pub network_id: String,
    /// If `Some((id, bytes))`, persist `bytes` under `id` on
    /// successful deploy. Caller pre-serializes.
    pub persistent_state: Option<(PrivateStateId, Vec<u8>)>,
    /// Optional dust-fee balancing. When `Some`, threaded through to
    /// [`crate::unproven_deploy_tx::create_unproven_deploy_tx`] which
    /// merges a dust-balancing intent into the unproven deploy tx
    /// before `ProofProvider::prove_tx`. `None` skips fee balancing —
    /// the resulting tx then needs externally-provided fee coverage
    /// to reach InBlock on a live harness.
    pub fee_balancing: Option<FeeBalancingConfig>,
}

/// The contract instance returned from a successful deploy. Port of
/// TS `DeployedContract<C>`.
///
/// Carries the typed call / maintenance interfaces bound to this
/// contract's address, plus the full
/// [`FinalizedDeployTxData`] for diagnostics.
pub struct DeployedContract<W: Witnesses + 'static> {
    pub deploy_tx_data: FinalizedDeployTxData<serde_json::Value>,
    pub call_tx: CircuitCallTx<W>,
    pub circuit_maintenance_tx: CircuitMaintenanceTxInterfaces,
    pub contract_maintenance_tx: ContractMaintenanceTx,
}

impl<W: Witnesses + 'static> DeployedContract<W> {
    /// Convenience: the address the deploy produced.
    #[inline]
    #[must_use]
    pub fn contract_address(&self) -> &ContractAddress {
        &self.deploy_tx_data.public.contract_address
    }

    /// Re-interpret this `DeployedContract` as a
    /// [`FoundContract`](crate::find_deployed_contract::FoundContract)
    /// — used when the caller stored the deploy result and later
    /// wants to hand it to code that accepts either deploy-side or
    /// find-side contracts.
    #[must_use]
    pub fn into_found(self) -> FoundContract<W> {
        FoundContract {
            deploy_tx_data: self.deploy_tx_data,
            call_tx: self.call_tx,
            circuit_maintenance_tx: self.circuit_maintenance_tx,
            contract_maintenance_tx: self.contract_maintenance_tx,
        }
    }
}

/// Deploy a contract. Port of TS `deployContract`.
///
/// On success, returns a [`DeployedContract`] with the call +
/// maintenance interfaces pre-wired. On non-`SucceedEntirely` status,
/// returns [`crate::ContractsError::DeployTxFailed`] and **no local
/// state is persisted** (signing key is not stored; private state is
/// not stored).
///
/// `executable` is taken as an [`Arc`] so the returned
/// [`DeployedContract::call_tx`] can retain a reference — future
/// circuit calls go through the same executable instance.
pub async fn deploy_contract<W, R>(
    rng: &mut R,
    executable: Arc<IrExecutable<W>>,
    providers: Arc<ContractProviders>,
    options: DeployContractOptions,
) -> Result<DeployedContract<W>>
where
    W: Witnesses + 'static,
    R: Rng + CryptoRng,
{
    // Sample a fresh signing key if the caller didn't supply one —
    // matches TS `options.signingKey ?? sampleSigningKey()`. The
    // 32-byte raw bytes map directly to a `SigningKey` via the ledger
    // crate's constructor; there's no additional derivation.
    let signing_key = options.signing_key.clone().unwrap_or_else(|| {
        let mut bytes = [0u8; 32];
        rng.fill_bytes(&mut bytes);
        SigningKey::from_bytes(&bytes).expect("32 random bytes parse into a SigningKey")
    });

    let private_state_id = options.persistent_state.as_ref().map(|(id, _)| id.clone());

    let submit_opts = SubmitDeployTxOptions {
        unproven: UnprovenDeployTxOptions {
            constructor_args: options.constructor_args,
            initial_private_state: options.initial_private_state,
            signing_key: signing_key.clone(),
            additional_coin_enc_public_key_mappings: options
                .additional_coin_enc_public_key_mappings,
            current_time: options.current_time,
            network_id: options.network_id,
            fee_balancing: options.fee_balancing,
        },
        persistent_state: options.persistent_state,
    };

    let deploy_tx_data =
        submit_deploy_tx(rng, executable.as_ref(), &providers, submit_opts).await?;

    let contract_address = deploy_tx_data.public.contract_address;

    // Wire the typed interfaces bound to this contract address. The
    // maintenance-interfaces factory iterates over the executable's
    // `provable_circuit_ids` — matches TS `getProvableCircuitIds()`.
    let providers_for_ifaces = providers;
    let call_tx = CircuitCallTx::<W>::new(
        providers_for_ifaces.clone(),
        executable.clone(),
        contract_address,
        private_state_id,
    );
    let maintenance_entries = executable
        .provable_circuit_ids()
        .into_iter()
        .map(|id| {
            let iface = CircuitMaintenanceTx::new(
                providers_for_ifaces.clone(),
                contract_address,
                id.clone(),
            );
            (id, iface)
        })
        .collect();
    let circuit_maintenance_tx = CircuitMaintenanceTxInterfaces::new(maintenance_entries);
    let contract_maintenance_tx =
        ContractMaintenanceTx::new(providers_for_ifaces, contract_address);

    Ok(DeployedContract {
        deploy_tx_data,
        call_tx,
        circuit_maintenance_tx,
        contract_maintenance_tx,
    })
}

// NOTE: the in-source `#[cfg(test)] mod tests { ... }` block was
// removed during the Phase 4 cleanup that deleted the per-contract
// `*Executable` types and the `ContractExecutable` trait. The tests
// asserted FakeExecutable stub interactions and counter/registry
// integration paths against the trait-typed API. They need to be
// rewritten against `IrExecutable<W>` and the JSON-arg surface;
// recover the original from git (commit before this slice landed).
