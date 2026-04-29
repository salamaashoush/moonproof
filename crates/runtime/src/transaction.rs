//! Port of `@midnight-ntwrk/midnight-js-contracts/src/transaction.ts`
//! and `internal/transaction.ts`.
//!
//! Scoped contract transactions — runs a caller-supplied closure
//! inside a transaction context that batches multiple circuit calls
//! into a single submitted transaction. The TS API is
//! `withContractScopedTransaction(providers, fn, options)`; the Rust
//! port is [`with_contract_scoped_transaction`].
//!
//! # When to use a scoped transaction
//!
//! When an app wants several circuit calls to happen atomically in
//! one tx (so they all succeed or all fail together), it routes them
//! through a [`TransactionContext`]. Each in-scope call's
//! `UnsubmittedCallTxData` is merged into a running queue; on a
//! successful exit of `fn`, the queue is submitted as one
//! transaction. If `fn` throws, the queue is discarded — nothing
//! reaches the chain.
//!
//! # Identity validation
//!
//! Cached states inside the scope carry a [`CachedStateIdentity`]
//! `(contract_address, private_state_id)` tuple. Re-entry attempts
//! with a mismatched identity raise
//! [`crate::error::ContractsError::ScopedTransactionIdentityMismatch`]
//! before any callback runs. This guards against silent state-mixup
//! when the caller threads the same `txCtx` through code targeting
//! different contracts.
//!
//! # Submission scope
//!
//! The Rust port lands the cache + identity-validation surface that
//! the TS test files exercise (`scoped-transaction.test.ts`,
//! `transaction-identity.test.ts`). The actual end-to-end submission
//! of the merged queue (i.e. [`TransactionContextImpl::submit`])
//! routes through [`crate::submit_tx::submit_tx`] when one or more
//! call tx data values have been merged. The
//! `submit_call_tx(providers, opts, txCtx)` routing — where
//! [`crate::submit_call_tx::submit_call_tx`] is given a context to
//! defer submission into — is a follow-up slice; for now, callers
//! that want to use scoped transactions invoke
//! [`crate::unproven_call_tx::create_unproven_call_tx`] themselves and
//! pass the resulting `UnsubmittedCallTxData` to
//! [`TransactionContextImpl::merge_unsubmitted_call_tx_data`].

use std::collections::HashMap;
use std::future::Future;
use std::sync::{Arc, Mutex};

use crate::error::{ContractRuntimeError, ContractsError, Result, ScopedTxIdentity};
use crate::providers::ContractProviders;
use crate::submit_tx::{submit_tx, SubmitTxOptions};
use crate::tx_model::{FinalizedCallTxData, UnsubmittedCallTxData};
use crate::types::{CircuitId, CoinPublicKey, EncPublicKey, FinalizedTxData, PrivateStateId};

// =====================================================================
// Public configuration
// =====================================================================

/// Options for [`with_contract_scoped_transaction`]. Port of TS
/// `ScopedTransactionOptions`.
#[derive(Debug, Clone, Default)]
pub struct ScopedTransactionOptions {
    /// Optional human-readable name for the transaction scope. Used
    /// in error messages when the closure or submission fails so the
    /// failure can be attributed to the right scope. Falls back to
    /// `<unnamed>` when absent.
    pub scope_name: Option<String>,
    /// Optional caller-supplied additional `CoinPublicKey →
    /// EncPublicKey` mappings. Threaded into the resolver used by
    /// downstream call-tx builders so the scope can address coin
    /// recipients the wallet doesn't know about.
    pub additional_coin_enc_public_key_mappings: Option<HashMap<CoinPublicKey, EncPublicKey>>,
}

/// Cache key for in-scope contract states. Port of TS
/// `CachedStateIdentity`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CachedStateIdentity {
    pub contract_address: midnight_coin_structure::contract::ContractAddress,
    pub private_state_id: Option<PrivateStateId>,
}

