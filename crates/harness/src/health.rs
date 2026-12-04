//! Readiness probes for harness services. Three flavours:
//!
//! - [`wait_for_log_pattern`] — tails a container's log stream via
//!   bollard and matches each line against a regex. Used for custom
//!   services that don't expose an HTTP health endpoint.
//!
//! - [`wait_for_http_health`] — polls a URL until it returns 2xx.
//!   Used for `indexer` (`/ready`) and `proof-server` (`/health`), so
//!   readiness works both on cold start and on already-running
//!   containers whose startup logs have rolled over.
//!
//! - [`wait_for_substrate_block`] — polls a Substrate JSON-RPC
//!   endpoint until a given block height exists. Used for the node,
//!   whose `/health` goes green at genesis.
//!
//! All have a deadline; on expiry they error with a diagnostic that
//! names the service so the caller can dump the failed container's
//! tail.

use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use bollard::container::LogOutput;
use bollard::query_parameters::LogsOptionsBuilder;
use bollard::Docker;
use futures::StreamExt;
use regex::Regex;

use crate::spec::ReadinessSignal;

const HTTP_POLL_INTERVAL: Duration = Duration::from_millis(500);

/// Tail the container's log stream and return as soon as one line
/// matches `pattern`. Errors with a deadline-exceeded message if no
/// match arrives in `deadline`.
pub async fn wait_for_log_pattern(
    docker: &Docker,
    container: &str,
    pattern: &str,
    deadline: Duration,
) -> Result<()> {
    let regex = Regex::new(pattern).with_context(|| format!("compiling log regex {pattern:?}"))?;
    let opts = LogsOptionsBuilder::default()
        .stdout(true)
        .stderr(true)
        .follow(true)
        .tail("all")
        .build();

    let mut stream = docker.logs(container, Some(opts));
    let started = Instant::now();
    while let Ok(Some(item)) =
        tokio::time::timeout(remaining(started, deadline), stream.next()).await
    {
        let chunk = item.with_context(|| format!("tailing logs for {container}"))?;
        let line = log_chunk_to_string(&chunk);
        if regex.is_match(&line) {
            return Ok(());
        }
    }
    anyhow::bail!(
        "container {container} did not emit log matching {pattern:?} within {deadline:?}"
    );
}

/// Poll `url` until an HTTP request to it returns 2xx. Errors with a
/// deadline-exceeded message if the URL never responds successfully
/// in `deadline`.
pub async fn wait_for_http_health(url: &str, deadline: Duration) -> Result<()> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(5))
        .build()
        .context("building reqwest client")?;
    let started = Instant::now();
    loop {
        match client.get(url).send().await {
            Ok(resp) if resp.status().is_success() => return Ok(()),
            Ok(_) | Err(_) => {}
        }
        if started.elapsed() >= deadline {
            anyhow::bail!("{url} did not return 2xx within {deadline:?}");
        }
        tokio::time::sleep(HTTP_POLL_INTERVAL).await;
    }
}

/// Poll `rpc_url` with `chain_getBlockHash` until the node reports a
/// hash for `height`. Substrate returns a null result for a height it
/// hasn't produced yet.
pub async fn wait_for_substrate_block(
    rpc_url: &str,
    height: u64,
    deadline: Duration,
) -> Result<()> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(5))
        .build()
        .context("building reqwest client")?;
    let body = serde_json::json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "chain_getBlockHash",
        "params": [height],
    });
    let started = Instant::now();
    loop {
        if let Ok(resp) = client.post(rpc_url).json(&body).send().await {
            if let Ok(json) = resp.json::<serde_json::Value>().await {
                if json.get("result").is_some_and(|r| !r.is_null()) {
                    return Ok(());
                }
            }
        }
        if started.elapsed() >= deadline {
            anyhow::bail!("{rpc_url} did not reach block {height} within {deadline:?}");
        }
        tokio::time::sleep(HTTP_POLL_INTERVAL).await;
    }
}

/// Run whichever probe `signal` names.
pub async fn wait_for_signal(
    docker: &Docker,
    container: &str,
    signal: &ReadinessSignal,
    deadline: Duration,
) -> Result<()> {
    match signal {
        ReadinessSignal::LogPattern(pattern) => {
            wait_for_log_pattern(docker, container, pattern, deadline).await
        }
        ReadinessSignal::HttpHealth(url) => wait_for_http_health(url, deadline).await,
        ReadinessSignal::SubstrateBlock { rpc_url, height } => {
            wait_for_substrate_block(rpc_url, *height, deadline).await
        }
    }
}

fn remaining(started: Instant, deadline: Duration) -> Duration {
    deadline.saturating_sub(started.elapsed())
}

fn log_chunk_to_string(chunk: &LogOutput) -> String {
    let bytes = match chunk {
        LogOutput::StdOut { message }
        | LogOutput::StdErr { message }
        | LogOutput::Console { message }
        | LogOutput::StdIn { message } => message.as_ref(),
    };
    String::from_utf8_lossy(bytes).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remaining_returns_zero_after_deadline() {
        let started = Instant::now()
            .checked_sub(Duration::from_secs(10))
            .expect("monotonic clock is at least 10s past its epoch");
        let r = remaining(started, Duration::from_secs(5));
        assert_eq!(r, Duration::ZERO);
    }

    #[test]
    fn log_chunk_to_string_handles_stdout_and_stderr() {
        // bollard re-exports `bytes::Bytes` via its container module
        // surface; reach through `LogOutput`'s constructor.
        use bollard::container::LogOutput;
        let payload: &'static [u8] = b"hello world\n";
        let s = log_chunk_to_string(&LogOutput::StdOut {
            message: payload.into(),
        });
        assert_eq!(s, "hello world\n");
        let s = log_chunk_to_string(&LogOutput::StdErr {
            message: b"oops\n".as_slice().into(),
        });
        assert_eq!(s, "oops\n");
    }

    #[tokio::test]
    async fn wait_for_http_health_times_out_quickly_against_unreachable_url() {
        // Port 1 is reserved + nothing listens; reqwest will fail
        // every probe and the deadline fires. Verifies the bail
        // message uses the deadline literal.
        let url = "http://127.0.0.1:1/health";
        let r = wait_for_http_health(url, Duration::from_millis(200)).await;
        let err = r.expect_err("should fail when nothing listens");
        let msg = format!("{err}");
        assert!(msg.contains("did not return 2xx"), "got: {msg}");
    }
}
