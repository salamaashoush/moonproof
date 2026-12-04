//! Pure-Rust Compact Language Server (LSP JSON-RPC 2.0) for browser Web Workers.
//!
//! Speaks standard LSP JSON-RPC strings over `postMessage` (`@barqjs/arc-code`'s
//! `portTransport` + `@barqjs/arc-monaco`'s `monacoLanguageClient`) and
//! integrates live static `MP001`–`MP005` audit findings and ZKIR `k`/rows
//! profiles into diagnostics, hover tooltips, quick-fixes, and `CodeLens`.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Value as JsonValue, json};

#[derive(Debug, Clone)]
struct SymbolDecl {
    name: String,
    kind: u32,
    kind_label: &'static str,
    detail: String,
    line: u32,
    col: u32,
    end_col: u32,
    exported: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ExternalAuditFinding {
    rule: String,
    severity: String,
    circuit: String,
    message: String,
    #[serde(default)]
    remediation: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ExternalCircuitProfile {
    circuit: String,
    k: u8,
    rows: usize,
    utilization_pct: f64,
    near_cliff: bool,
}

/// Stateful in-browser Compact Language Server.
pub struct CompactLanguageServer {
    docs: BTreeMap<String, String>,
    dirty: Vec<String>,
    audit_findings: BTreeMap<String, Vec<ExternalAuditFinding>>,
    circuit_profiles: BTreeMap<String, Vec<ExternalCircuitProfile>>,
    show_code_lens: bool,
    /// The id of the next request this server sends the client.
    next_request: u64,
}

impl Default for CompactLanguageServer {
    fn default() -> Self {
        Self::new()
    }
}

impl CompactLanguageServer {
    #[must_use]
    pub fn new() -> Self {
        Self {
            docs: BTreeMap::new(),
            dirty: Vec::new(),
            audit_findings: BTreeMap::new(),
            circuit_profiles: BTreeMap::new(),
            show_code_lens: true,
            next_request: 0,
        }
    }

    /// Handle one incoming LSP JSON-RPC message and return 0+ outgoing JSON-RPC messages.
    #[expect(
        clippy::too_many_lines,
        reason = "single JSON-RPC method dispatch table"
    )]
    pub fn handle(&mut self, raw: &str) -> Vec<String> {
        let Ok(msg) = serde_json::from_str::<JsonValue>(raw) else {
            return Vec::new();
        };
        let id = msg.get("id").cloned();
        let method = msg
            .get("method")
            .and_then(JsonValue::as_str)
            .unwrap_or_default();
        let params = msg.get("params").cloned().unwrap_or(JsonValue::Null);

        match method {
            "initialize" => {
                if let Some(settings) = params.pointer("/initializationOptions/compact") {
                    self.configure(settings);
                }
                let result = json!({
                    "capabilities": {
                        "textDocumentSync": 1,
                        "hoverProvider": true,
                        "completionProvider": {
                            "triggerCharacters": [".", "<", ":"]
                        },
                        "documentSymbolProvider": true,
                        "definitionProvider": true,
                        "codeLensProvider": { "resolveProvider": false },
                        "codeActionProvider": true,
                        "documentFormattingProvider": true
                    },
                    "serverInfo": {
                        "name": "moonproof-compact-lsp-wasm",
                        "version": env!("CARGO_PKG_VERSION")
                    }
                });
                reply_ok(id, &result)
            }
            "shutdown" => reply_ok(id, &JsonValue::Null),
            // An answer from the client, to a refresh say, has no method.
            "initialized" | "exit" | "" => Vec::new(),
            "workspace/didChangeConfiguration" => {
                let lenses = self.show_code_lens;
                if let Some(settings) = params.pointer("/settings/compact") {
                    self.configure(settings);
                }
                if self.show_code_lens == lenses {
                    return Vec::new();
                }
                self.next_request += 1;
                vec![
                    json!({
                        "jsonrpc": "2.0",
                        "id": self.next_request,
                        "method": "workspace/codeLens/refresh"
                    })
                    .to_string(),
                ]
            }
            "textDocument/didOpen" => {
                if let (Some(uri), Some(text)) = (
                    params
                        .pointer("/textDocument/uri")
                        .and_then(JsonValue::as_str),
                    params
                        .pointer("/textDocument/text")
                        .and_then(JsonValue::as_str),
                ) {
                    self.docs.insert(uri.to_owned(), text.to_owned());
                    return vec![self.publish_diagnostics_msg(uri)];
                }
                Vec::new()
            }
            "textDocument/didChange" => {
                if let Some(uri) = params
                    .pointer("/textDocument/uri")
                    .and_then(JsonValue::as_str)
                    && let Some(text) = params
                        .pointer("/contentChanges/0/text")
                        .and_then(JsonValue::as_str)
                {
                    self.docs.insert(uri.to_owned(), text.to_owned());
                    if !self.dirty.iter().any(|u| u == uri) {
                        self.dirty.push(uri.to_owned());
                    }
                }
                Vec::new()
            }
            "textDocument/didClose" => {
                if let Some(uri) = params
                    .pointer("/textDocument/uri")
                    .and_then(JsonValue::as_str)
                {
                    self.docs.remove(uri);
                    self.dirty.retain(|u| u != uri);
                    return vec![notification(
                        "textDocument/publishDiagnostics",
                        &json!({ "uri": uri, "diagnostics": [] }),
                    )];
                }
                Vec::new()
            }
            // Custom notifications from the playground worker to enrich Monaco diagnostics & CodeLens.
            "moonproof/setAuditFindings" => {
                if let Some(uri) = params.get("uri").and_then(JsonValue::as_str)
                    && let Some(arr) = params.get("findings")
                    && let Ok(findings) =
                        serde_json::from_value::<Vec<ExternalAuditFinding>>(arr.clone())
                {
                    self.audit_findings.insert(uri.to_owned(), findings);
                    if self.docs.contains_key(uri) {
                        return vec![self.publish_diagnostics_msg(uri)];
                    }
                }
                Vec::new()
            }
            "moonproof/setProfiles" => {
                if let Some(uri) = params.get("uri").and_then(JsonValue::as_str)
                    && let Some(arr) = params.get("circuits")
                    && let Ok(profiles) =
                        serde_json::from_value::<Vec<ExternalCircuitProfile>>(arr.clone())
                {
                    self.circuit_profiles.insert(uri.to_owned(), profiles);
                }
                Vec::new()
            }
            "textDocument/hover" => {
                let res = self.hover(&params).unwrap_or(JsonValue::Null);
                reply_ok(id, &res)
            }
            "textDocument/completion" => {
                let res = self.completion(&params);
                reply_ok(id, &res)
            }
            "textDocument/documentSymbol" => {
                let res = self.document_symbols(&params);
                reply_ok(id, &res)
            }
            "textDocument/definition" => {
                let res = self.definition(&params).unwrap_or(JsonValue::Null);
                reply_ok(id, &res)
            }
            "textDocument/codeLens" => {
                let res = self.code_lenses(&params);
                reply_ok(id, &res)
            }
            "textDocument/codeAction" => {
                let res = self.code_actions(&params);
                reply_ok(id, &res)
            }
            "textDocument/formatting" => {
                let res = self.formatting(&params);
                reply_ok(id, &res)
            }
            _ => {
                if id.is_some() {
                    reply_ok(id, &JsonValue::Null)
                } else {
                    Vec::new()
                }
            }
        }
    }

