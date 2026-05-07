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
use moonproof_runtime::ir::witnesses::Witnesses;
use moonproof_runtime_ir::RuntimeValue;
use moonproof_runtime::ir_executable::IrExecutable;
use crate::providers::{PrivateStateProvider, Providers};
use crate::submit_tx::{submit_tx, SubmitTxOptions};
use crate::transaction::TransactionContextImpl;
use crate::tx_model::{FinalizedCallTxData, SubmittedCallTx};
use crate::tx_phase::UnprovenTx;
use crate::types::PrivateStateId;
use crate::unproven_call_tx::{create_unproven_call_tx, UnprovenCallTxOptions};

/// Serializer closure type — takes a reference to the circuit's
/// next-private-state and produces the bytes the provider stores.
/// Boxed so [`SubmitCallTxOptions`] is `Send` without imposing
/// generic closure types on every call site.
pub type PrivateStateSerializer<PS> = Box<dyn Fn(&PS) -> Result<Vec<u8>> + Send + Sync>;

/// Pre-submit hook — called with the unproven, unbalanced transaction
/// bytes after [`create_unproven_call_tx`] returns and before the
/// submit pipeline (`prove_tx` → `balance_tx` → `submit`).  Returns
/// the (possibly modified) unproven bytes that are passed to
/// `prove_tx`.
///
/// The canonical use case is the wallet-side shielded balancer
/// (`moonproof_wallet::shielded::balance_contract_call_tx`), which
/// reads the imbalance from the contract-emitted offer, picks coins,
/// and merges a balancing offer.  Mirrors the position of
/// `Transacting.ts::balanceTransaction` in
/// `midnight-wallet/packages/shielded-wallet`.
pub type PreSubmitTxHook = Box<dyn FnOnce(UnprovenTx) -> Result<UnprovenTx> + Send>;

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
    pub serialize_next_private_state: Option<PrivateStateSerializer<RuntimeValue>>,
    /// Optional pre-submit hook.  See [`PreSubmitTxHook`].
    pub pre_submit: Option<PreSubmitTxHook>,
}

impl Default for SubmitCallTxOptions {
    fn default() -> Self {
        Self {
            unproven: UnprovenCallTxOptions::default(),
            serialize_next_private_state: None,
            pre_submit: None,
        }
    }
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
pub async fn submit_call_tx<W, R, C>(
    rng: &mut R,
    executable: &IrExecutable<W>,
    providers: &C,
    options: SubmitCallTxOptions,
    tx_ctx: Option<&Arc<TransactionContextImpl<RuntimeValue, RuntimeValue>>>,
) -> Result<CallTxOutcome<RuntimeValue, RuntimeValue>>
where
    W: Witnesses + 'static,
    R: Rng + CryptoRng,
    C: Providers + ?Sized,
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

    // Run the pre-submit hook (e.g. wallet-side shielded balancing)
    // before prove.  Mirrors the position of
    // `Transacting.ts::balanceTransaction` between unproven build and
    // prove in midnight-wallet's call pipeline.
    let tx_for_submit = if let Some(hook) = options.pre_submit {
        hook(unproven.tx.unproven_tx.clone())?
    } else {
        unproven.tx.unproven_tx.clone()
    };

