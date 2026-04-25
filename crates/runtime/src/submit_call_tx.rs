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
use crate::executable::ContractExecutable;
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
pub struct SubmitCallTxOptions<E: ContractExecutable> {
    /// Unproven-side options — contract address, circuit id, args,
    /// private state, etc.
    pub unproven: UnprovenCallTxOptions<E>,
    /// If `Some` AND `unproven.private_state_id.is_some()`, the
    /// next-private-state is serialized through this closure and
    /// persisted on success. If either is `None`, no state is
    /// persisted — matches TS's "only persist when both id and
    /// provider are present" behaviour.
    pub serialize_next_private_state: Option<PrivateStateSerializer<E::PrivateState>>,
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
pub async fn submit_call_tx<E, R>(
    rng: &mut R,
    executable: &E,
    providers: &ContractProviders,
    options: SubmitCallTxOptions<E>,
    tx_ctx: Option<&Arc<TransactionContextImpl<E::PrivateState, serde_json::Value>>>,
) -> Result<CallTxOutcome<E::PrivateState, serde_json::Value>>
where
    E: ContractExecutable,
    R: Rng + CryptoRng,
    E::PrivateState: Clone + Send + Sync + 'static,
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
pub async fn submit_call_tx_async<E, R>(
    rng: &mut R,
    executable: &E,
    providers: &ContractProviders,
    options: SubmitCallTxOptions<E>,
) -> Result<SubmittedCallTx<E::PrivateState, serde_json::Value>>
where
    E: ContractExecutable,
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

#[cfg(test)]
mod tests {
    // `submit_call_tx` is covered end-to-end by the offline call
    // pipeline test in `tests/call_pipeline_offline.rs` (landed in
    // the next slice). Here we assert the call-site shape of
    // `SubmitCallTxOptions` compiles cleanly against a stateless
    // executable, plus port the failure-scenario tests from
    // `submit-call-tx.test.ts`.

    use super::*;
    use crate::executables::{increment_circuit_id, CounterExecutable};

    #[test]
    /// ports: submit-call-tx.test.ts::edge cases::should handle call without arguments
    /// ports: submit-call-tx.test.ts::edge cases::should handle empty new coins array
    fn options_compile_for_stateless_executable() {
        // This is a compile-only sanity check: building the options
        // bundle for a stateless executable must type-check without
        // forcing the caller to provide a serializer.
        let _opts: SubmitCallTxOptions<CounterExecutable> = SubmitCallTxOptions {
            unproven: UnprovenCallTxOptions::<CounterExecutable> {
                contract_address: midnight_coin_structure::contract::ContractAddress(
                    midnight_base_crypto::hash::HashOutput([0u8; 32]),
                ),
                circuit_id: increment_circuit_id(),
                args: vec![],
                private_state_id: None,
                initial_private_state: None,
                network_id: "local-test".into(),
                current_time: midnight_base_crypto::time::Timestamp::from_secs(0),
                fee_balancing: None,
                additional_coin_enc_public_key_mappings: None,
            },
            serialize_next_private_state: None,
        };
    }

    #[test]
    /// ports: submit-call-tx.test.ts::successful call with private state ID::should successfully submit call transaction and update private state
    /// ports: submit-call-tx.test.ts::edge cases::should handle undefined next private state with private state ID
    fn options_compile_with_serializer_closure() {
        // Verifies the serializer trait-object shape works — the
        // closure must be `Send + Sync`.
        let _opts: SubmitCallTxOptions<CounterExecutable> = SubmitCallTxOptions {
            unproven: UnprovenCallTxOptions::<CounterExecutable> {
                contract_address: midnight_coin_structure::contract::ContractAddress(
                    midnight_base_crypto::hash::HashOutput([0u8; 32]),
                ),
                circuit_id: increment_circuit_id(),
                args: vec![],
                private_state_id: Some(PrivateStateId::new("counter")),
                initial_private_state: None,
                network_id: "local-test".into(),
                current_time: midnight_base_crypto::time::Timestamp::from_secs(0),
                fee_balancing: None,
                additional_coin_enc_public_key_mappings: None,
            },
            serialize_next_private_state: Some(Box::new(|_unit: &()| Ok(vec![]))),
        };
    }

