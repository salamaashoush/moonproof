//! Child-process witness backend speaking JSON-line stdio.
//!
//! Per witness invocation:
//!
//! - stdin (one line): `{ "witness": "<name>", "args": <json>,
//!                       "private_state": <json> }\n`
//! - stdout (one line): `{ "observed": <json>,
//!                          "next_private_state": <json> }\n`
//! - error path: `{ "error": "<message>" }\n` on stdout (exit code is
//!   informational; the protocol is JSON-driven).
//!
//! The child process stays alive across witness calls — spawning per
//! invocation would dominate the runtime cost for any non-trivial
//! interpreter.

use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::Mutex;

use moonproof_runtime::ir::error::{IrDriverError, Result};
use moonproof_runtime::ir::witnesses::{WitnessResult, Witnesses};
use serde_json::Value;

#[derive(Debug, thiserror::Error)]
pub enum ScriptWitnessError {
    #[error("script witness backend at `{0}` did not start: {1}")]
    Spawn(PathBuf, std::io::Error),
    #[error("script witness backend died unexpectedly")]
    Died,
}

/// Witness backend wrapping a long-lived child process.
pub struct ScriptWitnesses {
    inner: Mutex<ChildProcess>,
    path: PathBuf,
}

struct ChildProcess {
    child: Child,
    stdin: Option<ChildStdin>,
    stdout: BufReader<ChildStdout>,
}

impl std::fmt::Debug for ScriptWitnesses {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ScriptWitnesses")
            .field("path", &self.path)
            .finish_non_exhaustive()
    }
}

impl ScriptWitnesses {
    /// Spawn `path` with stdin/stdout captured.  The child runs as
    /// long as `self` is alive.
    pub fn spawn(path: impl Into<PathBuf>) -> std::result::Result<Self, ScriptWitnessError> {
        let path = path.into();
        let mut child = Command::new(&path)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .map_err(|e| ScriptWitnessError::Spawn(path.clone(), e))?;
        let stdin = Some(child.stdin.take().ok_or(ScriptWitnessError::Died)?);
        let stdout = BufReader::new(child.stdout.take().ok_or(ScriptWitnessError::Died)?);
        Ok(Self {
            inner: Mutex::new(ChildProcess {
                child,
                stdin,
                stdout,
            }),
            path,
        })
    }
}

impl Drop for ScriptWitnesses {
    fn drop(&mut self) {
        if let Ok(mut inner) = self.inner.lock() {
            // Drop stdin first so the child sees EOF and exits
            // cleanly; if it doesn't, the kill below catches it.
            if let Some(mut stdin) = inner.stdin.take() {
                let _ = stdin.flush();
                drop(stdin);
            }
            let _ = inner.child.kill();
            let _ = inner.child.wait();
        }
    }
}

impl Witnesses for ScriptWitnesses {
    fn invoke(
        &self,
        witness_name: &str,
        args: &Value,
        private_state: &Value,
    ) -> Result<WitnessResult> {
        let request = serde_json::json!({
            "witness": witness_name,
            "args": args,
            "private_state": private_state,
        });
        let mut inner = self
            .inner
            .lock()
            .map_err(|_| IrDriverError::Witness("script witness backend mutex poisoned".into()))?;

        let mut buf = serde_json::to_vec(&request)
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

        let mut response_line = String::new();
        let n = inner
            .stdout
            .read_line(&mut response_line)
            .map_err(|e| IrDriverError::Witness(format!("reading witness response: {e}")))?;
        if n == 0 {
            return Err(IrDriverError::Witness(
                "witness script closed stdout before responding".into(),
            ));
        }
        let response: Value = serde_json::from_str(response_line.trim()).map_err(|e| {
            IrDriverError::Witness(format!(
                "parsing witness response `{}`: {e}",
                response_line.trim()
            ))
        })?;
        if let Some(err) = response.get("error").and_then(|v| v.as_str()) {
            return Err(IrDriverError::Witness(format!(
                "witness script reported error for `{witness_name}`: {err}"
            )));
        }
        let observed = response.get("observed").cloned().ok_or_else(|| {
            IrDriverError::Witness(format!(
                "witness script response missing `observed` field for `{witness_name}`"
            ))
        })?;
        let next_private_state = response.get("next_private_state").cloned().ok_or_else(|| {
            IrDriverError::Witness(format!(
                "witness script response missing `next_private_state` field for `{witness_name}`"
            ))
        })?;
        Ok(WitnessResult {
            observed,
            next_private_state,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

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
        // Reads JSON-line requests, returns each `private_state` as
        // both `observed` and `next_private_state`.
        let (_dir, path) = write_script(
            r#"
while IFS= read -r line; do
  ps=$(echo "$line" | sed -E 's/.*"private_state": *([^,}]*).*/\1/')
  printf '{"observed":%s,"next_private_state":%s}\n' "$ps" "$ps"
done
"#,
        );
        let backend = ScriptWitnesses::spawn(path.clone()).unwrap();
        let r1 = backend.invoke("foo", &json!([]), &json!(0)).unwrap();
        assert_eq!(r1.observed, json!(0));
        let r2 = backend.invoke("foo", &json!([]), &json!(1)).unwrap();
        assert_eq!(r2.observed, json!(1));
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
            .invoke("anything", &json!([]), &json!(null))
            .unwrap_err();
        assert!(format!("{err}").contains("parsing witness response"));
    }
}
