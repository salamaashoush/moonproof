#![recursion_limit = "256"]
//! Native Rust Compact contract runtime — port of
//! `@midnight-ntwrk/midnight-js-contracts`.
//!
//! This crate is the layer that deploys, calls, and reads Compact-
//! compiled contracts on top of the moonproof wallet facade. It
//! consumes **precompiled ZKIR bytes** only — the Compact compiler
//! (`compactc`) is not a Rust dependency. Callers who have a TS-
//! compiled contract extract the `.zkir`, `.prover`, and `.verifier`
//! artifacts and pass them in via a [`moonproof_prover`] resolver.
//!
//! # Scope boundary with `midnight-js-contracts`
//!
//! The TS SDK bundles a TypeScript compact-runtime so its callers can
//! run circuits off-chain to produce transcripts. Moonproof's Rust
//! surface is ZKIR-native and does not re-implement the compiler or
//! the TS runtime. Callers who have already executed a circuit (either
//! via the TS compact-runtime or the `midnight-onchain-runtime` crate's
//! VM) pass their transcripts + I/O directly into
//! [`call::build_call_recipe`].
//!
//! A future `crates/compact` crate could wrap `compactc` as a
//! subprocess for ergonomics, but that's out of scope here.
//!
//! # Module layout (mirrors the wallet facade's six-file split)
//!
//! - [`state`] — [`state::ContractRuntimeState`], the per-contract
//!   client-side view: contract address + the latest [`ChargedState`]
//!   we've observed. Comes with a [`state::fold_contract_actions`] fan-
//!   in helper that advances the state from a batch of
//!   [`moonproof_indexer_client::ContractActionTickRaw`] ticks.
//! - [`deploy`] — `build_deploy_recipe`, returns an
//!   [`moonproof_wallet::UnprovenTransactionRecipe`] carrying a
//!   `ContractDeploy` intent. Mirrors TS `deployContract`.
//! - [`call`] — `build_call_recipe`, returns an
//!   [`moonproof_wallet::UnprovenTransactionRecipe`] carrying a
//!   `ContractCallPrototype`. Mirrors TS `call` +
//!   `submit-call-tx`.
//! - [`query`] — `find_deployed_contract`, one-shot read-only lookup
//!   against the indexer's `contractAction`/`contractActions` queries.
//! - [`sync`] — the long-lived fan-in that drives
//!   [`state::fold_contract_actions`] from an ongoing
//!   [`moonproof_indexer_client::subscribe_contract_actions`] stream.
//!
//! # Transaction composition pattern
//!
//! Contract recipes produce the same
//! [`moonproof_wallet::UnprovenTransactionRecipe`] shape the facade's
//! transfer / swap / registration recipes produce. Callers compose
//! contract + transfer intents by merging via
//! [`midnight_ledger::structure::Transaction::merge`], then seal the
//! combined binding commitment at finalization time. No separate gas
//! accounting path is needed — the ledger's `fees_with_margin` already
//! accounts for `ChargedState`'s cost counter, and the facade's dust
//! balancer covers the rest.
//!
//! [`ChargedState`]: midnight_onchain_runtime::state::ChargedState

pub mod call;
pub mod compact_types;
// Re-export `hex` so generated code can reach for `moonproof_runtime::hex`
// without pulling a parallel dep into every scaffolded project.
pub use hex;
pub mod deploy;
pub mod ledger;
pub mod deploy_contract;
pub mod error;
pub mod executable;
pub mod fee_balancing;
pub mod find_deployed_contract;
pub mod get_states;
pub mod get_unshielded_balances;
pub mod ir;
pub mod ir_executable;
pub mod maintenance;
pub mod providers;
pub mod query;
pub mod state;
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
pub mod walker;
pub mod unproven_call_tx;
pub mod unproven_deploy_tx;
pub mod utils;

// =====================================================================
// Crate-root re-exports — the public surface for downstream callers.
// `use moonproof_runtime::*` should give you everything needed to
// deploy / call a contract end-to-end.
// =====================================================================

