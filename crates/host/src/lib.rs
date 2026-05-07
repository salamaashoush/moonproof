#![recursion_limit = "256"]
//! Node-side host orchestration — providers, deploy/call/maintenance
//! lifecycle, submission, indexer-driven sync, fee balancing.
//!
//! Sits on top of [`moonproof_runtime`] (the wasm-friendly contract
//! execution core) and adds the network/disk/proving surface needed
//! to drive an end-to-end contract deploy or call from a Node-side
//! environment.

pub mod call;
pub mod deploy;
pub mod deploy_contract;
pub mod error;
pub mod fee_balancing;
pub mod find_deployed_contract;
pub mod get_states;
pub mod get_unshielded_balances;
pub mod ledger_readers;
pub mod maintenance;
pub mod providers;
pub mod query;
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

pub use error::{ContractRuntimeError, ContractsError, Result, ScopedTxIdentity};

pub use types::{
    CallResult, CallResultPrivate, CallResultPublic, ContractStateQueryAt, ContractStateStreamStart,
    Fees, FinalizedTxData, PartitionedTranscript, PartitionedTranscriptWire, SegmentStatus,
    TxStatus, UnshieldedBalance, UnshieldedBalances, UnshieldedUtxo, UnshieldedUtxos,
};

pub use fee_balancing::{apply_fee_balancing, FeeBalancingConfig};

pub use tx_phase::{FinalizedTx, ProvenTx, UnprovenTx};

pub use providers::{
    ContractProviders, ErasedProviders, FacadeWalletProvider, FileSystemZkConfigProvider,
    HasLogger, HasMidnight, HasPrivateState, HasProof, HasPublicData, HasWallet, HasZkConfig,
    InMemoryPrivateStateProvider, InProcessProofProvider, IndexerPublicDataProvider,
    LoggerProvider, MaintenanceDefaults, MidnightProvider, NodeClientMidnightProvider,
    PrivateStateProvider, ProofProvider, ProveTxConfig, Providers, PublicDataProvider,
    WalletProvider, ZkConfigProvider,
};

pub use state_fold::fold_contract_actions;
pub use transaction::{
    with_contract_scoped_transaction, CachedStateIdentity, CachedStates, ScopedTransactionOptions,
    TransactionContextImpl,
};

pub use deploy_contract::{deploy_contract, DeployContractOptions, DeployedContract};
pub use find_deployed_contract::{
    find_deployed_contract, verify_contract_state, FindDeployedContractOptions, FoundContract,
};
pub use maintenance::build_unproven_maintenance_tx;

pub use tx_interfaces::{
    CallOptions, CircuitCallTx, CircuitMaintenanceTx, CircuitMaintenanceTxInterfaces,
    ContractMaintenanceTx, MaintenanceOptions,
};
pub use tx_model::{
    FinalizedCallTxData, FinalizedDeployTxData, FinalizedDeployTxDataBase,
    FinalizedDeployTxPublicData, SubmittedCallTx, UnsubmittedCallTxData, UnsubmittedDeployTxData,
    UnsubmittedDeployTxDataBase, UnsubmittedDeployTxPrivateData,
    UnsubmittedDeployTxPrivateDataFull, UnsubmittedDeployTxPublicData, UnsubmittedTxData,
};

pub use submit_call_tx::{
    submit_call_tx, CallTxOutcome, PreSubmitTxHook, PrivateStateSerializer, SubmitCallTxOptions,
};
pub use submit_deploy_tx::{submit_deploy_tx, SubmitDeployTxOptions};
pub use submit_tx::{submit_tx, submit_tx_async};
pub use unproven_call_tx::{
    create_unproven_call_tx, create_unproven_call_tx_from_initial_states, InitialStates,
    UnprovenCallTxOptions,
};
pub use unproven_deploy_tx::{
    create_unproven_deploy_tx, create_unproven_deploy_tx_from_keys, UnprovenDeployTxOptions,
};

pub use sync::{spawn as spawn_sync, Watcher};

pub use utils::ledger_utils::{
    build_contract_call_prototype, build_contract_deploy, one_intent_at_segment_one, ttl_one_hour,
    ContractCallPrototypeInputs,
};
pub use utils::zswap_utils::{
    create_encryption_public_key_resolver, create_zswap_output,
    encryption_public_key_resolver_for_zswap_state, zswap_state_to_new_coins, zswap_state_to_offer,
    ContractInputContext, EncryptionPublicKeyResolver, BURN_ENCRYPTION_PUBLIC_KEY,
    DEFAULT_SEGMENT_NUMBER, SHIELDED_BURN_COIN_PUBLIC_KEY,
};

pub use ledger_readers::{
    read_cell_atoms, read_counter_atoms, read_historic_merkle_tree_atoms, read_list_atoms,
    read_map_atoms, read_merkle_tree_atoms, read_set_atoms,
};