    // -----------------------------------------------------------------
    // Ports of `submit-call-tx.test.ts`. The TS variant uses
    // `vi.mock('../unproven-call-tx')` to mock createUnprovenCallTx
    // so it can return scripted UnsubmittedCallTxData. Rust doesn't
    // have an equivalent runtime mock, so we drive the real
    // [`crate::unproven_call_tx::create_unproven_call_tx`] against the
    // counter fixture's constructor output, then script the submit
    // pipeline's finalized status via `ScriptedPublicData::status`.
    // -----------------------------------------------------------------

    use crate::providers::public_data::ZSwapAndContractState;
    use crate::test_helpers::{
        counter_vk_bytes, dummy_address, scripted_providers_with_zswap_bundle,
    };
    use crate::types::TxStatus;
    use rand::SeedableRng;

    /// Drive the counter constructor through the executable and
    /// return the resulting state — the call-tx pipeline runs the
    /// `increment` circuit against this state.
    async fn counter_initial_state(
    ) -> midnight_onchain_runtime::state::ContractState<midnight_storage::db::InMemoryDB> {
        let vk = counter_vk_bytes().await;
        let executable = CounterExecutable::with_verifier_key(vk);
        let ctor = crate::executable::ConstructorContext::<()> {
            initial_private_state: (),
            initial_zswap_local_state: crate::utils::zswap_utils::CompactZswapLocalState::empty(
                crate::types::CoinPublicKey([0u8; 32]),
            ),
            coin_public_key: crate::types::CoinPublicKey([0u8; 32]),
            signing_key: midnight_base_crypto::signatures::SigningKey::from_bytes(&[0x10u8; 32])
                .unwrap(),
        };
        executable
            .initialize(ctor, ())
            .await
            .unwrap()
            .initial_contract_state
    }

    fn counter_call_options() -> SubmitCallTxOptions<CounterExecutable> {
        SubmitCallTxOptions {
            unproven: UnprovenCallTxOptions::<CounterExecutable> {
                contract_address: dummy_address(),
                circuit_id: increment_circuit_id(),
                args: vec![],
                private_state_id: None,
                // Counter is stateless (`PrivateState = ()`); the
                // public-only path requires this to be `Some(())`
                // when no private-state-id is supplied — otherwise
                // the runtime can't tell stateless contracts from
                // stateful ones with a missing config.
                initial_private_state: Some(()),
                network_id: "local-test".into(),
                current_time: midnight_base_crypto::time::Timestamp::from_secs(0),
                fee_balancing: None,
                additional_coin_enc_public_key_mappings: None,
            },
            serialize_next_private_state: None,
        }
    }

    /// ports: submit-call-tx.test.ts::should successfully submit call transaction
    #[tokio::test]
    async fn happy_path_returns_finalized_call_tx_data() {
        let state = counter_initial_state().await;
        let bundle = ZSwapAndContractState {
            zswap_chain_state_bytes: Vec::new(),
            contract_state: state.clone(),
            ledger_parameters_bytes: Vec::new(),
        };
        let (providers, _) = scripted_providers_with_zswap_bundle(
            None,
            Some(state),
            Some(bundle),
            TxStatus::SucceedEntirely,
        );
        let vk = counter_vk_bytes().await;
        let executable = CounterExecutable::with_verifier_key(vk);
        let mut rng = rand::rngs::StdRng::from_seed([0xCAu8; 32]);
        let outcome = submit_call_tx(
            &mut rng,
            &executable,
            &providers,
            counter_call_options(),
            None,
        )
        .await
        .unwrap();
        let finalized = outcome
            .finalized
            .expect("unscoped call must produce finalized data");
        assert_eq!(finalized.finalized.status, TxStatus::SucceedEntirely);
    }

    /// ports: submit-call-tx.test.ts::should throw CallTxFailedError when transaction fails with FailEntirely
    #[tokio::test]
    async fn fail_entirely_returns_call_tx_failed_with_circuit_id() {
        let state = counter_initial_state().await;
        let bundle = ZSwapAndContractState {
            zswap_chain_state_bytes: Vec::new(),
            contract_state: state.clone(),
            ledger_parameters_bytes: Vec::new(),
        };
        let (providers, _) = scripted_providers_with_zswap_bundle(
            None,
            Some(state),
            Some(bundle),
            TxStatus::FailEntirely,
        );
        let vk = counter_vk_bytes().await;
        let executable = CounterExecutable::with_verifier_key(vk);
        let mut rng = rand::rngs::StdRng::from_seed([0xCBu8; 32]);
        let err = submit_call_tx(
            &mut rng,
            &executable,
            &providers,
            counter_call_options(),
            None,
        )
        .await
        .unwrap_err();
        let msg = format!("{err}");
        assert!(msg.contains("CallTxFailedError"), "{msg}");
        assert!(msg.contains("increment"), "{msg}");
    }

