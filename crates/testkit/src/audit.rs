//! Runtime witness-exposure auditing for simulator runs.
//!
//! Checks every witness value observed during circuit execution (captured
//! directly by the runtime IR interpreter's [`ExecutionTrace`]) against the
//! serialized public transcript bytes produced by the call using
//! [`crate::expect::exposes`]. Mirrors [`crate::Coverage`] for multi-process
//! aggregation and reporting.

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::sync::Mutex;

use moonproof_runtime::ExecutionTrace;
use moonproof_runtime_ir::RuntimeValue;
use serde::{Deserialize, Serialize};

use crate::expect::{exposes, Secret};

/// How the test chain handles witness values appearing in on-chain public data.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PrivacyAuditMode {
    /// Auditing disabled.
    #[default]
    Off,
    /// Record exposure findings on [`crate::CallOutcome::exposure_findings`]
    /// and in [`PrivacyAudit`] without failing the circuit call.
    Report,
    /// Record exposure findings and fail the circuit call loudly whenever a
    /// non-allowlisted witness value appears in the public transcript.
    Fail,
}

impl PrivacyAuditMode {
    /// Returns `true` when auditing is active (`Report` or `Fail`).
    #[must_use]
    pub const fn is_enabled(self) -> bool {
        !matches!(self, Self::Off)
    }

    /// Parse a `MOONPROOF_PRIVACY_AUDIT` environment variable value.
    #[must_use]
    pub fn from_env_str(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "1" | "true" | "yes" | "fail" | "strict" => Self::Fail,
            "report" | "warn" | "audit" => Self::Report,
            _ => Self::Off,
        }
    }

    /// Read the active mode from `MOONPROOF_PRIVACY_AUDIT`.
    #[must_use]
    pub fn from_env() -> Self {
        std::env::var("MOONPROOF_PRIVACY_AUDIT").map_or(Self::Off, |v| Self::from_env_str(&v))
    }

    /// Canonical environment variable string.
    #[must_use]
    pub const fn as_env_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Report => "report",
            Self::Fail => "fail",
        }
    }
}

/// One witness return value whose significant bytes appeared in the call's
/// public on-chain transcript.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExposureFinding {
    pub contract: String,
    pub circuit: String,
    pub witness: String,
    /// Dotted field path within the witness return value (equals `witness`
    /// for primitive witness returns).
    pub field_path: String,
    /// Number of significant (non-trailing-zero) bytes matched.
    pub significant_bytes: usize,
}

/// Aggregated audit findings across one or more circuit calls.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuditReport {
    pub calls_audited: u64,
    pub findings: Vec<ExposureFinding>,
}

/// Thread-safe witness-exposure accumulator shared across a test run (mirrors
/// [`crate::Coverage`]).
#[derive(Debug, Default)]
pub struct PrivacyAudit {
    state: Mutex<AuditReport>,
    allowed: Mutex<BTreeSet<String>>,
}

impl PrivacyAudit {
    /// Create a fresh auditor with no allowlisted paths.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Create an auditor pre-seeded from `MOONPROOF_AUDIT_ALLOW`
    /// (comma-separated allowlist patterns).
    #[must_use]
    pub fn from_env_allowlist() -> Self {
        let audit = Self::new();
        if let Ok(raw) = std::env::var("MOONPROOF_AUDIT_ALLOW") {
            for item in raw.split(',').map(str::trim).filter(|s| !s.is_empty()) {
                audit.allow(item);
            }
        }
        audit
    }

    /// Allowlist an intentionally disclosed witness or field path.
    ///
    /// Patterns match against `witness`, `field_path`, or
    /// `"{contract}.{circuit}::{field_path}"` (with optional `witness:` or
    /// static rule prefixes like `MP001::`).
    pub fn allow(&self, pattern: impl Into<String>) {
        let mut guard = self
            .allowed
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.insert(pattern.into());
    }