    /// Flush debounced diagnostics for any modified documents.
    pub fn idle(&mut self) -> Vec<String> {
        let uris = std::mem::take(&mut self.dirty);
        uris.into_iter()
            .filter(|u| self.docs.contains_key(u))
            .map(|u| self.publish_diagnostics_msg(&u))
            .collect()
    }

    fn publish_diagnostics_msg(&self, uri: &str) -> String {
        let text = self.docs.get(uri).map_or_default(String::as_str);
        let mut diagnostics = analyze_compact_diagnostics(text);

        if let Some(ext) = self.audit_findings.get(uri) {
            let symbols = scan_symbols(text);
            for finding in ext {
                let line = symbols
                    .iter()
                    .find(|s| s.name == finding.circuit)
                    .map_or(0, |s| s.line);
                let severity = match finding.severity.as_str() {
                    "high" => 1,
                    "medium" => 2,
                    _ => 3,
                };
                let msg = if finding.remediation.is_empty() {
                    format!("[{}] {}", finding.rule, finding.message)
                } else {
                    format!(
                        "[{}] {} — Fix: {}",
                        finding.rule, finding.message, finding.remediation
                    )
                };
                diagnostics.push(json!({
                    "range": {
                        "start": { "line": line, "character": 0 },
                        "end": { "line": line, "character": 80 }
                    },
                    "severity": severity,
                    "code": finding.rule,
                    "source": "moonproof-audit",
                    "message": msg
                }));
            }
        }

        notification(
            "textDocument/publishDiagnostics",
            &json!({
                "uri": uri,
                "diagnostics": diagnostics
            }),
        )
    }

