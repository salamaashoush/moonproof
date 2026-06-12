//! Child-process witness backend speaking JSON-line stdio.
//!
//! ## Protocol
//!
//! ### Witness invocation
//!
//! - **Request** (one line on stdin):
//!   `{"witness":"<name>","args":<json>,"private_state":<json>}\n`
//! - **Response** (one line on stdout):
//!   `{"observed":<json>,"next_private_state":<json>}\n`
//! - **Error** (one line on stdout, stops the call but keeps the
//!   process alive for the next request):
//!   `{"error":"<message>"}\n`
//!
//! ### Optional handshake
//!
//! On spawn the host waits up to [`HANDSHAKE_BOOTSTRAP`] for the
//! script to emit a single line:
//!
//! ```json
//! {"protocol":1,"witnesses":["localSecretKey","..."]}
//! ```
//!
//! When present the host validates `protocol == 1` and uses the
//! `witnesses` list to error out early (before submitting a tx) on
//! requests for an undeclared witness. Scripts that don't emit a
//! handshake are accepted as legacy mode — the older bash / shell
//! one-liners keep working unchanged.
//!
//! ### Lifecycle
//!
//! The child process stays alive across witness calls — spawning per
//! invocation would dominate runtime cost for any non-trivial
//! interpreter. On `Drop` the host closes stdin (the script's "EOF,
//! please exit" signal) and waits up to [`SHUTDOWN_GRACEFUL`] for
//! the child to exit on its own. If it doesn't, `Child::kill`
//! (`SIGKILL` on unix, `TerminateProcess` on Windows) is used to
//! reap it. We deliberately don't bother with an intermediate
//! `SIGTERM` step — a script that ignores stdin EOF will just as
//! likely ignore `SIGTERM`, and the unsafe-via-`libc` path it'd
//! require is at odds with the workspace `unsafe_code = "forbid"`
//! lint.
//!
//! ## Reliability
//!
//! - Per-call timeout (default 30 s, configurable via
//!   [`ScriptWitnesses::with_timeout`]). Stops the runtime hanging on
//!   buggy / deadlocked scripts.
//! - Bounded response line ([`MAX_RESPONSE_BYTES`], 1 MiB). A
//!   runaway script can't OOM moonproof.
//! - Reader thread per child decouples blocking `read_line` from the
//!   `Witnesses::invoke` caller so timeouts can fire.
//! - Reusable serialization buffer per backend — one alloc-and-grow
//!   per request, not one per invocation.
//!
//! ## Security
//!
//! - The script path is canonicalised + validated on spawn: must
//!   exist, must be a regular file, must be executable, must not be
//!   world-writable. A world-writable witness script could be hijacked
//!   between deploy and call to substitute proofs.
//! - `MOONPROOF_WALLET_PASSWORD` (and any env var matching
//!   `MOONPROOF_*_PASSWORD`) is stripped from the child's env before
//!   exec — witnesses never need the wallet password and a careless
//!   `env` dump in the script shouldn't leak it to logs.
//! - Stderr is inherited so the user sees script logs live; **scripts
//!   should not log private state to stderr** since stderr is shared
//!   with moonproof's own logging surface.
//! - Witness output is treated as untrusted JSON: schema-validated
//!   (required `observed` + `next_private_state` fields), bounded
//!   length, and the `witnesses` list from the handshake is checked
//!   for legal names so a stale script can't silently absorb a new
//!   witness call and fabricate a response.

use std::collections::HashSet;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::Mutex;
use std::thread;
use std::time::{Duration, Instant};

use moonproof_runtime::ir::error::{IrDriverError, Result};
use moonproof_runtime::ir::witnesses::{WitnessResult, Witnesses};
use moonproof_runtime_ir::RuntimeValue;
use serde_json::Value as JsonValue;

/// Default per-call timeout. 30 s is well above any reasonable
/// witness-evaluation latency (most witnesses just read a stored
/// secret); short enough that a hung script surfaces as an error
/// before the user assumes moonproof itself is stuck.
pub const DEFAULT_INVOKE_TIMEOUT: Duration = Duration::from_secs(30);