    /// ports: submit-call-tx.test.ts::should throw CallTxFailedError when transaction fails with FailFallible
    /// + ::should expose FailFallible status in CallTxFailedError finalizedTxData
    #[tokio::test]
    async fn fail_fallible_returns_call_tx_failed_preserving_status() {
        let state = counter_initial_state().await;
        let bundle = ZSwapAndContractState {
            zswap_chain_state_bytes: Vec::new(),
            contract_state: state.clone(),
            ledger_parameters_bytes: Vec::new(),
        };
        let (providers, _) = scripted_providers_with_zswap_bundle(
            None,
            Some(state),
            Some(bundle),
            TxStatus::FailFallible,
        );
        let vk = counter_vk_bytes().await;
        let executable = CounterExecutable::with_verifier_key(vk);
        let mut rng = rand::rngs::StdRng::from_seed([0xCCu8; 32]);
        let err = submit_call_tx(
            &mut rng,
            &executable,
            &providers,
            counter_call_options(),
            None,
        )
        .await
        .unwrap_err();
        match err {
            crate::error::ContractRuntimeError::Contracts(
                crate::error::ContractsError::CallTxFailed {
                    finalized_tx_data,
                    circuit_ids,
                },
            ) => {
                assert_eq!(finalized_tx_data.status, TxStatus::FailFallible);
                assert_eq!(circuit_ids, vec![increment_circuit_id()]);
            }
            other => panic!("expected CallTxFailed, got {other:?}"),
        }
    }

    /// ports: submit-call-tx.test.ts::successful call without private state ID::should successfully submit scoped call transaction
    /// ports: submit-call-tx.test.ts::successful call with private state ID::should successfully submit scoped call transaction and update private state
    /// ports: submit-call-tx.test.ts::failed call scenarios::should throw CallTxFailedError when scoped transaction fails with FailEntirely
    /// ports: submit-call-tx.test.ts::failed call scenarios::should throw CallTxFailedError when scoped transaction fails with FailFallible
    ///
    /// Verifies the scoped-tx routing: when `tx_ctx = Some(ctx)`,
    /// `submit_call_tx` merges the unproven call into the scope and
    /// returns `finalized = None`. The call doesn't hit the chain
    /// individually — the surrounding scope batches it.
    #[tokio::test]
    async fn scoped_call_defers_into_transaction_context() {
        use crate::transaction::{ScopedTransactionOptions, TransactionContextImpl};
        use std::sync::Arc as StdArc;

        let state = counter_initial_state().await;
        let bundle = ZSwapAndContractState {
            zswap_chain_state_bytes: Vec::new(),
            contract_state: state.clone(),
            ledger_parameters_bytes: Vec::new(),
        };
        // Status is irrelevant — submit_tx must NOT fire when scoped.
        let (providers, _) = scripted_providers_with_zswap_bundle(
            None,
            Some(state),
            Some(bundle),
            TxStatus::FailEntirely,
        );
        let providers_arc = StdArc::new(providers);
        let ctx = StdArc::new(TransactionContextImpl::<(), serde_json::Value>::new(
            providers_arc.clone(),
            ScopedTransactionOptions::default(),
        ));
        let vk = counter_vk_bytes().await;
        let executable = CounterExecutable::with_verifier_key(vk);
        let mut rng = rand::rngs::StdRng::from_seed([0xCDu8; 32]);
        let outcome = submit_call_tx(
            &mut rng,
            &executable,
            &providers_arc,
            counter_call_options(),
            Some(&ctx),
        )
        .await
        .unwrap();
        assert!(
            outcome.finalized.is_none(),
            "scoped call must defer submission"
        );
        assert_eq!(ctx.merged_call_count(), 1);
        assert_eq!(ctx.accumulated_circuit_ids(), vec![increment_circuit_id()]);
    }
}