    fn hover(&self, params: &JsonValue) -> Option<JsonValue> {
        let uri = params.pointer("/textDocument/uri")?.as_str()?;
        let line = usize::try_from(params.pointer("/position/line")?.as_u64()?).ok()?;
        let col = usize::try_from(params.pointer("/position/character")?.as_u64()?).ok()?;
        let text = self.docs.get(uri)?;
        let word = word_at(text, line, col)?;

        if let Some(doc) = builtin_hover_doc(&word) {
            return Some(json!({
                "contents": { "kind": "markdown", "value": doc }
            }));
        }

        let symbols = scan_symbols(text);
        if let Some(sym) = symbols.iter().find(|s| s.name == word) {
            let mut md = format!(
                "```compact\n{}\n```\n\nDeclared as `{}` on line {}.",
                sym.detail,
                sym.kind_label,
                sym.line + 1
            );
            if let Some(profs) = self.circuit_profiles.get(uri)
                && let Some(p) = profs.iter().find(|p| p.circuit == sym.name)
            {
                use std::fmt::Write as _;
                let cliff = if p.near_cliff {
                    " **k-cliff warning**"
                } else {
                    ""
                };
                let _ = write!(
                    md,
                    "\n\n**ZKIR Profile:** `k={}` · `{} rows` ({:.1}% utilization){cliff}",
                    p.k, p.rows, p.utilization_pct
                );
            }
            return Some(json!({
                "contents": { "kind": "markdown", "value": md }
            }));
        }

        None
    }

    fn completion(&self, params: &JsonValue) -> JsonValue {
        let uri = params
            .pointer("/textDocument/uri")
            .and_then(JsonValue::as_str)
            .unwrap_or_default();
        let mut items: Vec<JsonValue> = COMPACT_COMPLETIONS
            .iter()
            .map(|(label, kind, detail, doc)| {
                json!({
                    "label": label,
                    "kind": kind,
                    "detail": detail,
                    "documentation": { "kind": "markdown", "value": doc }
                })
            })
            .collect();

        if let Some(text) = self.docs.get(uri) {
            for sym in scan_symbols(text) {
                items.push(json!({
                    "label": sym.name,
                    "kind": match sym.kind_label {
                        "circuit" | "witness" => 3,
                        "ledger" => 5,
                        "struct" => 22,
                        "enum" => 13,
                        _ => 6,
                    },
                    "detail": sym.detail
                }));
            }
        }
        JsonValue::Array(items)
    }

    fn document_symbols(&self, params: &JsonValue) -> JsonValue {
        let Some(uri) = params
            .pointer("/textDocument/uri")
            .and_then(JsonValue::as_str)
        else {
            return json!([]);
        };
        let Some(text) = self.docs.get(uri) else {
            return json!([]);
        };
        let symbols: Vec<JsonValue> = scan_symbols(text)
            .into_iter()
            .map(|s| {
                let range = json!({
                    "start": { "line": s.line, "character": s.col },
                    "end": { "line": s.line, "character": s.end_col }
                });
                json!({
                    "name": s.name,
                    "detail": s.detail,
                    "kind": s.kind,
                    "range": range,
                    "selectionRange": range
                })
            })
            .collect();
        JsonValue::Array(symbols)
    }

