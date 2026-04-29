//! Port of
//! `@midnight-ntwrk/midnight-js-contracts/src/submit-deploy-tx.ts`.
//!
//! `submit_deploy_tx` = create unproven deploy tx → submit + wait for
//! finalization → persist private state + signing key on success.
//!
//! # Failure behavior (matches TS contract)
//!
//! - **Guaranteed phase failure**: tx not included in chain, error
//!   thrown, **no** local state persisted.
//! - **Fallible phase failure**: tx recorded on chain with partial
//!   success, error thrown, **no** local state persisted.
//! - **SucceedEntirely**: private state + signing key persisted in
//!   this order:
//!   1. `set_contract_address` on the private-state provider (scopes
//!      the namespace).
//!   2. `set(private_state_id, bytes)` if the caller supplied one.
//!   3. `set_signing_key(address, key)`.
//!
//! # Private-state serialization
//!
//! `PrivateStateProvider::set` takes opaque `Vec<u8>`. The caller
//! pre-serializes their private state into the
//! [`SubmitDeployTxOptions::persistent_state`] tuple — keeps the
//! runtime agnostic to serde-vs-bincode-vs-postcard choice.

use rand::{CryptoRng, Rng};

use crate::error::{ContractRuntimeError, ContractsError, Result};
use crate::ir::witnesses::Witnesses;
use crate::ir_executable::IrExecutable;
use crate::providers::ContractProviders;
use crate::submit_tx::{submit_tx, SubmitTxOptions};
use crate::tx_model::{FinalizedDeployTxData, FinalizedDeployTxPublicData};
use crate::types::PrivateStateId;
use crate::unproven_deploy_tx::{create_unproven_deploy_tx, UnprovenDeployTxOptions};

/// Configuration for [`submit_deploy_tx`].
pub struct SubmitDeployTxOptions {
    /// Unproven-side options — constructor args, signing key, etc.
    /// Consumed (not borrowed) because [`create_unproven_deploy_tx`]
    /// needs to move the executable's `serde_json::Value` and
    /// `serde_json::Value` through the pipeline.
    pub unproven: UnprovenDeployTxOptions,
    /// If `Some((id, bytes))`, persist `bytes` under `id` in the
    /// private-state provider on successful submission. Callers
    /// serialize `serde_json::Value` to bytes themselves — the runtime
    /// doesn't impose a serde-format choice.
    pub persistent_state: Option<(PrivateStateId, Vec<u8>)>,
}

/// Build, submit, and finalize a contract deploy transaction.
///
/// Port of TS `submitDeployTx`. On `SucceedEntirely`, the initial
/// private state (if supplied) and signing key are persisted to the
/// private-state provider. On any other status, a
/// [`ContractsError::DeployTxFailed`] is returned and **no local
/// state is persisted**.
pub async fn submit_deploy_tx<W, R>(
    rng: &mut R,
    executable: &IrExecutable<W>,
    providers: &ContractProviders,
    options: SubmitDeployTxOptions,
) -> Result<FinalizedDeployTxData<serde_json::Value>>
where
    W: Witnesses + 'static,
    R: Rng + CryptoRng,
{
    // (1) Build the unproven deploy tx — runs the constructor, wraps
    // the resulting ContractDeploy in a Transaction, tagged-serializes
    // into bytes the proof provider can consume.
    let unproven = create_unproven_deploy_tx(rng, executable, providers, options.unproven).await?;

    // (2) Submit + wait for finalization via the three-stage
    // submit_tx pipeline.
    let submit_opts = SubmitTxOptions::for_deploy(unproven.private.unproven_tx_bytes.clone());
    let finalized = submit_tx(providers, &submit_opts).await?;

    // (3) On non-success, fail loudly with a structured error that
    // carries the finalized tx data for diagnostics — matches TS
    // `DeployTxFailedError(finalizedTxData)`.
    if !finalized.status.is_success() {
        return Err(ContractRuntimeError::Contracts(
            ContractsError::deploy_tx_failed(finalized),
        ));
    }

    // (4) Scope + persist. Ordering matches TS exactly — address
    // first, state second, signing key third.
    providers
        .private_state
        .set_contract_address(&unproven.public.contract_address)
        .await?;
    if let Some((psi, bytes)) = options.persistent_state {
        providers.private_state.set(&psi, bytes).await?;
    }
    providers
        .private_state
        .set_signing_key(
            &unproven.public.contract_address,
            unproven.private.signing_key.clone(),
        )
        .await?;

    // (5) Assemble the finalized deploy result — combines the
    // unproven-side private data (signing key, new coins, etc.) with
    // the finalized public data (tx id, block hash, status, etc.).
    Ok(FinalizedDeployTxData {
        public: FinalizedDeployTxPublicData {
            finalized,
            contract_address: unproven.public.contract_address,
            initial_contract_state: unproven.public.initial_contract_state,
        },
        private: unproven.private,
    })
}

// NOTE: the in-source `#[cfg(test)] mod tests { ... }` block was
// removed during the Phase 4 cleanup that deleted the per-contract
// `*Executable` types and the `ContractExecutable` trait. The tests
// asserted FakeExecutable stub interactions and counter/registry
// integration paths against the trait-typed API. They need to be
// rewritten against `IrExecutable<W>` and the JSON-arg surface;
// recover the original from git (commit before this slice landed).
