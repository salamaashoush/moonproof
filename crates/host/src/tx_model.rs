//! Data shapes flowing between the unproven-tx builders
//! (`create_unproven_deploy_tx`, `create_unproven_call_tx`), the
//! submit-tx pipeline (`submit_tx`), and the high-level
//! `deploy_contract` / `find_deployed_contract` / `call` entry points.
//!
//! Private state and circuit return values are typed as
//! [`RuntimeValue`] uniformly — the IR descriptors carry shape
//! information; values are dynamically typed at this layer.

use midnight_base_crypto::signatures::SigningKey;
use midnight_coin_structure::coin::Info as ShieldedCoinInfo;
use midnight_coin_structure::contract::ContractAddress;
use midnight_onchain_runtime::state::ContractState;
use midnight_storage::db::InMemoryDB;
use moonproof_runtime_ir::RuntimeValue;

use crate::tx_phase::UnprovenTx;
use crate::types::{CallResult, FinalizedTxData};
use crate::utils::zswap_utils::CompactZswapLocalState;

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

/// Public portion of an unsubmitted deploy tx.
#[derive(Debug, Clone)]
pub struct UnsubmittedDeployTxPublicData {
    /// The deterministic address the deploy will produce on-chain.
    pub contract_address: ContractAddress,
    /// The initial contract state the deploy installs.
    pub initial_contract_state: ContractState<InMemoryDB>,
}

/// Private portion of an unsubmitted deploy tx.
#[derive(Debug, Clone)]
pub struct UnsubmittedDeployTxPrivateData {
    /// The signing key the deploy added as the contract's
    /// maintenance authority. The deployer keeps this locally.
    pub signing_key: SigningKey,
    /// The initial private state the constructor was run against.
    /// Persisted locally if the tx succeeds.
    pub initial_private_state: RuntimeValue,
}

/// Base type for an unsubmitted deploy tx.
#[derive(Debug, Clone)]
pub struct UnsubmittedDeployTxDataBase {
    pub public: UnsubmittedDeployTxPublicData,
    pub private: UnsubmittedDeployTxPrivateData,
}

/// Full unsubmitted deploy tx data — base + the ledger-level private
/// tx + new coins + the initial zswap local state.
#[derive(Debug, Clone)]
pub struct UnsubmittedDeployTxData {
    pub public: UnsubmittedDeployTxPublicData,
    pub private: UnsubmittedDeployTxPrivateDataFull,
}

/// Private portion extended with the ledger tx + new coins + initial
/// zswap state.
#[derive(Debug, Clone)]
pub struct UnsubmittedDeployTxPrivateDataFull {
    pub signing_key: SigningKey,
    pub initial_private_state: RuntimeValue,
    pub initial_zswap_local_state: CompactZswapLocalState,
    /// The pre-prove deploy tx. `None` on the find path: a contract
    /// connected via [`crate::find_deployed_contract`] doesn't carry
    /// a fresh unproven deploy — the deploy already happened.
    pub unproven_tx: Option<UnprovenTx>,
    pub new_coins: Vec<ShieldedCoinInfo>,
}

/// Finalized deploy tx data — public side combines the
/// [`FinalizedTxData`] observation with the deploy's own public fields.
#[derive(Debug, Clone)]
pub struct FinalizedDeployTxDataBase {
    /// Deploy-specific + finalized-tx public data.
    pub public: FinalizedDeployTxPublicData,
    pub private: UnsubmittedDeployTxPrivateData,
}

/// Public data on a finalized deploy — combines the finalized-tx
/// observation with the deploy's own public fields
/// (`contract_address`, `initial_contract_state`).
#[derive(Debug, Clone)]
pub struct FinalizedDeployTxPublicData {
    pub finalized: FinalizedTxData,
    pub contract_address: ContractAddress,
    pub initial_contract_state: ContractState<InMemoryDB>,
}

/// Finalized deploy tx data with the full private payload (including
/// the ledger tx bytes + new coins + zswap state).
#[derive(Debug, Clone)]
pub struct FinalizedDeployTxData {
    pub public: FinalizedDeployTxPublicData,
    pub private: UnsubmittedDeployTxPrivateDataFull,
}

// =====================================================================
// Call tx
// =====================================================================

/// Unsubmitted call tx data — the output of `create_unproven_call_tx`.
#[derive(Debug, Clone)]
pub struct UnsubmittedCallTxData {
    /// Public + private halves of the circuit execution.
    pub result: CallResult,
    /// Plus the ledger tx + new coins.
    pub tx: UnsubmittedTxData,
}

/// Finalized call tx data — adds the finalized-tx observation to the
/// unsubmitted form.
#[derive(Debug, Clone)]
pub struct FinalizedCallTxData {
    pub result: CallResult,
    pub tx: UnsubmittedTxData,
    pub finalized: FinalizedTxData,
}

/// Async (fire-and-forget) call-tx submission result.
#[derive(Debug, Clone)]
pub struct SubmittedCallTx {
    /// The transaction id the node assigned, returned immediately
    /// after submission.
    pub tx_id: crate::types::TransactionId,
    /// The full unsubmitted call-tx data — private state etc.,
    /// preserved for the caller so they can advance their local state
    /// before the tx lands.
    pub call_tx_data: UnsubmittedCallTxData,
}