    fn definition(&self, params: &JsonValue) -> Option<JsonValue> {
        let uri = params.pointer("/textDocument/uri")?.as_str()?;
        let line = usize::try_from(params.pointer("/position/line")?.as_u64()?).ok()?;
        let col = usize::try_from(params.pointer("/position/character")?.as_u64()?).ok()?;
        let text = self.docs.get(uri)?;
        let word = word_at(text, line, col)?;
        let sym = scan_symbols(text).into_iter().find(|s| s.name == word)?;
        Some(json!({
            "uri": uri,
            "range": {
                "start": { "line": sym.line, "character": sym.col },
                "end": { "line": sym.line, "character": sym.end_col }
            }
        }))
    }

    /// The `compact` settings, from `initialize` or a change of configuration.
    fn configure(&mut self, settings: &JsonValue) {
        if let Some(lens) = settings
            .pointer("/codeLens/run")
            .and_then(JsonValue::as_bool)
        {
            self.show_code_lens = lens;
        }
    }

    fn code_lenses(&self, params: &JsonValue) -> JsonValue {
        if !self.show_code_lens {
            return json!([]);
        }
        let Some(uri) = params
            .pointer("/textDocument/uri")
            .and_then(JsonValue::as_str)
        else {
            return json!([]);
        };
        let Some(text) = self.docs.get(uri) else {
            return json!([]);
        };
        let profiles = self.circuit_profiles.get(uri);
        let mut lenses = Vec::new();
        for sym in scan_symbols(text) {
            if sym.kind_label == "circuit" && sym.exported {
                let range = json!({
                    "start": { "line": sym.line, "character": 0 },
                    "end": { "line": sym.line, "character": 0 }
                });
                lenses.push(json!({
                    "range": range,
                    "command": {
                        "title": format!("▶ Call {}", sym.name),
                        "command": "moonproof.callCircuit",
                        "arguments": [uri, sym.name]
                    }
                }));
                if let Some(p) =
                    profiles.and_then(|list| list.iter().find(|p| p.circuit == sym.name))
                {
                    let cliff = if p.near_cliff { " ⚠ k-cliff" } else { "" };
                    lenses.push(json!({
                        "range": range,
                        "command": {
                            "title": format!("k={} · {} rows ({:.0}%){cliff}", p.k, p.rows, p.utilization_pct),
                            "command": "moonproof.openProfile",
                            "arguments": [uri, sym.name]
                        }
                    }));
                }
            }
        }
        JsonValue::Array(lenses)
    }

    fn code_actions(&self, params: &JsonValue) -> JsonValue {
        let Some(uri) = params
            .pointer("/textDocument/uri")
            .and_then(JsonValue::as_str)
        else {
            return json!([]);
        };
        let Some(text) = self.docs.get(uri) else {
            return json!([]);
        };
        let mut actions = Vec::new();
        if !text.contains("pragma language_version") {
            actions.push(json!({
                "title": "Add pragma language_version >= 0.21;",
                "kind": "quickfix",
                "edit": {
                    "changes": {
                        uri: [{
                            "range": {
                                "start": { "line": 0, "character": 0 },
                                "end": { "line": 0, "character": 0 }
                            },
                            "newText": "pragma language_version >= 0.21;\nimport CompactStandardLibrary;\n\n"
                        }]
                    }
                }
            }));
        }
        JsonValue::Array(actions)
    }

    fn formatting(&self, params: &JsonValue) -> JsonValue {
        let Some(uri) = params
            .pointer("/textDocument/uri")
            .and_then(JsonValue::as_str)
        else {
            return json!([]);
        };
        let Some(text) = self.docs.get(uri) else {
            return json!([]);
        };
        let formatted = format_compact_source(text);
        if formatted == *text {
            return json!([]);
        }
        let line_count = u32::try_from(text.lines().count()).unwrap_or(0);
        json!([{
            "range": {
                "start": { "line": 0, "character": 0 },
                "end": { "line": line_count + 1, "character": 0 }
            },
            "newText": formatted
        }])
    }
}