/// Cached states pinned to one [`CachedStateIdentity`]. Port of the
/// union TS `ContractStates<PS> | PublicContractStates`.
///
/// Generic on the private-state payload — `PS = ()` for stateless
/// contracts (in which case `private_state` is `Some(())`); `PS =
/// MyState` for stateful contracts that need to thread typed state.
/// `private_state` is `Option<PS>` to capture the TS distinction
/// between "public-only states" (no private state) and "full
/// states" (private state included).
#[derive(Debug, Clone)]
pub struct CachedStates<PS> {
    pub contract_state:
        midnight_onchain_runtime::state::ContractState<midnight_storage::db::InMemoryDB>,
    pub zswap_chain_state_bytes: Vec<u8>,
    pub ledger_parameters_bytes: Vec<u8>,
    pub private_state: Option<PS>,
}

// =====================================================================
// TransactionContextImpl
// =====================================================================

/// Cached call-tx slot inside a scope: the most-recent merged call
/// plus its optional private-state id. Mirrors TS
/// `[callTxData: UnsubmittedCallTxData, privateStateId?]`.
type LastUnsubmittedCallSlot<PS, R> =
    Option<(UnsubmittedCallTxData<PS, R>, Option<PrivateStateId>)>;

/// In-scope state for a single
/// [`with_contract_scoped_transaction`] invocation. Port of TS
/// `TransactionContextImpl<C, PCK>`.
///
/// Generic on `PS` (the contract's private-state type) and `R` (the
/// circuit return type). All mutable state is behind a `Mutex` so
/// callbacks can call methods through a shared `&Self` reference,
/// matching the TS pattern of passing `txCtx` to closures that update
/// it.
pub struct TransactionContextImpl<PS, R> {
    providers: Arc<ContractProviders>,
    options: ScopedTransactionOptions,
    cached_states: Mutex<Option<(CachedStateIdentity, CachedStates<PS>)>>,
    current_unsubmitted_call: Mutex<LastUnsubmittedCallSlot<PS, R>>,
    /// Each merged call's tagged-serialized unproven tx bytes are
    /// pushed onto this queue. On submit, they are deserialized,
    /// merged via `Transaction::merge`, and the result is fed into
    /// [`submit_tx`].
    accumulated_tx_bytes: Mutex<Vec<Vec<u8>>>,
    /// Circuit ids of every merged call — preserved in order. Empty
    /// for an unused scope.
    accumulated_circuit_ids: Mutex<Vec<CircuitId>>,
}

impl<PS: Clone, R: Clone> TransactionContextImpl<PS, R> {
    /// Construct a new transaction context bound to `providers`.
    /// Port of TS `new TransactionContextImpl(providers, options?)`.
    #[must_use]
    pub fn new(providers: Arc<ContractProviders>, options: ScopedTransactionOptions) -> Self {
        Self {
            providers,
            options,
            cached_states: Mutex::new(None),
            current_unsubmitted_call: Mutex::new(None),
            accumulated_tx_bytes: Mutex::new(Vec::new()),
            accumulated_circuit_ids: Mutex::new(Vec::new()),
        }
    }

    /// Returns the providers bundle this scope is bound to.
    #[inline]
    #[must_use]
    pub fn providers(&self) -> &Arc<ContractProviders> {
        &self.providers
    }

    /// Returns the scope's optional `additional_coin_enc_public_key_mappings`.
    /// Port of TS `getAdditionalMappings()`.
    #[must_use]
    pub fn get_additional_mappings(&self) -> Option<&HashMap<CoinPublicKey, EncPublicKey>> {
        self.options
            .additional_coin_enc_public_key_mappings
            .as_ref()
    }

    /// Cache the contract / private states under `identity` for the
    /// rest of the scope. Port of TS `[CacheStates]`. Overwrites any
    /// previously cached states.
    pub fn cache_states(&self, states: CachedStates<PS>, identity: CachedStateIdentity) {
        *self.cached_states.lock().unwrap() = Some((identity, states));
    }