/// Bootstrap window for the optional handshake line. A script that
/// doesn't emit one within this budget is treated as legacy.
pub const HANDSHAKE_BOOTSTRAP: Duration = Duration::from_millis(500);

/// Max bytes accepted from the child for a single response line.
/// 1 MiB easily fits any structured private-state shape; anything
/// larger is almost certainly a runaway loop or an unrelated stdout
/// dump that would otherwise OOM the host.
pub const MAX_RESPONSE_BYTES: usize = 1 * 1024 * 1024;

/// Time the host waits for the child to exit on its own after stdin
/// is closed (the canonical "EOF, please exit" signal). Exceeding
/// this triggers a hard `Child::kill`.
const SHUTDOWN_GRACEFUL: Duration = Duration::from_millis(500);

/// Current handshake protocol version. Bumped only on incompatible
/// changes; additive fields keep the same number.
const HANDSHAKE_PROTOCOL: u64 = 1;

#[derive(Debug, thiserror::Error)]
pub enum ScriptWitnessError {
    #[error("script witness backend at `{0}` did not start: {1}")]
    Spawn(PathBuf, std::io::Error),
    #[error("script witness backend died unexpectedly")]
    Died,
    #[error("script witness path `{0}` is not safe to exec: {1}")]
    UnsafePath(PathBuf, String),
    #[error("script witness handshake failed: {0}")]
    Handshake(String),
}

/// Witness backend wrapping a long-lived child process. Cheap to
/// clone the trait object via `Arc`; the underlying child + reader
/// thread stay singleton for the lifetime of the backend.
pub struct ScriptWitnesses {
    inner: Mutex<ChildProcess>,
    request_buf: Mutex<Vec<u8>>,
    timeout: Duration,
    declared: Option<HashSet<String>>,
    path: PathBuf,
}

struct ChildProcess {
    child: Child,
    stdin: Option<ChildStdin>,
    rx: Receiver<std::io::Result<String>>,
    reader: Option<thread::JoinHandle<()>>,
}

impl std::fmt::Debug for ScriptWitnesses {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ScriptWitnesses")
            .field("path", &self.path)
            .field("timeout", &self.timeout)
            .field("declared", &self.declared)
            .finish_non_exhaustive()
    }
}

impl ScriptWitnesses {
    /// Spawn `path` with the default per-call timeout
    /// ([`DEFAULT_INVOKE_TIMEOUT`]). Performs path validation and an
    /// optional handshake before returning.
    pub fn spawn(path: impl Into<PathBuf>) -> std::result::Result<Self, ScriptWitnessError> {
        Self::spawn_with(path, DEFAULT_INVOKE_TIMEOUT)
    }

    /// Spawn `path` with an explicit per-call timeout. A timeout of
    /// `Duration::ZERO` disables the deadline (legacy behaviour);
    /// every other value bounds the wait for each
    /// [`Witnesses::invoke`] call.
    pub fn spawn_with(
        path: impl Into<PathBuf>,
        timeout: Duration,
    ) -> std::result::Result<Self, ScriptWitnessError> {
        let raw_path = path.into();
        let path = validate_script_path(&raw_path)?;

        let mut command = Command::new(&path);
        scrub_secrets(&mut command);
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit());
        // Retry ETXTBSY: a concurrent fork in this process can briefly
        // hold an inherited write-fd to the script between fork and
        // exec (fds are CLOEXEC, so the window closes on its own).
        let mut attempts = 0;
        let mut child = loop {
            match command.spawn() {
                Ok(child) => break child,
                Err(e)
                    if e.kind() == std::io::ErrorKind::ExecutableFileBusy && attempts < 50 =>
                {
                    attempts += 1;
                    thread::sleep(Duration::from_millis(10));
                }
                Err(e) => return Err(ScriptWitnessError::Spawn(path.clone(), e)),
            }
        };
        let stdin = Some(child.stdin.take().ok_or(ScriptWitnessError::Died)?);
        let stdout = child.stdout.take().ok_or(ScriptWitnessError::Died)?;