/// Format Compact source with clean 2-space brace indentation.
#[must_use]
pub fn format_compact_source(src: &str) -> String {
    let mut out = String::with_capacity(src.len() + 32);
    let mut indent: usize = 0;
    for raw_line in src.lines() {
        let line = raw_line.trim();
        if line.is_empty() {
            out.push('\n');
            continue;
        }
        let leading_close = line.starts_with('}') || line.starts_with(')');
        if leading_close {
            indent = indent.saturating_sub(1);
        }
        for _ in 0..indent {
            out.push_str("  ");
        }
        out.push_str(line);
        out.push('\n');

        let opens = line.chars().filter(|&c| c == '{').count();
        let closes = line.chars().filter(|&c| c == '}').count();
        let effective_closes = if leading_close && line.starts_with('}') {
            closes.saturating_sub(1)
        } else {
            closes
        };
        indent = indent
            .saturating_add(opens)
            .saturating_sub(effective_closes);
    }
    out
}

fn scan_symbols(src: &str) -> Vec<SymbolDecl> {
    let mut out = Vec::new();
    for (idx, raw) in src.lines().enumerate() {
        let line_no = u32::try_from(idx).unwrap_or(0);
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed.starts_with("//") || trimmed.starts_with("/*") {
            continue;
        }
        let exported = trimmed.starts_with("export ");
        let body = trimmed.strip_prefix("export ").unwrap_or(trimmed).trim();
        let body = body.strip_prefix("pure ").unwrap_or(body).trim();
        let body = body.strip_prefix("sealed ").unwrap_or(body).trim();

        let (kind_label, lsp_kind, rest) = if let Some(r) = body.strip_prefix("circuit ") {
            ("circuit", 12u32, r)
        } else if let Some(r) = body.strip_prefix("witness ") {
            ("witness", 12u32, r)
        } else if let Some(r) = body.strip_prefix("ledger ") {
            if r.trim_start().starts_with('{') {
                continue;
            }
            ("ledger", 8u32, r)
        } else if let Some(r) = body.strip_prefix("struct ") {
            ("struct", 23u32, r)
        } else if let Some(r) = body.strip_prefix("enum ") {
            ("enum", 10u32, r)
        } else if body.starts_with("constructor(") || body.starts_with("constructor ") {
            out.push(SymbolDecl {
                name: "constructor".to_owned(),
                kind: 9,
                kind_label: "constructor",
                detail: trimmed.trim_end_matches('{').trim().to_owned(),
                line: line_no,
                col: 0,
                end_col: 11,
                exported: true,
            });
            continue;
        } else {
            continue;
        };

        let name: String = rest
            .trim_start()
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
            .collect();
        if name.is_empty() {
            continue;
        }
        let col = u32::try_from(raw.find(&name).unwrap_or(0)).unwrap_or(0);
        let end_col = col + u32::try_from(name.len()).unwrap_or(0);
        out.push(SymbolDecl {
            name,
            kind: lsp_kind,
            kind_label,
            detail: trimmed.trim_end_matches('{').trim().to_owned(),
            line: line_no,
            col,
            end_col,
            exported,
        });
    }
    out
}

