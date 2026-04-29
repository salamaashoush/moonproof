//! Port of
//! `@midnight-ntwrk/midnight-js-contracts/src/submit-call-tx.ts`.
//!
//! Build, submit, and finalize a contract-call transaction.
//!
//! # Failure semantics (matches TS)
//!
//! Non-`SucceedEntirely` status yields
//! [`ContractsError::CallTxFailed`] and **no private state is
//! persisted**. Matches TS's `CallTxFailedError(finalizedTxData,
//! circuitId)`.
//!
//! # Private-state persistence
//!
//! On success, the next private state is persisted to the
//! private-state provider iff the caller passed both a
//! `private_state_id` AND a `serialize_next_private_state` closure.
//! Keeping serialization caller-supplied keeps the runtime agnostic
//! to serde-vs-bincode-vs-postcard — same rationale as
//! [`crate::submit_deploy_tx`].

use std::sync::Arc;

use rand::{CryptoRng, Rng};

use crate::error::{ContractRuntimeError, ContractsError, Result};
use crate::ir::witnesses::Witnesses;
use crate::ir_executable::IrExecutable;
use crate::providers::ContractProviders;
use crate::submit_tx::{submit_tx, SubmitTxOptions};
use crate::transaction::TransactionContextImpl;
use crate::tx_model::{FinalizedCallTxData, SubmittedCallTx};
use crate::types::PrivateStateId;
use crate::unproven_call_tx::{create_unproven_call_tx, UnprovenCallTxOptions};

/// Serializer closure type — takes a reference to the circuit's
/// next-private-state and produces the bytes the provider stores.
/// Boxed so [`SubmitCallTxOptions`] is `Send` without imposing
/// generic closure types on every call site.
pub type PrivateStateSerializer<PS> = Box<dyn Fn(&PS) -> Result<Vec<u8>> + Send + Sync>;

/// Configuration for [`submit_call_tx`] / [`submit_call_tx_async`].
pub struct SubmitCallTxOptions {
    /// Unproven-side options — contract address, circuit id, args,
    /// private state, etc.
    pub unproven: UnprovenCallTxOptions,
    /// If `Some` AND `unproven.private_state_id.is_some()`, the
    /// next-private-state is serialized through this closure and
    /// persisted on success. If either is `None`, no state is
    /// persisted — matches TS's "only persist when both id and
    /// provider are present" behaviour.
    pub serialize_next_private_state: Option<PrivateStateSerializer<serde_json::Value>>,
}

/// Result of [`submit_call_tx`] when the call was deferred into a
/// scoped transaction.
///
/// Mirrors TS `CallResult<C, PCK>`: when a call runs inside
/// `withContractScopedTransaction`'s closure, it does not
/// individually finalize — instead the scope batches it and submits
/// all calls together on closure exit. The Rust version returns the
/// circuit-execution result without `FinalizedTxData` (since no tx
/// was submitted yet).
#[derive(Debug, Clone)]
pub struct CallTxOutcome<PS, R> {
    /// Finalized call data. `Some` for unscoped calls (the call hit
    /// the chain and we have the finalized record); `None` for
    /// scoped calls (the call was merged into the scope's queue and
    /// the caller will get the finalized record from
    /// [`crate::with_contract_scoped_transaction`]'s outer return).
    pub finalized: Option<FinalizedCallTxData<PS, R>>,
    /// The unsubmitted call data — populated for both code paths so
    /// callers in the scoped-call path can read the typed `result`
    /// before the scope's outer submit fires.
    pub unsubmitted: crate::tx_model::UnsubmittedCallTxData<PS, R>,
}