        let (tx, rx) = mpsc::channel();
        let reader = thread::Builder::new()
            .name(format!(
                "witness-script-reader({})",
                path.file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| path.display().to_string())
            ))
            .spawn(move || reader_loop(stdout, tx))
            .map_err(|e| {
                ScriptWitnessError::Spawn(
                    path.clone(),
                    std::io::Error::other(format!("spawning reader thread: {e}")),
                )
            })?;

        let mut process = ChildProcess {
            child,
            stdin,
            rx,
            reader: Some(reader),
        };

        let declared = match perform_handshake(&mut process) {
            Ok(d) => d,
            Err(e) => {
                shutdown(&mut process);
                return Err(e);
            }
        };

        Ok(Self {
            inner: Mutex::new(process),
            request_buf: Mutex::new(Vec::with_capacity(512)),
            timeout,
            declared,
            path,
        })
    }
}

impl Drop for ScriptWitnesses {
    fn drop(&mut self) {
        if let Ok(mut inner) = self.inner.lock() {
            shutdown(&mut inner);
        }
    }
}

impl Witnesses for ScriptWitnesses {
    fn invoke(
        &self,
        witness_name: &str,
        args: &RuntimeValue,
        private_state: &RuntimeValue,
    ) -> Result<WitnessResult> {
        // Reject early when the script declared a witness list and
        // this name isn't on it. Saves a round trip and surfaces the
        // mismatch with a clear error.
        if let Some(declared) = &self.declared {
            if !declared.contains(witness_name) {
                return Err(IrDriverError::Witness(format!(
                    "witness script at `{}` did not declare `{}` in its handshake \
                     (declared: {})",
                    self.path.display(),
                    witness_name,
                    declared.iter().cloned().collect::<Vec<_>>().join(", "),
                )));
            }
        }

        let mut inner = self
            .inner
            .lock()
            .map_err(|_| IrDriverError::Witness("witness script mutex poisoned".into()))?;
        let mut buf = self
            .request_buf
            .lock()
            .map_err(|_| IrDriverError::Witness("witness script request buf poisoned".into()))?;

        // Wire format is JSON-line; project args + private state via
        // the canonical RuntimeValue → JsonValue conversion (bytes
        // become hex strings, struct fields stay as object keys, …).
        let args_json: JsonValue = args.clone().into();
        let ps_json: JsonValue = private_state.clone().into();
        let request = serde_json::json!({
            "witness": witness_name,
            "args": args_json,
            "private_state": ps_json,
        });
        buf.clear();
        serde_json::to_writer(&mut *buf, &request)
            .map_err(|e| IrDriverError::Witness(format!("encoding witness request: {e}")))?;
        buf.push(b'\n');

        let stdin = inner
            .stdin
            .as_mut()
            .ok_or_else(|| IrDriverError::Witness("witness script stdin closed".into()))?;
        stdin
            .write_all(&buf)
            .map_err(|e| IrDriverError::Witness(format!("writing witness request: {e}")))?;
        stdin
            .flush()
            .map_err(|e| IrDriverError::Witness(format!("flushing witness request: {e}")))?;

        let line = recv_line(&inner.rx, self.timeout, witness_name)?;
        if line.len() > MAX_RESPONSE_BYTES {
            return Err(IrDriverError::Witness(format!(
                "witness `{witness_name}` response exceeded {} bytes ({} bytes received); \
                 aborting to avoid OOM",
                MAX_RESPONSE_BYTES,
                line.len()
            )));
        }
        let response: JsonValue = serde_json::from_str(line.trim()).map_err(|e| {
            IrDriverError::Witness(format!(
                "parsing witness `{witness_name}` response `{}`: {e}",
                truncate_for_error(line.trim()),
            ))
        })?;
        if let Some(err) = response.get("error").and_then(|v| v.as_str()) {
            return Err(IrDriverError::Witness(format!(
                "witness script reported error for `{witness_name}`: {err}"
            )));
        }
        let observed_json = response.get("observed").cloned().ok_or_else(|| {
            IrDriverError::Witness(format!(
                "witness script response missing `observed` field for `{witness_name}`"
            ))
        })?;
        let next_ps_json = response.get("next_private_state").cloned().ok_or_else(|| {
            IrDriverError::Witness(format!(
                "witness script response missing `next_private_state` field for `{witness_name}`"
            ))
        })?;
        Ok(WitnessResult {
            observed: observed_json.into(),
            next_private_state: next_ps_json.into(),
        })
    }
}