    /// Allowlist multiple patterns at once.
    pub fn allow_all<I, S>(&self, patterns: I)
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        let mut guard = self
            .allowed
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        for p in patterns {
            guard.insert(p.into());
        }
    }

    /// Snapshot of currently allowlisted patterns.
    #[must_use]
    pub fn allowed_patterns(&self) -> BTreeSet<String> {
        self.allowed
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// Audit a completed execution trace against `public_data`, record the
    /// findings, and return the findings for this call.
    #[must_use]
    pub fn record_trace(
        &self,
        trace: &ExecutionTrace,
        public_data: &[u8],
    ) -> Vec<ExposureFinding> {
        let allowed = self.allowed_patterns();
        let findings = audit_trace_against_public_data(trace, public_data, &allowed);
        let mut guard = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.calls_audited += 1;
        guard.findings.extend(findings.iter().cloned());
        findings
    }

    /// Current accumulated report.
    #[must_use]
    pub fn report(&self) -> AuditReport {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// Merge another process's [`AuditReport`] into this accumulator.
    pub fn merge(&self, other: &AuditReport) {
        let mut guard = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.calls_audited += other.calls_audited;
        guard.findings.extend(other.findings.iter().cloned());
    }

    /// Write this process's audit report into `dir` as one JSON file per PID.
    ///
    /// # Errors
    ///
    /// Returns an I/O error if `dir` cannot be created or written.
    pub fn write_to(&self, dir: &std::path::Path) -> std::io::Result<()> {
        std::fs::create_dir_all(dir)?;
        let body = serde_json::to_vec(&self.report()).map_err(std::io::Error::other)?;
        std::fs::write(
            dir.join(format!("privacy-audit-{}.json", std::process::id())),
            body,
        )
    }

    /// Read and merge every audit JSON file written under `dir`.
    ///
    /// # Errors
    ///
    /// Returns an I/O error if `dir` or any report file cannot be read/parsed.
    pub fn read_from(dir: &std::path::Path) -> std::io::Result<Self> {
        let merged = Self::default();
        for entry in std::fs::read_dir(dir)? {
            let path = entry?.path();
            if path.extension().and_then(|e| e.to_str()) == Some("json") {
                let report: AuditReport = serde_json::from_slice(&std::fs::read(&path)?)
                    .map_err(std::io::Error::other)?;
                merged.merge(&report);
            }
        }
        Ok(merged)
    }

    /// Render a human-readable summary of audited calls and witness exposures.
    #[must_use]
    pub fn summary(&self) -> String {
        let report = self.report();
        let mut out = String::new();
        let _ = writeln!(
            out,
            "Privacy audit ({} call(s) audited, {} finding(s))",
            report.calls_audited,
            report.findings.len()
        );
        for f in &report.findings {
            let _ = writeln!(
                out,
                "  ! {}.{} witness `{}` ({} significant bytes in public transcript)",
                f.contract, f.circuit, f.field_path, f.significant_bytes
            );
        }
        out
    }
}

/// Inspect every witness observation recorded in `trace` against `public_data`,
/// returning all non-allowlisted exposures.
#[must_use]
pub fn audit_trace_against_public_data(
    trace: &ExecutionTrace,
    public_data: &[u8],
    allowed: &BTreeSet<String>,
) -> Vec<ExposureFinding> {
    let mut findings = Vec::new();
    let mut secrets = Vec::new();
    for (contract, circuit, witness, observed) in trace.witness_observations() {
        secrets.clear();
        collect_witness_secrets(witness, observed, &mut secrets);
        for (field_path, secret, significant_bytes) in &secrets {
            if is_dynamically_allowed(allowed, contract, circuit, witness, field_path) {
                continue;
            }
            if exposes(public_data, secret) == Ok(true) {
                findings.push(ExposureFinding {
                    contract: contract.to_owned(),
                    circuit: circuit.to_owned(),
                    witness: witness.to_owned(),
                    field_path: field_path.clone(),
                    significant_bytes: *significant_bytes,
                });
            }
        }
    }
    findings
}

fn is_dynamically_allowed(
    allowed: &BTreeSet<String>,
    contract: &str,
    circuit: &str,
    witness: &str,
    field_path: &str,
) -> bool {
    if allowed.is_empty() {
        return false;
    }
    let scoped = format!("{contract}.{circuit}::{field_path}");
    let scoped_witness = format!("{contract}.{circuit}::{witness}");
    let scoped_prefixed = format!("{contract}.{circuit}::witness:{field_path}");
    let scoped_witness_prefixed = format!("{contract}.{circuit}::witness:{witness}");
    let bare_prefixed = format!("witness:{witness}");
    let path_prefixed = format!("witness:{field_path}");

    allowed.iter().any(|raw| {
        // Strip optional static rule prefix like `MP001::`.
        let pat = raw
            .split_once("::")
            .and_then(|(head, rest)| {
                head.starts_with("MP")
                    .then_some(rest)
            })
            .unwrap_or(raw.as_str());
        pat == witness
            || pat == field_path
            || pat == bare_prefixed
            || pat == path_prefixed
            || pat == scoped
            || pat == scoped_witness
            || pat == scoped_prefixed
            || pat == scoped_witness_prefixed
    })
}

fn collect_witness_secrets(
    path: &str,
    val: &RuntimeValue,
    out: &mut Vec<(String, Secret, usize)>,
) {
    match val {
        RuntimeValue::Bytes(bytes) => {
            let mut trimmed = bytes.clone();
            while trimmed.last() == Some(&0) {
                trimmed.pop();
            }
            if trimmed.len() >= 4 {
                out.push((path.to_owned(), Secret::Bytes(bytes.clone()), trimmed.len()));
            }
        }
        RuntimeValue::String(text) if text.len() >= 4 => {
            out.push((
                path.to_owned(),
                Secret::Text(text.clone()),
                text.len(),
            ));
        }
        RuntimeValue::Int(n) if *n >= 0 => {
            let u = u128::try_from(*n).unwrap_or(0);
            let mut le = u.to_le_bytes().to_vec();
            while le.last() == Some(&0) {
                le.pop();
            }
            if le.len() >= 4 {
                out.push((path.to_owned(), Secret::Integer(u), le.len()));
            }
        }
        RuntimeValue::Array(items) => {
            for (idx, item) in items.iter().enumerate() {
                collect_witness_secrets(&format!("{path}[{idx}]"), item, out);
            }
        }
        RuntimeValue::Object(map) => {
            // Skip MerkleTreePath objects (`{ leaf, path }`) whose leaves and
            // sibling hashes are public tree nodes rather than raw secrets.
            if map.contains_key("leaf") && map.contains_key("path") {
                return;
            }
            for (k, v) in map {
                collect_witness_secrets(&format!("{path}.{k}"), v, out);
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use moonproof_runtime::TraceEvent;

    #[test]
    fn audit_detects_leaked_witness_and_respects_allowlist() {
        let mut trace = ExecutionTrace::new();
        trace.push(TraceEvent::WitnessCall {
            contract: "vault".into(),
            circuit: "withdraw".into(),
            witness: "secret_key".into(),
            args: RuntimeValue::Null,
            observed: RuntimeValue::Bytes(vec![0x11, 0x22, 0x33, 0x44, 0x55, 0x66]),
            depth: 0,
        });

        let public_data = vec![0x00, 0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0xff];
        let audit = PrivacyAudit::new();
        let findings = audit.record_trace(&trace, &public_data);
        assert_eq!(findings.len(), 1);
        assert_eq!(findings[0].witness, "secret_key");
        assert_eq!(findings[0].significant_bytes, 6);

        audit.allow("vault.withdraw::secret_key");
        let after_allow = audit.record_trace(&trace, &public_data);
        assert_eq!(after_allow, Vec::new());
    }

    #[test]
    fn audit_skips_merkle_tree_paths() {
        let mut trace = ExecutionTrace::new();
        let mut obj = std::collections::BTreeMap::new();
        obj.insert("leaf".into(), RuntimeValue::Bytes(vec![0xaa; 32]));
        obj.insert("path".into(), RuntimeValue::Array(Vec::new()));
        trace.push(TraceEvent::WitnessCall {
            contract: "members".into(),
            circuit: "prove".into(),
            witness: "find_path".into(),
            args: RuntimeValue::Null,
            observed: RuntimeValue::Object(obj),
            depth: 0,
        });
        let findings = audit_trace_against_public_data(&trace, &[0xaa; 32], &BTreeSet::new());
        assert_eq!(findings, Vec::new());
    }

    #[test]
    fn privacy_audit_mode_env_parsing() {
        assert_eq!(PrivacyAuditMode::from_env_str(""), PrivacyAuditMode::Off);
        assert_eq!(PrivacyAuditMode::from_env_str("0"), PrivacyAuditMode::Off);
        assert_eq!(
            PrivacyAuditMode::from_env_str("report"),
            PrivacyAuditMode::Report
        );
        assert_eq!(PrivacyAuditMode::from_env_str("1"), PrivacyAuditMode::Fail);
        assert_eq!(
            PrivacyAuditMode::from_env_str("fail"),
            PrivacyAuditMode::Fail
        );
    }
}
