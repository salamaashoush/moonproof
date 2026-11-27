//! Single-import facade for native-Rust dapps built on moonproof.
//!
//! The crate split internal to moonproof (contracts / runtime /
//! wallet / session / keystore / prover / node-client / runtime-ir /
//! ledger / testkit) is an implementation detail. Dapp authors should
//! depend on `moonproof-dapp` and start with `use moonproof_dapp::prelude::*;`:
//!
//! - **Declarative [`Client`] & [`ContractHandle`]** ([`client`]) — one API
//!   for both the in-process simulator and live Midnight networks (read-only
//!   indexer or signing wallet, HTTP proof server or in-process prover,
//!   live state streams, snapshots, and proven-tx relay balancing).
//! - **Declarative witnesses** ([`witness`]) — [`WitnessMap`] and
//!   [`NoWitnesses`] replace hand-written `impl Witnesses` boilerplate.
//! - **Compact off-chain crypto & Merkle proofs** ([`crypto`]) —
//!   `transient_hash`, `degrade_to_transient`, `leaf_hash_bytes32`,
//!   `build_merkle_path`, and `historic_merkle_path_from_state`.
//! - **Transaction inspection** ([`tx`]) — decode and inspect [`ProvenTx`]
//!   structure without importing `moonproof-ledger`.
//! - **BIP39 / keystore helpers** ([`keystore`]).
//! - **Project context** ([`Project`], [`Session`]) — resolve
//!   `moonproof.toml`, unlock CLI keystores, and read `.moonproof/deployments`.
//! - **Low-level provider framework** ([`providers`], [`deploy_contract`],
//!   [`find_deployed_contract`]) when custom providers or HSM signers are needed.

pub mod client;
#[doc(hidden)]
pub mod codegen_support;
pub mod crypto;
pub mod error;
pub mod keystore;
pub mod prelude;
pub mod project;
pub mod tx;
pub mod witness;

pub use client::{
    decode_hex32, Client, ContractHandle, ContractSnapshot, ContractStateStream, NetworkBuilder,
    SimulatorBuilder,
};
pub use crypto::{
    build_merkle_path, degrade_to_transient, field_bytes32, historic_merkle_path_from_state,
    leaf_hash_bytes32, owner_either_coin_pk, owner_either_contract, pad32, persistent_hash,
    transient_hash, CompactMerkleEntry, CompactMerklePath,
};
pub use error::{SdkError, SdkResult};
pub use project::{Project, Session};
pub use tx::{
    decode_proven_tx_bytes, decode_proven_tx_hex, inspect_proven_tx, BalancedTx, TxActionSummary,
    TxInspection, TxIntentSummary,
};
pub use witness::{DynWitnesses, NoWitnesses, WitnessMap};

pub use moonproof_contracts::{
    deploy_contract, find_deployed_contract, providers, query_full, query_public,
    query_with_private_state, BuildCallOptions, CallOptions, Contract, ContractCalls,
    ContractRuntimeError, DeployOptions, FeeBalancingConfig, FinalizedCallTxData,
    FinalizedDeployTxData, FinalizedTx, FindDeployedContractOptions, ProvenTx, UnprovenTx,
};

/// Common shared types — addresses, tx hashes, ledger fees. Dapps
/// reach `moonproof_dapp::types::*` for these instead of naming the
/// underlying crates.
pub use moonproof_contracts::types;

/// Runtime execution & witness types re-exported so dapps never need a direct
/// `moonproof-runtime` or `moonproof-runtime-ir` import in application code.
pub use moonproof_runtime::witnesses::{WitnessResult, Witnesses};
pub use moonproof_runtime::{ContractState, InMemoryDB, IrDriverError, IrExecutable, IrResult};
pub use moonproof_runtime_ir::RuntimeValue;

/// Simulator & artifact primitives re-exported from `moonproof-testkit`.
pub use moonproof_testkit::{Account, Artifact, Chain, ContractId};

pub use moonproof_wallet::facade::FacadeState;
/// Wallet primitives — exposed for tests that build a [`Session`]
/// without going through [`Project::unlock_session`] (e.g. an
/// ephemeral sandbox harness driving a genesis test wallet).
/// Production dapps should prefer [`Project::unlock_session`].
pub use moonproof_wallet::session::{
    sync_wallet_fresh, ttl_from, wait_for_dust_balance, wait_for_native_balance, NetworkConfig,
    WalletSession, WalletSessionBuilder,
};
pub use moonproof_wallet::{fetch_chain_parameters, ChainParameters, NetworkId};

pub use moonproof_node_client::PolkadotNodeClient;
/// Convenience re-export for dapps that want to surface the prover
/// engine type directly. Most dapps just call `Session::providers(...)`
/// or `Client::network(...)` and never name this.
pub use moonproof_prover::{EngineProvingProvider, ProverEngine};