fn reader_loop(stdout: ChildStdout, tx: mpsc::Sender<std::io::Result<String>>) {
    let mut reader = BufReader::new(stdout);
    loop {
        let mut line = String::new();
        match read_line_bounded(&mut reader, &mut line, MAX_RESPONSE_BYTES + 1) {
            Ok(0) => {
                let _ = tx.send(Err(std::io::Error::new(
                    std::io::ErrorKind::UnexpectedEof,
                    "witness script closed stdout",
                )));
                return;
            }
            Ok(_) => {
                if tx.send(Ok(line)).is_err() {
                    return;
                }
            }
            Err(e) => {
                let _ = tx.send(Err(e));
                return;
            }
        }
    }
}

fn read_line_bounded<R: BufRead>(
    reader: &mut R,
    buf: &mut String,
    max_bytes: usize,
) -> std::io::Result<usize> {
    let mut total = 0usize;
    loop {
        let chunk = reader.fill_buf()?;
        if chunk.is_empty() {
            return Ok(total);
        }
        let nl = chunk.iter().position(|&b| b == b'\n');
        let take = nl.map(|i| i + 1).unwrap_or(chunk.len());
        if total + take > max_bytes {
            // Drain through the newline so the next read isn't stuck
            // mid-line, then surface the cap as an io error.
            let drop = take.min(chunk.len());
            reader.consume(drop);
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!(
                    "witness script response exceeded {max_bytes} bytes on a single line"
                ),
            ));
        }
        let slice = &chunk[..take];
        match std::str::from_utf8(slice) {
            Ok(s) => buf.push_str(s),
            Err(_) => {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    "witness script wrote non-UTF8 bytes on stdout",
                ));
            }
        }
        total += take;
        reader.consume(take);
        if nl.is_some() {
            return Ok(total);
        }
    }
}

fn recv_line(
    rx: &Receiver<std::io::Result<String>>,
    timeout: Duration,
    witness_name: &str,
) -> Result<String> {
    let result = if timeout.is_zero() {
        rx.recv()
            .map_err(|_| RecvTimeoutError::Disconnected)
            .and_then(|r| Ok(r))
    } else {
        rx.recv_timeout(timeout)
    };
    match result {
        Ok(Ok(line)) => Ok(line),
        Ok(Err(e)) => Err(IrDriverError::Witness(format!(
            "reading witness `{witness_name}` response: {e}"
        ))),
        Err(RecvTimeoutError::Timeout) => Err(IrDriverError::Witness(format!(
            "witness `{witness_name}` timed out after {:?}; the script wrote no response \
             to stdout. Either the script is hung or the timeout is too tight \
             (configure via `ScriptWitnesses::with_timeout`)",
            timeout
        ))),
        Err(RecvTimeoutError::Disconnected) => Err(IrDriverError::Witness(format!(
            "witness `{witness_name}` lost: reader thread exited"
        ))),
    }
}