fn analyze_compact_diagnostics(src: &str) -> Vec<JsonValue> {
    let mut diags = Vec::new();
    let mut brace_depth: i32 = 0;
    let mut witnesses: Vec<String> = Vec::new();

    for sym in scan_symbols(src) {
        if sym.kind_label == "witness" {
            witnesses.push(sym.name);
        }
    }

    if !src.trim().is_empty() && !src.contains("pragma language_version") {
        diags.push(json!({
            "range": { "start": { "line": 0, "character": 0 }, "end": { "line": 0, "character": 1 } },
            "severity": 3,
            "code": "COMPACT001",
            "source": "compact-lsp",
            "message": "Missing `pragma language_version >= 0.21;` header."
        }));
    }

    for (idx, line) in src.lines().enumerate() {
        let line_no = u32::try_from(idx).unwrap_or(0);
        let code = line.split("//").next().unwrap_or(line);
        for ch in code.chars() {
            match ch {
                '{' => brace_depth += 1,
                '}' => {
                    brace_depth -= 1;
                    if brace_depth < 0 {
                        diags.push(json!({
                            "range": { "start": { "line": line_no, "character": 0 }, "end": { "line": line_no, "character": line.len() } },
                            "severity": 1,
                            "code": "SYNTAX",
                            "source": "compact-lsp",
                            "message": "Unexpected closing brace `}`."
                        }));
                        brace_depth = 0;
                    }
                }
                _ => {}
            }
        }

        if code.contains("ledger {") {
            diags.push(json!({
                "range": { "start": { "line": line_no, "character": 0 }, "end": { "line": line_no, "character": line.len() } },
                "severity": 2,
                "code": "COMPACT-LEGACY",
                "source": "compact-lsp",
                "message": "Legacy `ledger { ... }` block syntax is deprecated in Compact >= 0.21; use individual `export ledger name: Type;` declarations."
            }));
        }

        if code.contains("persistentCommit(") && code.contains("default<") {
            diags.push(json!({
                "range": { "start": { "line": line_no, "character": 0 }, "end": { "line": line_no, "character": line.len() } },
                "severity": 1,
                "code": "MP004",
                "source": "moonproof-audit",
                "message": "[MP004] Weak commitment randomness: `persistentCommit` called with a `default<...>` opening instead of a secret witness salt."
            }));
        }

        for w in &witnesses {
            let direct_call = format!("disclose({w}(");
            if code.contains(&direct_call)
                && !code.contains("persistentHash")
                && !code.contains("persistentCommit")
            {
                diags.push(json!({
                    "range": { "start": { "line": line_no, "character": 0 }, "end": { "line": line_no, "character": line.len() } },
                    "severity": 1,
                    "code": "MP001",
                    "source": "moonproof-audit",
                    "message": format!("[MP001] Direct witness disclosure: `disclose({w}(...))` publishes raw secret witness data. Wrap in `persistentHash(...)` or `persistentCommit(...)` first.")
                }));
            }
        }
    }

    if brace_depth > 0 {
        let last = u32::try_from(src.lines().count().saturating_sub(1)).unwrap_or(0);
        diags.push(json!({
            "range": { "start": { "line": last, "character": 0 }, "end": { "line": last, "character": 1 } },
            "severity": 1,
            "code": "SYNTAX",
            "source": "compact-lsp",
            "message": format!("Unclosed `{{` ({brace_depth} missing closing brace(s)).")
        }));
    }

    diags
}

fn word_at(text: &str, line: usize, col: usize) -> Option<String> {
    let raw = text.lines().nth(line)?;
    let bytes = raw.as_bytes();
    if bytes.is_empty() {
        return None;
    }
    let idx = col.min(bytes.len().saturating_sub(1));
    let is_ident = |b: u8| b.is_ascii_alphanumeric() || b == b'_';
    let mut start = idx;
    while start > 0 && is_ident(bytes[start - 1]) {
        start -= 1;
    }
    let mut end = idx;
    while end < bytes.len() && is_ident(bytes[end]) {
        end += 1;
    }
    if start >= end {
        return None;
    }
    Some(raw[start..end].to_owned())
}