// Errors and base types.
pub use error::{ContractRuntimeError, ContractsError, Result, ScopedTxIdentity};
pub use types::{
    BlockHash, CallResult, CallResultPrivate, CallResultPublic, CircuitId, CoinPublicKey,
    ContractStateQueryAt, ContractStateStreamStart, EncPublicKey, Fees, FinalizedTxData,
    PartitionedTranscript, PrivateStateId, ProverKey, SegmentStatus, TransactionHash,
    TransactionId, TxStatus, UnshieldedBalance, UnshieldedBalances, UnshieldedUtxo,
    UnshieldedUtxos, VerifierKey, ZkConfig, Zkir,
};

// Fee balancing.
pub use fee_balancing::{apply_fee_balancing, FeeBalancingConfig};

// Typed transaction phases.
pub use tx_phase::{FinalizedTx, ProvenTx, UnprovenTx};

// Provider traits + concrete implementations. Anything a downstream
// caller might want for assembling a provider bundle. The typed
// generic shape is [`providers::ContractProviders`]; the FFI-friendly
// type-erased shape is [`providers::ErasedProviders`].
pub use providers::{
    ContractProviders, ErasedProviders, FacadeWalletProvider, FileSystemZkConfigProvider,
    HasLogger, HasMidnight, HasPrivateState, HasProof, HasPublicData, HasWallet, HasZkConfig,
    InMemoryPrivateStateProvider, InProcessProofProvider, IndexerPublicDataProvider,
    LoggerProvider, MaintenanceDefaults, MidnightProvider, NodeClientMidnightProvider,
    PrivateStateProvider, ProofProvider, ProveTxConfig, Providers, PublicDataProvider,
    WalletProvider, ZkConfigProvider,
};

// State + scoped transactions.
pub use state::{contract_address_to_hex, fold_contract_actions, ContractRuntimeState};
pub use transaction::{
    with_contract_scoped_transaction, CachedStateIdentity, CachedStates, ScopedTransactionOptions,
    TransactionContextImpl,
};

// Off-chain executor data types and the single executor type
// (`IrExecutable<W>`). There is no per-contract typed `*Executable`
// anymore — every contract goes through the IR-driven executor.
pub use executable::{
    CircuitCallContext, ConstructorContext, ExecuteCircuitResult, InitializeResult,
};
pub use ir::descriptor::{decode_aligned_value_full, encode_literal};
pub use ir::error::{IrDriverError, Result as IrResult};
pub use ir::witnesses::{self, NoWitnesses, Witnesses};
pub use ir_executable::{IrExecutable, LedgerFieldSchema};

// Top-level deploy + find + maintenance entry points.
pub use deploy_contract::{deploy_contract, DeployContractOptions, DeployedContract};
pub use find_deployed_contract::{
    find_deployed_contract, verify_contract_state, FindDeployedContractOptions, FoundContract,
};
pub use maintenance::build_unproven_maintenance_tx;

// The transactional surface — these are what downstream callers
// invoke `.deploy(...)`, `.call(...)`, `.replace_authority(...)`,
// etc. on.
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

// Lower-level builders + submit pipeline. Useful when callers need
// finer control than [`deploy_contract`] / [`CircuitCallTx::call`]
// give them — e.g. for scoped transactions, custom proving providers,
// or hand-rolled fee balancing.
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

// Sync driver for long-lived contract-state observation.
pub use sync::{spawn as spawn_sync, Watcher};

// Compact-runtime zswap helpers — needed by anyone authoring a
// contract that emits or consumes shielded coins.
pub use utils::ledger_utils::{
    build_contract_call_prototype, build_contract_deploy, one_intent_at_segment_one, ttl_one_hour,
    ContractCallPrototypeInputs,
};
pub use utils::zswap_utils::{
    create_encryption_public_key_resolver, create_zswap_output,
    encryption_public_key_resolver_for_zswap_state, zswap_state_to_new_coins, zswap_state_to_offer,
    CompactZswapLocalState, CompactZswapOutput, ContractInputContext, EncryptionPublicKeyResolver,
    BURN_ENCRYPTION_PUBLIC_KEY, DEFAULT_SEGMENT_NUMBER, SHIELDED_BURN_COIN_PUBLIC_KEY,
};