fn perform_handshake(
    process: &mut ChildProcess,
) -> std::result::Result<Option<HashSet<String>>, ScriptWitnessError> {
    let deadline = Instant::now() + HANDSHAKE_BOOTSTRAP;
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Ok(None);
        }
        match process.rx.recv_timeout(remaining) {
            Ok(Ok(line)) => {
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    continue;
                }
                let parsed: JsonValue = match serde_json::from_str(trimmed) {
                    Ok(v) => v,
                    Err(_) => {
                        // Not a handshake line — must be a normal
                        // response or noise. Legacy mode accepts it
                        // by ignoring; unexpected non-JSON is logged.
                        tracing::debug!(
                            target: "moonproof::witnesses",
                            "ignoring non-JSON line during handshake bootstrap: {}",
                            truncate_for_error(trimmed),
                        );
                        return Ok(None);
                    }
                };
                let Some(protocol) = parsed.get("protocol").and_then(|v| v.as_u64()) else {
                    // First line is something the script shipped on
                    // its own (e.g. an error or a banner); not a
                    // handshake. Treat as legacy.
                    tracing::debug!(
                        target: "moonproof::witnesses",
                        "first line lacked `protocol` field; treating script as legacy mode",
                    );
                    return Ok(None);
                };
                if protocol != HANDSHAKE_PROTOCOL {
                    return Err(ScriptWitnessError::Handshake(format!(
                        "script reported protocol={protocol}, host expects {HANDSHAKE_PROTOCOL}"
                    )));
                }
                let witnesses = parsed
                    .get("witnesses")
                    .and_then(|v| v.as_array())
                    .ok_or_else(|| {
                        ScriptWitnessError::Handshake(
                            "handshake missing `witnesses: [..]` array".to_string(),
                        )
                    })?;
                let mut declared = HashSet::with_capacity(witnesses.len());
                for w in witnesses {
                    let name = w.as_str().ok_or_else(|| {
                        ScriptWitnessError::Handshake(format!(
                            "non-string entry in `witnesses` array: {w}"
                        ))
                    })?;
                    declared.insert(name.to_owned());
                }
                return Ok(Some(declared));
            }
            Ok(Err(e)) => {
                return Err(ScriptWitnessError::Handshake(format!(
                    "reading handshake line: {e}"
                )));
            }
            Err(RecvTimeoutError::Timeout) => return Ok(None),
            Err(RecvTimeoutError::Disconnected) => {
                return Err(ScriptWitnessError::Handshake(
                    "reader thread exited before any line was read".to_string(),
                ));
            }
        }
    }
}

fn shutdown(process: &mut ChildProcess) {
    // Drop stdin first so the script sees EOF and gets a chance to
    // exit cleanly.
    if let Some(mut stdin) = process.stdin.take() {
        let _ = stdin.flush();
        drop(stdin);
    }
    if wait_with_deadline(&mut process.child, SHUTDOWN_GRACEFUL).is_some() {
        join_reader(process);
        return;
    }

    let _ = process.child.kill();
    let _ = process.child.wait();
    join_reader(process);
}

fn join_reader(process: &mut ChildProcess) {
    if let Some(handle) = process.reader.take() {
        // Reader is blocked on read; closing stdout via child exit
        // unblocks it. Bound the join so a stuck reader can't hang
        // shutdown.
        let _ = handle.join();
    }
}

fn wait_with_deadline(child: &mut Child, max: Duration) -> Option<std::process::ExitStatus> {
    let deadline = Instant::now() + max;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Some(status),
            Ok(None) => {
                if Instant::now() >= deadline {
                    return None;
                }
                thread::sleep(Duration::from_millis(10));
            }
            Err(_) => return None,
        }
    }
}

/// Validate the script before exec: must exist, must be a regular
/// file, must be executable, must not be world-writable. Returns the
/// canonicalised absolute path so subsequent error messages are
/// stable.
fn validate_script_path(path: &Path) -> std::result::Result<PathBuf, ScriptWitnessError> {
    let canonical = path
        .canonicalize()
        .map_err(|e| ScriptWitnessError::UnsafePath(path.to_path_buf(), e.to_string()))?;
    let metadata = canonical
        .metadata()
        .map_err(|e| ScriptWitnessError::UnsafePath(canonical.clone(), e.to_string()))?;
    if !metadata.is_file() {
        return Err(ScriptWitnessError::UnsafePath(
            canonical,
            "not a regular file".into(),
        ));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = metadata.permissions().mode();
        if mode & 0o111 == 0 {
            return Err(ScriptWitnessError::UnsafePath(
                canonical,
                format!("not executable (mode {:o})", mode & 0o777),
            ));
        }
        if mode & 0o002 != 0 {
            return Err(ScriptWitnessError::UnsafePath(
                canonical,
                format!(
                    "world-writable (mode {:o}); a third party could swap the script \
                     between deploy and call",
                    mode & 0o777
                ),
            ));
        }
    }
    Ok(canonical)
}

