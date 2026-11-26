//! Rust client for the Midnight indexer's GraphQL API.
//!
//! Drop-in equivalent to `@midnight-ntwrk/midnight-js-indexer-public-data-provider`,
//! extended to cover the full indexer v4 surface — including governance history,
//! SPO metadata, epoch/committee, and dust queries that the official midnight-js
//! SDK does not yet expose.
//!
//! The indexer is read-only (except for wallet-session mutations). Transaction
//! submission goes to the Midnight node directly and will live in a separate
//! crate (`moonproof-node-client`).

mod client;
pub mod endpoint;
mod error;
pub mod events;
pub mod pagination;
mod provider;
mod queries;
pub mod subscription;
mod types;
mod ws;

pub use client::HttpIndexerClient;
pub use endpoint::{redact_project_id, IndexerEndpoint};
pub use error::IndexerError;
pub use provider::PublicDataProvider;
pub use subscription::{
    graphql_ws_url, run_subscription, subscribe_blocks, subscribe_contract_actions,
    subscribe_dust_generations, subscribe_dust_ledger_events,
    subscribe_dust_nullifier_transactions, subscribe_shielded_nullifier_transactions,
    subscribe_shielded_transactions, subscribe_unshielded_transactions,
    subscribe_zswap_ledger_events, BlockStream, ContractActionStream, DustGenerationsStream,
    DustLedgerEventStream, DustNullifierStream, ShieldedNullifierStream, ShieldedTxStream,
    SubscriptionError, SubscriptionItem, SubscriptionStream, UnshieldedTxStream,
    ZswapLedgerEventStream,
};
pub use types::{
    Block, BlockOffset, BlockRef, BlockTickRaw, BlockTickTransactionRef,
    BridgeClaimTransactionData, CommitteeMember, ConnectOptions, ContractAction,
    ContractActionKind, ContractActionOffset, ContractActionTickRaw, ContractBalance,
    DParameterChange, DustGenerationDtimeUpdateRaw, DustGenerationStatus, DustGenerations,
    DustGenerationsItemRaw, DustGenerationsProgressRaw, DustGenerationsTickRaw, DustLedgerEventRaw,
    DustNullifierMatchRaw, DustRegistration, EpochInfo, EpochPerf, FirstValidEpoch,
    MerkleTreeCollapsedUpdate, PoolMetadata, PresenceEvent, RegisteredStat, RegisteredTotals,
    RegularTransactionData, ShieldedNullifierMatchRaw, ShieldedTxRaw, Spo, SpoComposite,
    SpoIdentity, StakeShare, TermsAndConditionsChange, Transaction, TransactionKind,
    TransactionOffset, TransactionResult, TransactionResultStatus, TransactionSegment,
    UnshieldedTxRaw, UnshieldedUtxoRaw, ZswapLedgerEventRaw,
};