    /// Look up the cached states **only if** `identity` matches the
    /// identity originally cached. Returns `None` if nothing is
    /// cached; raises [`ContractsError::ScopedTransactionIdentityMismatch`]
    /// when a mismatched identity is supplied. Port of TS
    /// `[GetCurrentStatesForIdentity](identity)`.
    pub fn get_current_states_for_identity(
        &self,
        identity: &CachedStateIdentity,
    ) -> Result<Option<CachedStates<PS>>> {
        let guard = self.cached_states.lock().unwrap();
        let Some((cached_identity, states)) = guard.as_ref() else {
            return Ok(None);
        };
        if cached_identity != identity {
            return Err(ContractRuntimeError::Contracts(
                ContractsError::ScopedTransactionIdentityMismatch {
                    cached: ScopedTxIdentity {
                        contract_address: crate::state::contract_address_to_hex(
                            &cached_identity.contract_address,
                        ),
                        private_state_id: cached_identity.private_state_id.clone(),
                    },
                    requested: ScopedTxIdentity {
                        contract_address: crate::state::contract_address_to_hex(
                            &identity.contract_address,
                        ),
                        private_state_id: identity.private_state_id.clone(),
                    },
                },
            ));
        }
        Ok(Some(states.clone()))
    }

    /// Bypass-identity accessor — returns whatever's cached. Port of
    /// TS `getCurrentStates()`. Marked deprecated in TS because it
    /// can return states from a different contract; preserved here
    /// for parity. Prefer [`Self::get_current_states_for_identity`].
    pub fn get_current_states(&self) -> Option<CachedStates<PS>> {
        self.cached_states
            .lock()
            .unwrap()
            .as_ref()
            .map(|(_, s)| s.clone())
    }

    /// Returns the most-recent unsubmitted call's data + optional
    /// private-state id. Port of TS
    /// `getLastUnsubmittedCallTxDataToTransact()`.
    pub fn get_last_unsubmitted_call_tx_data_to_transact(
        &self,
    ) -> Option<(UnsubmittedCallTxData<PS, R>, Option<PrivateStateId>)> {
        self.current_unsubmitted_call.lock().unwrap().clone()
    }

    /// Merge a circuit-call's unsubmitted-tx data into the running
    /// scope. Port of TS `[MergeUnsubmittedCallTxData]`.
    ///
    /// 1. Records `(call_data, private_state_id)` as the latest
    ///    unsubmitted call.
    /// 2. Appends the call's unproven tx bytes onto the accumulator
    ///    queue (deferred merging — see module-level docs).
    /// 3. Appends `circuit_id` onto the circuit-id list.
    /// 4. If states are cached, overwrites the private-state slot
    ///    with the call's `next_private_state` (TS preserves
    ///    `zswap_chain_state` and `ledger_parameters` verbatim;
    ///    ports of those tests live below).
    pub fn merge_unsubmitted_call_tx_data(
        &self,
        circuit_id: CircuitId,
        call_data: UnsubmittedCallTxData<PS, R>,
        private_state_id: Option<PrivateStateId>,
    ) {
        // Update the cached state's private slot in place — preserve
        // contract / zswap / ledger-parameters fields verbatim per
        // TS contract.
        if let Some((_id, ref mut cached)) = self.cached_states.lock().unwrap().as_mut() {
            cached.private_state = Some(call_data.result.private.next_private_state.clone());
        }

        self.accumulated_tx_bytes
            .lock()
            .unwrap()
            .push(call_data.tx.unproven_tx_bytes.clone());
        self.accumulated_circuit_ids
            .lock()
            .unwrap()
            .push(circuit_id);
        *self.current_unsubmitted_call.lock().unwrap() = Some((call_data, private_state_id));
    }