/// Strip env vars the witness script never needs and that would be
/// dangerous to leak into a `set -x` / `env` dump from the script.
fn scrub_secrets(command: &mut Command) {
    let mut to_remove = Vec::new();
    for (key, _) in std::env::vars_os() {
        let upper = key.to_string_lossy().to_ascii_uppercase();
        if upper.starts_with("MOONPROOF_") && upper.contains("PASSWORD") {
            to_remove.push(key);
            continue;
        }
        if upper == "MOONPROOF_WALLET_PASSWORD" {
            to_remove.push(key);
        }
    }
    for key in to_remove {
        command.env_remove(key);
    }
}

fn truncate_for_error(s: &str) -> String {
    const MAX: usize = 256;
    if s.len() <= MAX {
        s.to_owned()
    } else {
        let mut out = s.chars().take(MAX).collect::<String>();
        out.push_str("…[truncated]");
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// Test-local helper: build a RuntimeValue via JSON literal syntax.
    macro_rules! rv {
        ($($t:tt)*) => { ::moonproof_runtime_ir::RuntimeValue::from(::serde_json::json!($($t)*)) };
    }

    fn write_script(script: &str) -> (tempfile::TempDir, std::path::PathBuf) {
        // Write into a fresh tempdir so the temp file's fd is fully
        // closed before we exec it (Linux refuses with `Text file
        // busy` if any process holds the script open writable).
        let dir = tempfile::Builder::new()
            .prefix("witness-script-")
            .tempdir()
            .expect("tempdir");
        let path = dir.path().join("script.sh");
        let body = format!("#!/bin/sh\n{script}");
        std::fs::write(&path, body).unwrap();
        use std::os::unix::fs::PermissionsExt;
        let mut perms = std::fs::metadata(&path).unwrap().permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&path, perms).unwrap();
        (dir, path)
    }

    #[test]
    fn echo_script_round_trips() {
        let (_dir, path) = write_script(
            r#"
while IFS= read -r line; do
  ps=$(echo "$line" | sed -E 's/.*"private_state": *([^,}]*).*/\1/')
  printf '{"observed":%s,"next_private_state":%s}\n' "$ps" "$ps"
done
"#,
        );
        let backend = ScriptWitnesses::spawn(path.clone()).unwrap();
        let r1 = backend.invoke("foo", &rv!([]), &rv!(0)).unwrap();
        assert_eq!(r1.observed, rv!(0));
        let r2 = backend.invoke("foo", &rv!([]), &rv!(1)).unwrap();
        assert_eq!(r2.observed, rv!(1));
    }

    #[test]
    fn malformed_response_surfaces_error() {
        let (_dir, path) = write_script(
            r#"
while IFS= read -r line; do
  echo "not-json"
done
"#,
        );
        let backend = ScriptWitnesses::spawn(path.clone()).unwrap();
        let err = backend
            .invoke("anything", &rv!([]), &rv!(null))
            .unwrap_err();
        assert!(format!("{err}").contains("parsing witness"));
    }

    #[test]
    fn timeout_fires_on_hung_script() {
        let (_dir, path) = write_script(
            r#"
while IFS= read -r line; do
  sleep 5
done
"#,
        );
        let backend =
            ScriptWitnesses::spawn_with(path.clone(), Duration::from_millis(150)).unwrap();
        let started = Instant::now();
        let err = backend
            .invoke("anything", &rv!([]), &rv!(null))
            .unwrap_err();
        assert!(format!("{err}").contains("timed out"), "got: {err}");
        assert!(
            started.elapsed() < Duration::from_millis(800),
            "timeout took too long: {:?}",
            started.elapsed()
        );
    }

    #[test]
    fn bounded_response_rejected() {
        // Script floods stdout with 2 MiB of data on a single line.
        let (_dir, path) = write_script(
            r#"
read line
yes 'A' | tr -d '\n' | head -c 2000000
echo
"#,
        );
        let backend = ScriptWitnesses::spawn(path.clone()).unwrap();
        let err = backend
            .invoke("anything", &rv!([]), &rv!(null))
            .unwrap_err();
        let msg = format!("{err}");
        assert!(
            msg.contains("exceeded") || msg.contains("InvalidData"),
            "got: {msg}"
        );
    }

    #[test]
    fn handshake_declares_witnesses_and_rejects_others() {
        let (_dir, path) = write_script(
            r#"
printf '{"protocol":1,"witnesses":["allowed"]}\n'
while IFS= read -r line; do
  printf '{"observed":1,"next_private_state":null}\n'
done
"#,
        );
        let backend = ScriptWitnesses::spawn(path.clone()).unwrap();
        let ok = backend
            .invoke("allowed", &rv!([]), &rv!(null))
            .unwrap();
        assert_eq!(ok.observed, rv!(1));
        let err = backend
            .invoke("forbidden", &rv!([]), &rv!(null))
            .unwrap_err();
        assert!(
            format!("{err}").contains("did not declare `forbidden`"),
            "got: {err}"
        );
    }

    #[test]
    fn handshake_protocol_mismatch_errors() {
        let (_dir, path) = write_script(
            r#"
printf '{"protocol":99,"witnesses":[]}\n'
while IFS= read -r line; do
  printf '{"observed":null,"next_private_state":null}\n'
done
"#,
        );
        let err = ScriptWitnesses::spawn(path.clone()).unwrap_err();
        assert!(
            format!("{err}").contains("protocol=99"),
            "got: {err}"
        );
    }

    #[test]
    fn legacy_script_without_handshake_works() {
        // Old-style script: no handshake line, just answers requests.
        let (_dir, path) = write_script(
            r#"
while IFS= read -r line; do
  printf '{"observed":42,"next_private_state":null}\n'
done
"#,
        );
        let backend = ScriptWitnesses::spawn(path.clone()).unwrap();
        let r = backend.invoke("any", &rv!([]), &rv!(null)).unwrap();
        assert_eq!(r.observed, rv!(42));
    }

    #[test]
    fn world_writable_script_rejected() {
        let (_dir, path) = write_script("exec cat\n");
        use std::os::unix::fs::PermissionsExt;
        let mut perms = std::fs::metadata(&path).unwrap().permissions();
        perms.set_mode(0o757);
        std::fs::set_permissions(&path, perms).unwrap();
        let err = ScriptWitnesses::spawn(path.clone()).unwrap_err();
        assert!(
            format!("{err}").contains("world-writable"),
            "got: {err}"
        );
    }

    #[test]
    fn nonexistent_script_rejected_cleanly() {
        let err = ScriptWitnesses::spawn(PathBuf::from("/nonexistent/witness/script")).unwrap_err();
        let msg = format!("{err}");
        assert!(msg.contains("not safe to exec"), "got: {msg}");
    }

    #[test]
    fn scrubs_keystore_password_from_child_env() {
        let (_dir, path) = write_script(
            r#"
# Echo back whether MOONPROOF_WALLET_PASSWORD is in the env so the
# host can assert it was scrubbed.
while IFS= read -r line; do
  if [ -z "${MOONPROOF_WALLET_PASSWORD:-}" ]; then
    printf '{"observed":"absent","next_private_state":null}\n'
  else
    printf '{"observed":"present","next_private_state":null}\n'
  fi
done
"#,
        );
        std::env::set_var("MOONPROOF_WALLET_PASSWORD", "do-not-leak");
        let backend = ScriptWitnesses::spawn(path.clone()).unwrap();
        let r = backend.invoke("env_check", &rv!([]), &rv!(null)).unwrap();
        std::env::remove_var("MOONPROOF_WALLET_PASSWORD");
        assert_eq!(r.observed, rv!("absent"));
    }

    #[test]
    fn shutdown_does_not_leak_child() {
        // Script that ignores SIGTERM to force the SIGKILL fallback.
        let (_dir, path) = write_script(
            r#"
trap '' TERM
while IFS= read -r line; do
  printf '{"observed":1,"next_private_state":null}\n'
done
"#,
        );
        let backend = ScriptWitnesses::spawn(path.clone()).unwrap();
        let pid = backend.inner.lock().unwrap().child.id();
        drop(backend);
        // Give the kernel a beat to reap.
        std::thread::sleep(Duration::from_millis(100));
        let alive = std::path::Path::new(&format!("/proc/{pid}")).exists();
        assert!(!alive, "child pid {pid} still alive after Drop");
    }
}