fn builtin_hover_doc(word: &str) -> Option<&'static str> {
    match word {
        "disclose" => Some(
            "```compact\ndisclose<T>(value: T): T\n```\nExplicitly marks a witness-derived value as safe to publish to public ledger state or circuit outputs. Always sanitize secrets with `persistentHash` or `persistentCommit` before disclosing (`MP001`/`MP002`).",
        ),
        "persistentHash" => Some(
            "```compact\npersistentHash<T>(value: T): Bytes<32>\n```\nCollision-resistant SHA-256 hash suitable for persistent on-chain commitments and nullifiers. Recognized by Moonproof's privacy auditor as a one-way sanitizer.",
        ),
        "persistentCommit" => Some(
            "```compact\npersistentCommit<T>(value: T, rand: Bytes<32>): Bytes<32>\n```\nHiding cryptographic commitment binding `value` with a secret 32-byte opening `rand`. Never pass `default<Bytes<32>>` as `rand` (`MP004`).",
        ),
        "transientHash" => Some(
            "```compact\ntransientHash<T>(value: T): Field\n```\nPoseidon/ZK-friendly hash producing a native `Field` element for in-circuit Merkle trees and transient commitments.",
        ),
        "transientCommit" => Some(
            "```compact\ntransientCommit<T>(value: T, rand: Field): Field\n```\nZK-friendly hiding commitment producing a native `Field`.",
        ),
        "ownPublicKey" => Some(
            "```compact\nownPublicKey(): ZswapCoinPublicKey\n```\nReturns the 32-byte ZSwap coin public key of the caller invoking this circuit.",
        ),
        "Counter" => Some(
            "```compact\nexport ledger round: Counter;\n```\nOn-chain monotonic 64-bit counter ADT. Supports `.increment(n)`, `.decrement(n)`, `.read()`, `.lessThan(n)`, and `.resetToDefault()`.",
        ),
        "Map" => Some(
            "```compact\nexport ledger balances: Map<K, V>;\n```\nOn-chain key-value ledger ADT. Supports `.insert(k, v)`, `.lookup(k)`, `.member(k)`, `.remove(k)`, `.size()`, `.isEmpty()`.",
        ),
        "Set" => Some(
            "```compact\nexport ledger members: Set<T>;\n```\nOn-chain set ledger ADT. Supports `.insert(v)`, `.member(v)`, `.remove(v)`, `.size()`, `.isEmpty()`.",
        ),
        "List" => Some(
            "```compact\nexport ledger items: List<T>;\n```\nOn-chain appendable list ledger ADT. Supports `.pushFront(v)`, `.popFront()`, `.head()`, `.length()`, `.isEmpty()`.",
        ),
        "MerkleTree" => Some(
            "```compact\nexport ledger tree: MerkleTree<N, T>;\n```\nFixed-depth on-chain Merkle tree (`N` ∈ 2..32). Supports `.insert(leaf)`, `.insertHash(hash)`, `.checkRoot(root)`, `.isFull()`.",
        ),
        "HistoricMerkleTree" => Some(
            "```compact\nexport ledger tree: HistoricMerkleTree<N, T>;\n```\nMerkle tree that retains historical roots so proofs generated against recent states remain valid (`checkRoot(root)`).",
        ),
        "blockTimeLt" | "blockTimeLte" | "blockTimeGt" | "blockTimeGte" => Some(
            "```compact\nblockTimeGte(time: Uint<64>): Boolean\n```\nCompares the current block timestamp (Unix seconds) against `time`. Testable in the Moonproof Playground via **Time Travel / Warp**.",
        ),
        "mintShieldedToken" => Some(
            "```compact\nmintShieldedToken(domainSep: Bytes<32>, value: Uint<64>, nonce: Bytes<32>, recipient: Either<ZswapCoinPublicKey, ContractAddress>): ShieldedCoinInfo\n```\nMints a new shielded ZSwap token directly inside a Compact circuit.",
        ),
        "assert" => Some(
            "```compact\nassert(condition: Boolean, message: \"...\");\n```\nEnforces an in-circuit ZK constraint. Reverts the transaction if `condition` is false. Tracked by Moonproof's pass+revert IR coverage.",
        ),
        "witness" => Some(
            "```compact\nwitness mySecret(): Bytes<32>;\n```\nDeclares private off-chain data supplied by the prover. Never flows directly into public state without sanitization (`MP001`–`MP005`).",
        ),
        "circuit" => Some(
            "```compact\nexport circuit myEntry(arg: Uint<64>): [] { ... }\n```\nDeclares a zero-knowledge circuit compiled to ZKIR and executable in the Moonproof simulator.",
        ),
        "ledger" => Some(
            "```compact\nexport ledger state: Counter;\n```\nDeclares public on-chain contract state stored in Midnight's authenticated ledger.",
        ),
        _ => None,
    }
}