    // Unscoped path — full submit-and-finalize pipeline.
    let submit_opts = SubmitTxOptions::for_call(tx_for_submit, circuit_id.clone());
    let finalized = submit_tx(providers, submit_opts).await?;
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
        providers.private_state().set(psi, bytes).await?;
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
pub async fn submit_call_tx_async<W, R, C>(
    rng: &mut R,
    executable: &IrExecutable<W>,
    providers: &C,
    options: SubmitCallTxOptions,
) -> Result<SubmittedCallTx<RuntimeValue, RuntimeValue>>
where
    W: Witnesses + 'static,
    R: Rng + CryptoRng,
    C: Providers + ?Sized,
{
    let circuit_id = options.unproven.circuit_id.clone();
    let unproven = create_unproven_call_tx(rng, executable, providers, options.unproven).await?;
    let submit_opts = SubmitTxOptions::for_call(unproven.tx.unproven_tx.clone(), circuit_id);
    let tx_id = crate::submit_tx::submit_tx_async(providers, submit_opts).await?;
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
    use super::*;
    use crate::providers::public_data::ZSwapAndContractState;
    use crate::test_helpers::{
        counter_ir_executable, dummy_address, scripted_providers_with_zswap_bundle,
    };
    use crate::types::{CircuitId, TxStatus};
    use crate::unproven_call_tx::UnprovenCallTxOptions;
    use moonproof_runtime_ir::RuntimeValue as Value;
    use rand::SeedableRng;

    #[test]
    fn options_compile_for_stateless_executable() {
        let _opts: SubmitCallTxOptions = SubmitCallTxOptions {
            unproven: UnprovenCallTxOptions {
                circuit_id: CircuitId::new("increment"),
                network_id: "local-test".into(),
                ..UnprovenCallTxOptions::default()
            },
            ..SubmitCallTxOptions::default()
        };
    }

    #[test]
    fn options_compile_with_serializer_closure() {
        let _opts: SubmitCallTxOptions = SubmitCallTxOptions {
            unproven: UnprovenCallTxOptions {
                circuit_id: CircuitId::new("increment"),
                private_state_id: Some(PrivateStateId::new("counter")),
                network_id: "local-test".into(),
                ..UnprovenCallTxOptions::default()
            },
            serialize_next_private_state: Some(Box::new(|_v: &Value| Ok(vec![]))),
            pre_submit: None,
        };
    }

    async fn counter_initial_state(
    ) -> midnight_onchain_runtime::state::ContractState<midnight_storage::db::InMemoryDB> {
        let executable = counter_ir_executable().await;
        let ctor = moonproof_runtime::executable::ConstructorContext {
            initial_private_state: moonproof_runtime_ir::RuntimeValue::Null,
            initial_zswap_local_state: crate::utils::zswap_utils::CompactZswapLocalState::empty(
                crate::types::CoinPublicKey([0u8; 32]),
            ),
            coin_public_key: crate::types::CoinPublicKey([0u8; 32]),
            signing_key: midnight_base_crypto::signatures::SigningKey::from_bytes(&[0x10u8; 32])
                .unwrap(),
        };
        executable
            .initialize(ctor, moonproof_runtime_ir::RuntimeValue::Null)
            .await
            .unwrap()
            .initial_contract_state
    }

    fn counter_call_options() -> SubmitCallTxOptions {
        SubmitCallTxOptions {
            unproven: UnprovenCallTxOptions {
                contract_address: dummy_address(),
                circuit_id: CircuitId::new("increment"),
                initial_private_state: Some(Value::Null),
                network_id: "local-test".into(),
                ..UnprovenCallTxOptions::default()
            },
            serialize_next_private_state: None,
            pre_submit: None,
        }
    }

    /// ports: submit-call-tx.test.ts::should successfully submit call transaction
    ///
    /// Phase 3 deviation: with typed transaction phases the prove
    /// step constructs a real `Transaction<…, ProofMarker, …>`, which
    /// for circuit-bearing call txs requires a working ZK proving
    /// pipeline (`MIDNIGHT_LEDGER_TEST_STATIC_DIR` or
    /// `MIDNIGHT_DATA_DIR` populated). The harness-only integration
    /// test `contract_deploy_and_call_reaches_in_block` covers the
    /// same path under realistic conditions.
    #[tokio::test]
    #[ignore = "circuit-bearing call tx needs real prover; covered by harness integration test"]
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
        let executable = counter_ir_executable().await;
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

    /// ports: submit-call-tx.test.ts::should throw CallTxFailedError on FailEntirely
    #[tokio::test]
    #[ignore = "circuit-bearing call tx needs real prover; covered by harness integration test"]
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
        let executable = counter_ir_executable().await;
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

    /// ports: submit-call-tx.test.ts::FailFallible scenario
    #[tokio::test]
    #[ignore = "circuit-bearing call tx needs real prover; covered by harness integration test"]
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
        let executable = counter_ir_executable().await;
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
                assert_eq!(circuit_ids, vec![CircuitId::new("increment")]);
            }
            other => panic!("expected CallTxFailed, got {other:?}"),
        }
    }

    /// ports: submit-call-tx.test.ts::scoped call deferral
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
        let (providers, _) = scripted_providers_with_zswap_bundle(
            None,
            Some(state),
            Some(bundle),
            TxStatus::FailEntirely,
        );
        let providers_arc = StdArc::new(providers);
        let ctx = StdArc::new(TransactionContextImpl::<Value, Value>::new(
            providers_arc.clone(),
            ScopedTransactionOptions::default(),
        ));
        let executable = counter_ir_executable().await;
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
        assert_eq!(
            ctx.accumulated_circuit_ids(),
            vec![CircuitId::new("increment")]
        );
    }
}