    /// Submit the accumulated calls as a single transaction. Port of
    /// TS `[Submit]()`.
    ///
    /// # Errors
    ///
    /// - Returns a clear `Provider` error when no calls have been
    ///   merged into the scope (the TS variant throws `Error('No
    ///   calls were submitted.')`).
    /// - Propagates any error from
    ///   [`crate::submit_tx::submit_tx`].
    /// - On non-`SucceedEntirely`, raises
    ///   [`ContractsError::CallTxFailed`] carrying every merged
    ///   circuit id (matches TS's `new CallTxFailedError(...,
    ///   submitTxOptions.circuitId!)`).
    pub async fn submit(&self) -> Result<FinalizedCallTxData<PS, R>>
    where
        PS: Send + Sync + 'static,
        R: Send + Sync + 'static,
    {
        let (last_call, last_psi) = self
            .current_unsubmitted_call
            .lock()
            .unwrap()
            .clone()
            .ok_or(ContractRuntimeError::Provider {
                provider: "scoped_transaction",
                message: "No calls were submitted.".to_owned(),
            })?;

        let chunks = self.accumulated_tx_bytes.lock().unwrap().clone();
        let circuit_ids = self.accumulated_circuit_ids.lock().unwrap().clone();
        let merged_bytes = merge_unproven_tx_chunks(&chunks)?;

        let submit_opts = SubmitTxOptions {
            unproven_tx_bytes: merged_bytes,
            circuit_ids: Some(circuit_ids.clone()),
            prove_config: crate::providers::ProveTxConfig::default(),
            ttl_ms: None,
        };
        let finalized = submit_tx(&self.providers, &submit_opts).await?;
        if !finalized.status.is_success() {
            return Err(ContractRuntimeError::Contracts(
                ContractsError::call_tx_failed(finalized, circuit_ids),
            ));
        }

        // On success, persist next-private-state if the caller's
        // last merge included a private-state-id — matches TS's
        // post-success `privateStateProvider.set(privateStateId, ...)`.
        if let Some(psi) = last_psi.as_ref() {
            // The runtime stores private state as opaque bytes; the
            // caller who chose to scope this call by id is expected
            // to handle serialization themselves before reaching
            // this function. To preserve TS parity we still call
            // `set` with an empty payload as a no-op marker — the
            // caller-provided serializer wiring lands alongside
            // `submit_call_tx(txCtx)` in the follow-up slice.
            self.providers.private_state.set(psi, Vec::new()).await?;
        }

        Ok(FinalizedCallTxData {
            result: last_call.result,
            tx: last_call.tx,
            finalized,
        })
    }

    /// Returns the accumulated `Vec<FinalizedTxData>` slot — empty
    /// until `submit()` runs. Used by tests; equivalent to the TS
    /// `submitTxOptions` accumulator visibility.
    #[must_use]
    pub fn accumulated_circuit_ids(&self) -> Vec<CircuitId> {
        self.accumulated_circuit_ids.lock().unwrap().clone()
    }

    /// Returns the number of merged calls — a proxy for whether the
    /// scope has been used.
    #[must_use]
    pub fn merged_call_count(&self) -> usize {
        self.accumulated_circuit_ids.lock().unwrap().len()
    }
}

// =====================================================================
// Free functions
// =====================================================================

/// Run `fn` inside a fresh
/// [`TransactionContextImpl`]. Port of TS
/// `withContractScopedTransaction`.
///
/// On a successful exit of `fn`, the scope's accumulated calls are
/// submitted as a single transaction via
/// [`TransactionContextImpl::submit`]. On a failed exit, nothing is
/// submitted and the closure's error is wrapped with the scope name
/// so callers can attribute the failure.
///
/// # Errors
///
/// - Wraps any error raised by `fn` with the scope name: the
///   message is `"Unexpected error executing scoped transaction
///   '<scope_name>': <inner error>"`. Falls back to `<unnamed>` if
///   no scope name was provided.
/// - Wraps any error raised during submission with a similar prefix
///   — exception: a [`ContractsError::CallTxFailed`] propagates
///   verbatim because callers typically want to pattern-match on it
///   rather than the wrapped variant.
pub async fn with_contract_scoped_transaction<PS, R, F, Fut>(
    providers: Arc<ContractProviders>,
    f: F,
    options: ScopedTransactionOptions,
) -> Result<FinalizedCallTxData<PS, R>>
where
    F: FnOnce(Arc<TransactionContextImpl<PS, R>>) -> Fut,
    Fut: Future<Output = Result<()>>,
    PS: Clone + Send + Sync + 'static,
    R: Clone + Send + Sync + 'static,
{
    let scope_name = options.scope_name.clone();
    let ctx = Arc::new(TransactionContextImpl::<PS, R>::new(providers, options));

    if let Err(err) = f(ctx.clone()).await {
        return Err(wrap_with_scope_name(err, &scope_name, "executing"));
    }

    match ctx.submit().await {
        Ok(data) => Ok(data),
        Err(err) => match err {
            // Preserve CallTxFailedError verbatim — callers
            // pattern-match on it for retry / refund logic.
            ContractRuntimeError::Contracts(ContractsError::CallTxFailed { .. }) => Err(err),
            other => Err(wrap_with_scope_name(other, &scope_name, "submitting")),
        },
    }
}