const COMPACT_COMPLETIONS: &[(&str, u32, &str, &str)] = &[
    (
        "pragma",
        14,
        "pragma language_version >= 0.21;",
        "Compact language version pragma.",
    ),
    (
        "import",
        14,
        "import CompactStandardLibrary;",
        "Import standard library or Compact package.",
    ),
    (
        "export",
        14,
        "export circuit / ledger / struct",
        "Export a public circuit, ledger field, or type.",
    ),
    (
        "circuit",
        14,
        "circuit name(args): Ret { ... }",
        "Declare a ZK circuit.",
    ),
    (
        "witness",
        14,
        "witness name(): T;",
        "Declare a private off-chain witness.",
    ),
    (
        "ledger",
        14,
        "export ledger name: ADT;",
        "Declare an on-chain ledger state field.",
    ),
    (
        "constructor",
        14,
        "constructor(args) { ... }",
        "Contract deployment initializer.",
    ),
    (
        "disclose",
        3,
        "disclose(expr)",
        "Mark witness-derived value as intentionally public.",
    ),
    (
        "assert",
        3,
        "assert(cond, \"msg\")",
        "Enforce a ZK circuit constraint.",
    ),
    (
        "persistentHash",
        3,
        "persistentHash<T>(val): Bytes<32>",
        "SHA-256 one-way sanitizer.",
    ),
    (
        "persistentCommit",
        3,
        "persistentCommit<T>(val, rand): Bytes<32>",
        "Hiding cryptographic commitment.",
    ),
    (
        "transientHash",
        3,
        "transientHash<T>(val): Field",
        "ZK-friendly Field hash.",
    ),
    (
        "transientCommit",
        3,
        "transientCommit<T>(val, rand): Field",
        "ZK-friendly Field commitment.",
    ),
    (
        "ownPublicKey",
        3,
        "ownPublicKey(): ZswapCoinPublicKey",
        "Caller coin public key.",
    ),
    (
        "blockTimeGte",
        3,
        "blockTimeGte(ts): Boolean",
        "Check block timestamp >= ts.",
    ),
    (
        "blockTimeLt",
        3,
        "blockTimeLt(ts): Boolean",
        "Check block timestamp < ts.",
    ),
    (
        "mintShieldedToken",
        3,
        "mintShieldedToken(...)",
        "Mint shielded ZSwap token.",
    ),
    (
        "Counter",
        7,
        "Ledger ADT",
        "On-chain 64-bit monotonic counter.",
    ),
    ("Map", 7, "Map<K, V>", "On-chain key-value map."),
    ("Set", 7, "Set<T>", "On-chain set."),
    ("List", 7, "List<T>", "On-chain list."),
    (
        "MerkleTree",
        7,
        "MerkleTree<N, T>",
        "Fixed-depth Merkle tree.",
    ),
    (
        "HistoricMerkleTree",
        7,
        "HistoricMerkleTree<N, T>",
        "Merkle tree with historical root checks.",
    ),
    ("Uint", 7, "Uint<64>", "Bounded unsigned integer."),
    ("Bytes", 7, "Bytes<32>", "Fixed-length byte array."),
    (
        "Field",
        7,
        "Field",
        "Native BLS12-381 scalar field element.",
    ),
    ("Boolean", 7, "Boolean", "Boolean primitive."),
    ("Opaque", 7, "Opaque<\"string\">", "Opaque off-chain value."),
    (
        "ZswapCoinPublicKey",
        7,
        "ZswapCoinPublicKey",
        "32-byte Midnight ZSwap coin public key.",
    ),
    (
        "ContractAddress",
        7,
        "ContractAddress",
        "32-byte Midnight contract address.",
    ),
];

fn reply_ok(id: Option<JsonValue>, result: &JsonValue) -> Vec<String> {
    let Some(id) = id else {
        return Vec::new();
    };
    vec![
        json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": result
        })
        .to_string(),
    ]
}

fn notification(method: &str, params: &JsonValue) -> String {
    json!({
        "jsonrpc": "2.0",
        "method": method,
        "params": params
    })
    .to_string()
}

/// Summary struct exported for editor integration tests.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiagnosticCount {
    pub errors: usize,
    pub warnings: usize,
}
