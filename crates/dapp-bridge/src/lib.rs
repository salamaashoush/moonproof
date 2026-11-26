//! Loopback JSON-RPC bridge between local dApps (browser companion
//! extension or native processes) and the Moonproof wallet session.
//!
//! ## Architecture
//!
//! Three layers, top-down:
//!
//! 1. **Axum HTTP server** ([`server`]) bound strictly to loopback
//!    (`127.0.0.1` + `[::1]`). Refuses to bind any other interface
//!    by construction. Single endpoint: `POST /rpc` accepting a
//!    JSON-RPC envelope whose `method` matches the Midnight
//!    [`@midnight-ntwrk/dapp-connector-api`] `WalletConnectedAPI`.
//!
//! 2. **Approval pump** ([`approval`]) — every privileged method
//!    (sign / submit / transfer-init / intent-init / balance) lands
//!    on a [`tokio::sync::broadcast`] channel. The wallet UI
//!    subscribes (via `flutter_rust_bridge`) and resolves with
//!    Approve / Reject. The HTTP handler awaits a oneshot reply,
//!    keeping the dApp's request in flight until the user decides.
//!
//! 3. **Session abstraction** ([`session`]). The bridge does not
//!    couple to `crates/wallet` directly — it consumes a
//!    [`session::DappSession`] trait the wallet implements. Keeps
//!    the bridge testable in isolation (`tests/bridge.rs` mocks
//!    the trait) and lets future hosts (mobile, headless) swap
//!    implementations without forking.
//!
//! ## Permissions
//!
//! Per-origin allow-lists persisted at `<data_dir>/dapp-permissions.json`.
//! Read-only methods (balances, addresses, txHistory, configuration)
//! prompt once per origin per method; the answer persists. Privileged
//! methods always prompt — the user must see and approve every
//! signing / submission / transfer.
//!
//! ## Security invariants
//!
//! - Bind: loopback only. [`server::Listener::bind`] returns an error
//!   for any other interface.
//! - Origin: every request carries `X-Moonproof-Origin`. Missing →
//!   HTTP 403.
//! - CORS: `*` allowed; the loopback boundary is the trust gate, so
//!   CORS itself is informational.
//! - Locked wallet: every privileged method returns
//!   [`errors::WALLET_LOCKED`] while the session is locked. dApps
//!   retry after the user re-authenticates.

#![forbid(unsafe_code)]

pub mod approval;
pub mod errors;
pub mod permissions;
pub mod rpc;
pub mod server;
pub mod session;

pub use approval::{ApprovalQueue, DappRequest, DappResponse};
pub use errors::{RpcError, RpcErrorCode};
pub use permissions::{PermissionStore, PermissionVerdict};
pub use rpc::{Method, RpcEnvelope, RpcReply};
pub use server::{Bridge, BridgeConfig, BridgeHandle};
pub use session::DappSession;
