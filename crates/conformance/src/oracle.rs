//! The official `@midnight-ntwrk/compact-runtime`, driven through
//! `scripts/conformance-worker.mjs` over newline-delimited JSON.

use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

use anyhow::{Context, Result, bail};
use serde_json::{Value, json};

/// A running worker process.
pub struct Oracle {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    runtime_version: String,
}

impl Oracle {
    /// Start the worker under `bun`, resolving the runtime from the
    /// workspace's `node_modules`.
    ///
    /// # Errors
    ///
    /// When `bun` or the worker cannot start, or the worker does not
    /// answer a ping.
    pub fn spawn() -> Result<Self> {
        let root = crate::workspace_root();
        let mut child = Command::new("bun")
            .arg(root.join("scripts/conformance-worker.mjs"))
            .env("NODE_PATH", root.join("node_modules"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .context("starting the compact-runtime worker (is `bun` installed?)")?;
        let stdin = child.stdin.take().context("worker stdin")?;
        let stdout = BufReader::new(child.stdout.take().context("worker stdout")?);
        let mut oracle = Self {
            child,
            stdin,
            stdout,
            runtime_version: String::new(),
        };
        let pong = oracle.request(&json!({ "cmd": "ping" }))?;
        let Some(version) = pong["runtimeVersion"].as_str() else {
            bail!("compact-runtime worker did not answer the ping: {pong}");
        };
        version.clone_into(&mut oracle.runtime_version);
        Ok(oracle)
    }

    /// The compact-runtime version the worker loaded.
    #[must_use]
    pub fn runtime_version(&self) -> &str {
        &self.runtime_version
    }

    /// Send one request and read its answer.
    ///
    /// # Errors
    ///
    /// When the worker has exited or answers with something other than
    /// a JSON line.
    pub fn request(&mut self, request: &Value) -> Result<Value> {
        writeln!(self.stdin, "{request}").context("writing to the worker")?;
        self.stdin.flush().context("flushing the worker")?;
        let mut line = String::new();
        if self
            .stdout
            .read_line(&mut line)
            .context("reading the worker")?
            == 0
        {
            bail!("the compact-runtime worker exited");
        }
        serde_json::from_str(&line).with_context(|| format!("worker answered {line:?}"))
    }
}

impl Drop for Oracle {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