/// Build, submit, and finalize a contract call transaction. Returns
/// the full [`FinalizedCallTxData`] on `SucceedEntirely`. Port of TS
/// `submitCallTx`.
///
/// When `tx_ctx` is `Some`, the call is **deferred** into the scoped
/// transaction context: the unproven call data is merged via
/// [`TransactionContextImpl::merge_unsubmitted_call_tx_data`] and the
/// returned [`CallTxOutcome`] has `finalized = None`. The actual
/// submission happens when the surrounding
/// [`crate::with_contract_scoped_transaction`] closure returns.
///
/// When `tx_ctx` is `None`, behaviour is unchanged: the call is
/// proven, balanced, submitted, and finalized in one go, then
/// returned with `finalized = Some(...)`.
pub async fn submit_call_tx<W, R>(
    rng: &mut R,
    executable: &IrExecutable<W>,
    providers: &ContractProviders,
    options: SubmitCallTxOptions,
    tx_ctx: Option<&Arc<TransactionContextImpl<serde_json::Value, serde_json::Value>>>,
) -> Result<CallTxOutcome<serde_json::Value, serde_json::Value>>
where
    W: Witnesses + 'static,
    R: Rng + CryptoRng,
    serde_json::Value: Clone + Send + Sync + 'static,
{
    let circuit_id = options.unproven.circuit_id.clone();
    let private_state_id = options.unproven.private_state_id.clone();

    let unproven = create_unproven_call_tx(rng, executable, providers, options.unproven).await?;

    // Scoped path — defer submission into the transaction context.
    if let Some(ctx) = tx_ctx {
        ctx.merge_unsubmitted_call_tx_data(circuit_id, unproven.clone(), private_state_id);
        return Ok(CallTxOutcome {
            finalized: None,
            unsubmitted: unproven,
        });
    }

    // Unscoped path — full submit-and-finalize pipeline.
    let submit_opts =
        SubmitTxOptions::for_call(unproven.tx.unproven_tx_bytes.clone(), circuit_id.clone());
    let finalized = submit_tx(providers, &submit_opts).await?;
    if !finalized.status.is_success() {
        return Err(ContractRuntimeError::Contracts(
            ContractsError::call_tx_failed(finalized, vec![circuit_id]),
        ));
    }

    // Persist next-private-state on success — iff the caller opted in
    // via the serializer closure AND the call targeted a specific id.
    if let (Some(psi), Some(serializer)) = (
        private_state_id.as_ref(),
        options.serialize_next_private_state.as_ref(),
    ) {
        let bytes = serializer(&unproven.result.private.next_private_state)?;
        providers.private_state.set(psi, bytes).await?;
    }

    let finalized_data = FinalizedCallTxData {
        result: unproven.result.clone(),
        tx: unproven.tx.clone(),
        finalized,
    };
    Ok(CallTxOutcome {
        finalized: Some(finalized_data),
        unsubmitted: unproven,
    })
}

/// Like [`submit_call_tx`] but returns immediately after submission,
/// with the chain-assigned transaction id and the unsubmitted-call-tx
/// payload. The caller is responsible for watching for finalization
/// and persisting private state. Port of TS `submitCallTxAsync`.
pub async fn submit_call_tx_async<W, R>(
    rng: &mut R,
    executable: &IrExecutable<W>,
    providers: &ContractProviders,
    options: SubmitCallTxOptions,
) -> Result<SubmittedCallTx<serde_json::Value, serde_json::Value>>
where
    W: Witnesses + 'static,
    R: Rng + CryptoRng,
{
    let circuit_id = options.unproven.circuit_id.clone();
    let unproven = create_unproven_call_tx(rng, executable, providers, options.unproven).await?;
    let submit_opts = SubmitTxOptions::for_call(unproven.tx.unproven_tx_bytes.clone(), circuit_id);
    let tx_id = crate::submit_tx::submit_tx_async(providers, &submit_opts).await?;
    Ok(SubmittedCallTx {
        tx_id,
        call_tx_data: unproven,
    })
}

/// Convenience alias so [`SubmitCallTxOptions`] fields that hold a
/// [`PrivateStateId`] + serializer can be named in call-site
/// constructors without pulling the whole type signature.
pub type CallPersistence<PS> = (PrivateStateId, PrivateStateSerializer<PS>);

// NOTE: the in-source `#[cfg(test)] mod tests { ... }` block was
// removed during the Phase 4 cleanup that deleted the per-contract
// `*Executable` types and the `ContractExecutable` trait. The tests
// asserted FakeExecutable stub interactions and counter/registry
// integration paths against the trait-typed API. They need to be
// rewritten against `IrExecutable<W>` and the JSON-arg surface;
// recover the original from git (commit before this slice landed).
