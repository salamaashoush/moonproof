//! Port of
//! `@midnight-ntwrk/midnight-js-contracts/src/tx-model.ts`.
//!
//! The data shapes that flow between the unproven-tx builders
//! (`createUnprovenDeployTx`, `createUnprovenCallTx`), the submit-tx
//! pipeline (`submitTx`), and the high-level
//! `deployContract`/`findDeployedContract`/`call` entry points.
//!
//! Generic parameter conventions used here:
//!
//! - `PS` — the contract's private-state type. `PS = ()` for
//!   private-state-less contracts (what TS calls `Contract<undefined>`).
//! - `R`  — a concrete circuit's typed return value (mirrors the TS
//!   `Contract.CircuitReturnType<C, PCK>` generic).
//!
//! These generics are user-provided; moonproof's integration tests
//! define `R = ()` for the counter contract, etc.

use midnight_base_crypto::signatures::SigningKey;
use midnight_coin_structure::coin::Info as ShieldedCoinInfo;
use midnight_coin_structure::contract::ContractAddress;
use midnight_onchain_runtime::state::ContractState;
use midnight_storage::db::InMemoryDB;

use crate::tx_phase::UnprovenTx;
use crate::types::{CallResult, FinalizedTxData};
use crate::utils::zswap_utils::CompactZswapLocalState;

/// Port of TS `UnsubmittedTxData`.
///
/// Data relevant to any unsubmitted transaction: the typed unproven
/// ledger transaction + the list of new coins it creates so the
/// wallet can start watching for them.
#[derive(Debug, Clone)]
pub struct UnsubmittedTxData {
    /// The pre-prove transaction. Goes straight into the proof
    /// provider's `prove_tx` — no serialize/deserialize hop needed.
    pub unproven_tx: UnprovenTx,
    /// Shielded coins that the transaction produces. The wallet
    /// should track these so they become spendable after the tx lands.
    pub new_coins: Vec<ShieldedCoinInfo>,
}

// =====================================================================
// Deploy tx
// =====================================================================

/// Public portion of an unsubmitted deploy tx. Port of TS
/// `UnsubmittedDeployTxPublicData`.
#[derive(Debug, Clone)]
pub struct UnsubmittedDeployTxPublicData {
    /// The deterministic address the deploy will produce on-chain.
    pub contract_address: ContractAddress,
    /// The initial contract state the deploy installs.
    pub initial_contract_state: ContractState<InMemoryDB>,
}

/// Private portion of an unsubmitted deploy tx. Port of TS
/// `UnsubmittedDeployTxPrivateData<C>`.
#[derive(Debug, Clone)]
pub struct UnsubmittedDeployTxPrivateData<PS> {
    /// The signing key the deploy added as the contract's
    /// maintenance authority. The deployer keeps this locally.
    pub signing_key: SigningKey,
    /// The initial private state the constructor was run against.
    /// Persisted locally if the tx succeeds.
    pub initial_private_state: PS,
}

/// Base type for an unsubmitted deploy tx. Port of TS
/// `UnsubmittedDeployTxDataBase<C>`.
#[derive(Debug, Clone)]
pub struct UnsubmittedDeployTxDataBase<PS> {
    pub public: UnsubmittedDeployTxPublicData,
    pub private: UnsubmittedDeployTxPrivateData<PS>,
}

/// Full unsubmitted deploy tx data — base + the ledger-level private
/// tx + new coins + the initial zswap local state. Port of TS
/// `UnsubmittedDeployTxData<C>`.
#[derive(Debug, Clone)]
pub struct UnsubmittedDeployTxData<PS> {
    pub public: UnsubmittedDeployTxPublicData,
    pub private: UnsubmittedDeployTxPrivateDataFull<PS>,
}

/// Private portion extended with the ledger tx + new coins + initial
/// zswap state. Port of TS
/// `UnsubmittedDeployTxData<C>['private']`.
#[derive(Debug, Clone)]
pub struct UnsubmittedDeployTxPrivateDataFull<PS> {
    pub signing_key: SigningKey,
    pub initial_private_state: PS,
    pub initial_zswap_local_state: CompactZswapLocalState,
    /// The pre-prove deploy tx. `None` on the find path: a contract
    /// connected via [`crate::find_deployed_contract`] doesn't carry
    /// a fresh unproven deploy — the deploy already happened.
    pub unproven_tx: Option<UnprovenTx>,
    pub new_coins: Vec<ShieldedCoinInfo>,
}

/// Finalized deploy tx data — the public side becomes
/// [`FinalizedTxData`] merged with the deploy's own public fields.
/// Port of TS `FinalizedDeployTxDataBase<C>`.
#[derive(Debug, Clone)]
pub struct FinalizedDeployTxDataBase<PS> {
    /// Deploy-specific + finalized-tx public data.
    pub public: FinalizedDeployTxPublicData,
    pub private: UnsubmittedDeployTxPrivateData<PS>,
}

/// Public data on a finalized deploy — combines the finalized-tx
/// observation with the deploy's own public fields
/// (`contractAddress`, `initialContractState`). Port of TS
/// `FinalizedTxData & {contractAddress, initialContractState}`.
#[derive(Debug, Clone)]
pub struct FinalizedDeployTxPublicData {
    pub finalized: FinalizedTxData,
    pub contract_address: ContractAddress,
    pub initial_contract_state: ContractState<InMemoryDB>,
}

/// Finalized deploy tx data with the full private payload (including
/// the ledger tx bytes + new coins + zswap state). Port of TS
/// `FinalizedDeployTxData<C>`.
#[derive(Debug, Clone)]
pub struct FinalizedDeployTxData<PS> {
    pub public: FinalizedDeployTxPublicData,
    pub private: UnsubmittedDeployTxPrivateDataFull<PS>,
}

// =====================================================================
// Call tx
// =====================================================================

/// Unsubmitted call tx data — the output of `createUnprovenCallTx`.
/// Port of TS `UnsubmittedCallTxData<C, PCK>`.
#[derive(Debug, Clone)]
pub struct UnsubmittedCallTxData<PS, R> {
    /// Same as `CallResult` (public + private halves of the circuit
    /// execution).
    pub result: CallResult<PS, R>,
    /// Plus the ledger tx + new coins.
    pub tx: UnsubmittedTxData,
}

/// Finalized call tx data — adds the finalized-tx observation to the
/// unsubmitted form. Port of TS `FinalizedCallTxData<C, PCK>`.
#[derive(Debug, Clone)]
pub struct FinalizedCallTxData<PS, R> {
    pub result: CallResult<PS, R>,
    pub tx: UnsubmittedTxData,
    pub finalized: FinalizedTxData,
}

/// Async (fire-and-forget) call-tx submission result. Port of TS
/// `SubmittedCallTx<C, PCK>`.
#[derive(Debug, Clone)]
pub struct SubmittedCallTx<PS, R> {
    /// The transaction id the node assigned, returned immediately
    /// after submission.
    pub tx_id: crate::types::TransactionId,
    /// The full unsubmitted call-tx data — private state etc.,
    /// preserved for the caller so they can advance their local state
    /// before the tx lands.
    pub call_tx_data: UnsubmittedCallTxData<PS, R>,
}
