#![recursion_limit = "256"]
//! Node-side host orchestration — providers, deploy/call/maintenance
//! lifecycle, submission, indexer-driven sync, fee balancing.
//!
//! Sits on top of [`moonproof_runtime`] (the wasm-friendly contract
//! execution core) and adds the network/disk/proving surface needed
//! to drive an end-to-end contract deploy or call from a Node-side
//! environment.

pub mod audit;
pub mod call;
pub mod chain_state;
pub mod contract;
pub mod cross_contract;
pub mod deploy;
pub mod error;
pub mod fee_balancing;
pub mod get_unshielded_balances;
pub mod incremental_deploy;
pub mod key_location;
pub mod maintenance;
pub mod profile;
pub mod providers;
pub mod state_fold;
pub mod submit_call_tx;
pub mod submit_deploy_tx;
pub mod submit_insert_vk_tx;
pub mod submit_remove_vk_tx;
pub mod submit_replace_authority_tx;
pub mod submit_tx;
pub mod sync;
#[cfg(test)]
pub(crate) mod test_helpers;
pub mod transaction;
pub mod tx_interfaces;
pub mod tx_model;
pub mod tx_phase;
pub mod types;
pub mod unproven_call_tx;
pub mod unproven_deploy_tx;
pub mod utils;

// =====================================================================
// Crate-root re-exports — the public surface for downstream callers.
// =====================================================================

pub use audit::{
    audit_ir, audit_ir_path, format_human as format_audit_human, format_json as format_audit_json,
    format_sarif as format_audit_sarif, AuditRule, ContractAuditReport, Severity, SinkKind,
    StaticAuditOptions, StaticFinding,
};
pub use error::{ContractRuntimeError, ContractsError, Result, ScopedTxIdentity};

pub use types::{
    CallResult, CallResultPrivate, CallResultPublic, ContractStateQueryAt,
    ContractStateStreamStart, Fees, FinalizedTxData, PartitionedTranscript,
    PartitionedTranscriptWire, SegmentStatus, TxStatus, UnshieldedBalance, UnshieldedBalances,
    UnshieldedUtxo, UnshieldedUtxos,
};

pub use fee_balancing::{apply_fee_balancing, FeeBalancingConfig};

pub use tx_phase::{FinalizedTx, ProvenTx, UnprovenTx};

pub use providers::{
    ContractModule, ContractModuleProvider, ContractModuleRegistry, ContractProviders,
    ErasedProviders, FacadeWalletProvider, FileSystemZkConfigProvider, HasContractModules,
    HasLogger, HasMidnight, HasPrivateState, HasProof, HasPublicData, HasWallet, HasZkConfig,
    InMemoryPrivateStateProvider, InProcessProofProvider, IndexerPublicDataProvider,
    LoggerProvider, MidnightProvider, NodeClientMidnightProvider, PrivateStateProvider,
    ProofProvider, ProveTxConfig, Providers, PublicDataProvider, WalletProvider, ZkConfigProvider,
};

pub use state_fold::fold_contract_actions;
pub use transaction::{
    with_contract_scoped_transaction, CachedStateIdentity, CachedStates, DeferredSubmission,
    ScopedTransactionOptions, TransactionContextImpl,
};

pub use contract::{
    deploy_contract, find_deployed_contract, verifier_keys_equal, verify_contract_state, Contract,
    FindDeployedContractOptions,
};
pub use maintenance::build_unproven_maintenance_tx;

pub use incremental_deploy::{
    deploy_contract_incremental, measure_deploy_tx, measure_tx, plan_deploy,
    plan_incremental_deploy, CircuitWeight, CostVector, DeployPlan, IncrementalDeployOptions,
    IncrementalDeployOutcome, MaintenancePassResult, PackBudget, PassFee, PassFees, PlannedCircuit,
    TransactionBudget, TxMeasure, DEFAULT_MAX_TX_BYTES, LEDGER_TX_BYTE_LIMIT,
    NORMAL_TRANSACTION_SHARE_PPM,
};

pub use profile::{
    diff_snapshots, ledger_era_name, profile_circuit, profile_contract_dir, CircuitDiff,
    CircuitProfile, ContractDiff, ContractProfile, CostDimension, DeployDiff, DeployProfile,
    ProfileOptions, Regression, SnapshotDiff, SnapshotFile, SnapshotPolicy,
    NEAR_CLIFF_THRESHOLD_BPS, SNAPSHOT_SCHEMA_VERSION, STANDARD_FEE_MARGIN_BLOCKS,
};

pub use tx_interfaces::{
    CallOptions, CircuitMaintenanceTx, CircuitMaintenanceTxInterfaces, ContractCalls,
    ContractMaintenanceTx, MaintenanceOptions,
};
pub use tx_model::{
    FinalizedCallTxData, FinalizedDeployTxData, FinalizedDeployTxPublicData, SubmittedCallTx,
    UnsubmittedCallTxData, UnsubmittedDeployTxData, UnsubmittedDeployTxPrivateData,
    UnsubmittedDeployTxPublicData, UnsubmittedTxData,
};

pub use submit_call_tx::{submit_call_tx, CallTxOutcome, PreSubmitTxHook, PrivateStateSerializer};
pub use submit_deploy_tx::submit_deploy_tx;
pub use submit_insert_vk_tx::{
    submit_insert_verifier_key_tx, submit_insert_verifier_keys_tx,
    SubmitInsertVerifierKeyTxOptions, SubmitInsertVerifierKeysTxOptions,
};
pub use submit_remove_vk_tx::{submit_remove_verifier_key_tx, SubmitRemoveVerifierKeyTxOptions};
pub use submit_replace_authority_tx::{
    submit_replace_authority_tx, SubmitReplaceAuthorityTxOptions,
};
pub use submit_tx::{submit_tx, submit_tx_async};
pub use unproven_call_tx::{
    create_unproven_call_tx, create_unproven_call_tx_from_initial_states,
    create_unproven_call_tx_in_scope, BuildCallOptions, InitialStates,
};
pub use unproven_deploy_tx::{
    create_unproven_deploy_tx, create_unproven_deploy_tx_from_keys, DeployOptions,
};

pub use sync::{spawn as spawn_sync, Watcher};

pub use utils::ledger_utils::{
    build_contract_call_prototype, build_contract_call_prototypes, build_contract_deploy,
    create_unproven_ledger_call_tx, one_intent_at_segment_one, ttl_one_hour,
    user_addressed_unshielded_outputs, AssembledCall, ContractCallParts,
    ContractCallPrototypeInputs,
};
pub use utils::zswap_utils::{
    assert_receives_match_claims, create_encryption_public_key_resolver, create_zswap_output,
    encryption_public_key_resolver_for_zswap_state, zswap_calls_to_segmented_offer,
    zswap_state_to_new_coins, zswap_state_to_offer, ContractInputContext,
    EncryptionPublicKeyResolver, PartitionedTranscriptRef, SegmentedOffers, ZswapCallContribution,
    BURN_ENCRYPTION_PUBLIC_KEY, DEFAULT_SEGMENT_NUMBER, GUARANTEED_SEGMENT_NUMBER,
    SHIELDED_BURN_COIN_PUBLIC_KEY,
};

pub use chain_state::{
    query_full, query_public, query_public_at, query_with_private_state,
    query_with_private_state_at,
};
pub use cross_contract::{CalleeResolver, ChainCallees, ResolvedCallee};
