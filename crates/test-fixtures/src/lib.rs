//! Shared integration-test harness for moonproof crates.
//!
//! Wraps `midnight-local-dev`'s docker-compose stack with Rust-side helpers
//! that integration tests use to:
//!
//! 1. Resolve endpoint URLs (from env vars, with `localhost` defaults)
//! 2. Check reachability of the node / indexer / proof-server
//! 3. Skip tests gracefully when services aren't running — so
//!    `cargo test` always passes in isolation, while `cargo test -- --ignored`
//!    runs the full matrix against a live network.
//!
//! Integration test convention:
//!
//! ```no_run
//! # async fn example() {
//! #[tokio::test]
//! #[ignore = "requires local midnight network (see scripts/start-local-dev.sh)"]
//! async fn my_integration_test() {
//!     let Some(endpoints) = moonproof_test_fixtures::require_local_dev().await
//!     else { return; };
//!     // … use endpoints …
//! }
//! # }
//! ```

use std::time::Duration;

use thiserror::Error;

/// Default URL for the Midnight node RPC.
pub const DEFAULT_NODE_URL: &str = "http://127.0.0.1:9944";
/// Default URL for the indexer's GraphQL API host.
pub const DEFAULT_INDEXER_URL: &str = "http://127.0.0.1:8088";
/// Default URL for the Midnight proof server.
pub const DEFAULT_PROOF_SERVER_URL: &str = "http://127.0.0.1:6300";

/// Env vars moonproof harness honors.
pub const ENV_NODE_URL: &str = "MOONPROOF_NODE_URL";
pub const ENV_INDEXER_URL: &str = "MOONPROOF_INDEXER_URL";
pub const ENV_PROOF_SERVER_URL: &str = "MOONPROOF_PROOF_SERVER_URL";

/// URLs for the three services an integration test might need.
#[derive(Debug, Clone)]
pub struct LocalDevEndpoints {
    pub node_url: String,
    pub indexer_url: String,
    pub proof_server_url: String,
}

impl Default for LocalDevEndpoints {
    fn default() -> Self {
        Self::from_env()
    }
}

impl LocalDevEndpoints {
    /// Read endpoints from environment variables, falling back to the
    /// defaults for a local docker-compose run.
    #[must_use]
    pub fn from_env() -> Self {
        Self {
            node_url: std::env::var(ENV_NODE_URL).unwrap_or_else(|_| DEFAULT_NODE_URL.to_owned()),
            indexer_url: std::env::var(ENV_INDEXER_URL)
                .unwrap_or_else(|_| DEFAULT_INDEXER_URL.to_owned()),
            proof_server_url: std::env::var(ENV_PROOF_SERVER_URL)
                .unwrap_or_else(|_| DEFAULT_PROOF_SERVER_URL.to_owned()),
        }
    }

    /// GraphQL v4 endpoint derived from `indexer_url`.
    #[must_use]
    pub fn indexer_graphql_url(&self) -> String {
        format!("{}/api/v4/graphql", self.indexer_url.trim_end_matches('/'))
    }

    /// WebSocket form of the node URL. Substrate's `author_submit*` RPC
    /// methods stream status updates over a subscription, which requires a
    /// WebSocket transport. Rewrites `http://` → `ws://` and `https://` →
    /// `wss://`; leaves already-WebSocket URLs untouched.
    #[must_use]
    pub fn node_ws_url(&self) -> String {
        if self.node_url.starts_with("ws://") || self.node_url.starts_with("wss://") {
            self.node_url.clone()
        } else if let Some(rest) = self.node_url.strip_prefix("https://") {
            format!("wss://{rest}")
        } else if let Some(rest) = self.node_url.strip_prefix("http://") {
            format!("ws://{rest}")
        } else {
            self.node_url.clone()
        }
    }

    /// Quick reachability check. Returns `true` iff the node, indexer, and
    /// proof server all respond within `per_endpoint_timeout`.
    pub async fn all_reachable(&self, per_endpoint_timeout: Duration) -> bool {
        let Ok(client) = reqwest::Client::builder()
            .timeout(per_endpoint_timeout)
            .build()
        else {
            return false;
        };

        let node_url = format!("{}/health", self.node_url.trim_end_matches('/'));
        let proof_url = format!("{}/health", self.proof_server_url.trim_end_matches('/'));
        let indexer_url = self.indexer_graphql_url();
        let client_ref = &client;

        // GraphQL endpoint replies to GET with 200 or 405 depending on version;
        // any HTTP reply means the service is up, so for the indexer we only
        // require `send()` to succeed.
        let indexer = async move { client_ref.get(&indexer_url).send().await.is_ok() };

        let (n, p, i) = tokio::join!(
            check_health(client_ref, node_url),
            check_health(client_ref, proof_url),
            indexer
        );
        n && p && i
    }