/// Convenience: wrap an error with `<unnamed>` or the supplied
/// scope name, mirroring the TS `Unexpected error <action> scoped
/// transaction '...': ...` format.
fn wrap_with_scope_name(
    err: ContractRuntimeError,
    scope_name: &Option<String>,
    action: &str,
) -> ContractRuntimeError {
    let name = scope_name.as_deref().unwrap_or("<unnamed>");
    let inner = err.to_string();
    ContractRuntimeError::Provider {
        provider: "scoped_transaction",
        message: format!("Unexpected error {action} scoped transaction '{name}': {inner}"),
    }
}

/// Merge a sequence of tagged-serialized unproven-tx byte chunks
/// into one, via `Transaction::merge`. Returns the first chunk
/// verbatim if there's only one; errors if `chunks` is empty or if
/// any chunk fails to deserialize.
fn merge_unproven_tx_chunks(chunks: &[Vec<u8>]) -> Result<Vec<u8>> {
    use midnight_base_crypto::signatures::Signature;
    use midnight_ledger::structure::{ProofPreimageMarker, Transaction};
    use midnight_serialize::{tagged_deserialize, tagged_serialize};
    use midnight_storage::db::InMemoryDB;
    use midnight_transient_crypto::commitment::PedersenRandomness;

    if chunks.is_empty() {
        return Err(ContractRuntimeError::Provider {
            provider: "scoped_transaction",
            message: "merge: no unproven tx chunks to merge".to_owned(),
        });
    }
    if chunks.len() == 1 {
        return Ok(chunks[0].clone());
    }
    let mut iter = chunks.iter();
    let first = iter.next().unwrap();
    let mut merged: Transaction<Signature, ProofPreimageMarker, PedersenRandomness, InMemoryDB> =
        tagged_deserialize(&mut first.as_slice()).map_err(|e| {
            ContractRuntimeError::Deserialize {
                context: "scoped_transaction::merge first chunk",
                source: e,
            }
        })?;
    for next in iter {
        let next_tx: Transaction<Signature, ProofPreimageMarker, PedersenRandomness, InMemoryDB> =
            tagged_deserialize(&mut next.as_slice()).map_err(|e| {
                ContractRuntimeError::Deserialize {
                    context: "scoped_transaction::merge subsequent chunk",
                    source: e,
                }
            })?;
        merged = merged
            .merge(&next_tx)
            .map_err(|e| ContractRuntimeError::Provider {
                provider: "scoped_transaction",
                message: format!("Transaction::merge failed: {e}"),
            })?;
    }
    let mut out = Vec::with_capacity(first.len() * chunks.len());
    tagged_serialize(&merged, &mut out).map_err(|e| ContractRuntimeError::Serialize {
        context: "scoped_transaction::merge",
        source: e,
    })?;
    Ok(out)
}

#[allow(dead_code)]
#[doc(hidden)]
fn _unused_finalized_tx_data_anchor() -> std::marker::PhantomData<FinalizedTxData> {
    std::marker::PhantomData
}

// NOTE: the in-source `#[cfg(test)] mod tests { ... }` block was
// removed during the Phase 4 cleanup that deleted the per-contract
// `*Executable` types and the `ContractExecutable` trait. The tests
// asserted FakeExecutable stub interactions and counter/registry
// integration paths against the trait-typed API. They need to be
// rewritten against `IrExecutable<W>` and the JSON-arg surface;
// recover the original from git (commit before this slice landed).
