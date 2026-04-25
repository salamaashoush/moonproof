//! # moonproof-node-client
//!
//! Rust client for the Midnight node's Substrate submission RPC.
//!
//! Midnight transactions are submitted as **unsigned** Substrate extrinsics
//! wrapping the Midnight tx bytes: `pallet_midnight.send_mn_transaction(Vec<u8>)`.
//! The Midnight bytes carry all required cryptographic signatures internally
//! (Intent signatures + ZK proofs), so the Substrate layer adds no authentication.
//!
//! Transport is WebSocket JSON-RPC on port 9944 in the local dev harness. The
//! status subscription uses `author_submitAndWatchExtrinsic`, and the wallet
//! collapses Substrate tx-pool statuses into three emitted events:
//! [`SubmissionEvent::Submitted`], [`SubmissionEvent::InBlock`], and
//! [`SubmissionEvent::Finalized`].
//!
//! ## Reference
//!
//! TS counterpart: `@midnight-ntwrk/wallet-sdk-node-client`
//! (`midnight-wallet/packages/node-client/src/effect/PolkadotNodeClient.ts`).

pub mod client;
pub mod config;
pub mod error;
pub mod event;
pub mod status;

#[cfg(feature = "polkadot")]
pub mod polkadot;

pub use client::{Genesis, NodeClient, SerializedTransaction};
pub use config::Config;
pub use error::NodeClientError;
pub use event::{SubmissionEvent, SubmissionStage};
pub use status::{SubmissionOutcome, TxStatus};

#[cfg(feature = "polkadot")]
pub use polkadot::PolkadotNodeClient;
