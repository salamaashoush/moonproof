//! One-line consumer prelude for native-Rust Midnight dapps.
//!
//! ```ignore
//! use moonproof_dapp::prelude::*;
//! ```

pub use crate::client::{
    decode_hex32, Client, ContractHandle, ContractSnapshot, ContractStateStream, NetworkBuilder,
    SimulatorBuilder,
};
pub use crate::crypto::{
    build_merkle_path, degrade_to_transient, field_bytes32, historic_merkle_path_from_state,
    leaf_hash_bytes32, owner_either_coin_pk, owner_either_contract, pad32, persistent_hash,
    transient_hash, CompactMerkleEntry, CompactMerklePath,
};
pub use crate::error::{SdkError, SdkResult};
pub use crate::keystore::{
    generate_mnemonic, seed_from_hex, seed_from_mnemonic, validate_mnemonic,
};
pub use crate::project::{Project, Session};
pub use crate::tx::{
    decode_proven_tx_bytes, decode_proven_tx_hex, inspect_proven_tx, BalancedTx, TxActionSummary,
    TxInspection, TxIntentSummary,
};
pub use crate::witness::{DynWitnesses, NoWitnesses, WitnessMap};

pub use moonproof_contracts::types::{
    CircuitId, ContractAddress, ContractStateStreamStart, TransactionId, TxStatus,
};
pub use moonproof_contracts::ProvenTx;
pub use moonproof_runtime::witnesses::{WitnessResult, Witnesses};
pub use moonproof_runtime::{
    ContractRuntimeError, ContractState, InMemoryDB, IrDriverError, IrExecutable, IrResult,
};
pub use moonproof_runtime_ir::RuntimeValue;
pub use moonproof_testkit::{Account, Artifact, Chain, ContractId};
