//! Programmatic local-dev harness for Midnight.
//!
//! Spins up a node + indexer + proof-server stack via the Docker
//! daemon (bollard, no docker-compose runtime) and exposes the
//! lifecycle as a typed Rust API. The moonproof CLI binary is one
//! consumer; downstream dApp test suites are another.
//!
//! ## Example
//!
//! ```ignore
//! use moonproof_harness::{orchestrator, spec};
//!
//! #[tokio::test]
//! async fn dapp_against_live_harness() {
//!     let docker = orchestrator::connect().expect("docker daemon reachable");
//!     let harness = spec::default_spec();
//!     orchestrator::pull_all(&docker, &harness).await.unwrap();
//!     orchestrator::ensure_network(&docker, &harness).await.unwrap();
//!     orchestrator::create_and_start_all(&docker, &harness).await.unwrap();
//!     // ... run dApp tests against http://127.0.0.1:6300, ws://127.0.0.1:9944, ...
//! }
//! ```
//!
//! Replaces upstream `midnight-js/testkit-js` `compose.yml` /
//! `proof-server.yml` files entirely — image digests are pinnable
//! via the public spec API and the whole lifecycle is `async`.

pub mod health;
pub mod orchestrator;
pub mod sandbox;
pub mod spec;
pub mod warm_cache;

pub use sandbox::{Sandbox, SandboxBuilder, SandboxPorts};
pub use warm_cache::{
    derive_cache_key, warm_image_ref, WARM_IMAGE_PREFIX, WARM_SERVICE_KEYS,
};