    /// Poll every endpoint until reachable or `total_timeout` elapses.
    /// Useful in CI scripts that just started the stack.
    pub async fn wait_ready(&self, total_timeout: Duration) -> Result<(), WaitError> {
        let deadline = tokio::time::Instant::now() + total_timeout;
        let poll_timeout = Duration::from_secs(2);

        loop {
            if self.all_reachable(poll_timeout).await {
                return Ok(());
            }
            if tokio::time::Instant::now() >= deadline {
                return Err(WaitError::Timeout {
                    waited: total_timeout,
                });
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
    }
}

async fn check_health(client: &reqwest::Client, url: String) -> bool {
    client
        .get(&url)
        .send()
        .await
        .map(|r| r.status().is_success())
        .unwrap_or(false)
}

#[derive(Debug, Error)]
pub enum WaitError {
    #[error("local-dev network did not become reachable within {waited:?}")]
    Timeout { waited: Duration },
}

/// Gate an integration test on local-dev reachability.
///
/// Returns `Some(endpoints)` if all three services respond within 3s. If not,
/// prints a skip message to stderr and returns `None` so the test can early-
/// return — meaning an un-provisioned environment gets a green test instead
/// of a red one.
///
/// Pair with `#[ignore]` so the test isn't run by default:
///
/// ```no_run
/// # async fn example() {
/// #[tokio::test]
/// #[ignore = "requires local midnight network"]
/// async fn my_test() {
///     let Some(eps) = moonproof_test_fixtures::require_local_dev().await
///     else { return; };
///     // … real test against eps …
/// }
/// # }
/// ```
pub async fn require_local_dev() -> Option<LocalDevEndpoints> {
    let eps = LocalDevEndpoints::from_env();
    if eps.all_reachable(Duration::from_secs(3)).await {
        Some(eps)
    } else {
        eprintln!();
        eprintln!("  ⚠ moonproof integration harness not reachable");
        eprintln!("     node:         {}", eps.node_url);
        eprintln!("     indexer:      {}", eps.indexer_url);
        eprintln!("     proof-server: {}", eps.proof_server_url);
        eprintln!();
        eprintln!("  start it with: scripts/start-local-dev.sh");
        eprintln!("  (skipping test)");
        eprintln!();
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_endpoints_match_standalone_yml() {
        let eps = LocalDevEndpoints {
            node_url: DEFAULT_NODE_URL.to_owned(),
            indexer_url: DEFAULT_INDEXER_URL.to_owned(),
            proof_server_url: DEFAULT_PROOF_SERVER_URL.to_owned(),
        };
        assert_eq!(
            eps.indexer_graphql_url(),
            "http://127.0.0.1:8088/api/v4/graphql"
        );
    }

    #[test]
    fn trailing_slash_is_trimmed_from_indexer_graphql_url() {
        let eps = LocalDevEndpoints {
            node_url: DEFAULT_NODE_URL.to_owned(),
            indexer_url: "http://example.com:8088/".to_owned(),
            proof_server_url: DEFAULT_PROOF_SERVER_URL.to_owned(),
        };
        assert_eq!(
            eps.indexer_graphql_url(),
            "http://example.com:8088/api/v4/graphql"
        );
    }

    fn eps_with_node(node_url: &str) -> LocalDevEndpoints {
        LocalDevEndpoints {
            node_url: node_url.to_owned(),
            indexer_url: DEFAULT_INDEXER_URL.to_owned(),
            proof_server_url: DEFAULT_PROOF_SERVER_URL.to_owned(),
        }
    }

    #[test]
    fn node_ws_url_rewrites_http_to_ws() {
        assert_eq!(
            eps_with_node("http://127.0.0.1:9944").node_ws_url(),
            "ws://127.0.0.1:9944"
        );
    }

    #[test]
    fn node_ws_url_rewrites_https_to_wss() {
        assert_eq!(
            eps_with_node("https://node.example:443").node_ws_url(),
            "wss://node.example:443"
        );
    }

    #[test]
    fn node_ws_url_passes_through_ws_and_wss() {
        assert_eq!(
            eps_with_node("ws://127.0.0.1:9944").node_ws_url(),
            "ws://127.0.0.1:9944"
        );
        assert_eq!(
            eps_with_node("wss://node.example:443").node_ws_url(),
            "wss://node.example:443"
        );
    }

    // Env-mutation test intentionally omitted: the workspace forbids
    // `unsafe` code, and `std::env::set_var` is `unsafe` in Rust 1.80+.
    // The env precedence is exercised implicitly by every integration test
    // that uses `from_env()`.
}
