//! Newline-delimited JSON-RPC 2.0 Model Context Protocol (MCP) stdio server.
//!
//! Supports MCP protocol versions `2025-03-26` and `2024-11-05` with
//! `tools/*`, `resources/*`, `initialize`, `notifications/initialized`, and
//! `ping`. All responses are written strictly as single-line JSON-RPC frames
//! to stdout; logs go exclusively to stderr.

use std::path::{Path, PathBuf};

use anyhow::Result;
use moonproof_lsp::cache::WorkspaceCache;
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

use crate::knowledge::{COMPACT_CHEATSHEET_MD, SKILL_COMPACT_PRIVACY_AUDIT};
use crate::tools::{call_tool, tool_definitions};

const DEFAULT_PROTOCOL_VERSION: &str = "2025-03-26";
const SUPPORTED_VERSIONS: &[&str] = &["2025-03-26", "2024-11-05"];

/// Serve the Moonproof MCP server over stdio until EOF.
///
/// # Errors
///
/// Returns an error if reading from stdin or writing to stdout fails.
pub async fn serve_stdio(workspace_root: Option<PathBuf>) -> Result<()> {
    let root = match workspace_root {
        Some(p) => p,
        None => std::env::current_dir()?,
    };
    let cache = WorkspaceCache::new();
    let stdin = tokio::io::stdin();
    let mut stdout = tokio::io::stdout();
    let mut lines = BufReader::new(stdin).lines();

    while let Some(line) = lines.next_line().await? {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let response = handle_raw_message(trimmed, &root, &cache).await;
        if let Some(resp) = response {
            let mut serialized = serde_json::to_string(&resp)?;
            serialized.push('\n');
            stdout.write_all(serialized.as_bytes()).await?;
            stdout.flush().await?;
        }
    }

    Ok(())
}

/// Process one JSON-RPC 2.0 request or notification. Returns `None` for
/// notifications (messages without an `id`).
pub async fn handle_raw_message(
    raw: &str,
    workspace_root: &Path,
    cache: &WorkspaceCache,
) -> Option<Value> {
    let req: Value = match serde_json::from_str(raw) {
        Ok(v) => v,
        Err(err) => {
            return Some(json_rpc_error(
                &Value::Null,
                -32700,
                &format!("Parse error: {err}"),
            ));
        }
    };

    let id = req.get("id");
    let Some(method) = req.get("method").and_then(Value::as_str) else {
        return id.map(|req_id| json_rpc_error(req_id, -32600, "Invalid Request: missing method"));
    };

    // Notifications have no `id` and must not produce a JSON-RPC response.
    let req_id = id?;

    let params = req.get("params").cloned().unwrap_or_else(|| json!({}));
    let response = match method {
        "initialize" => handle_initialize(req_id, &params),
        "ping" => json_rpc_ok(req_id, &json!({})),
        "tools/list" => json_rpc_ok(req_id, &json!({ "tools": tool_definitions() })),
        "tools/call" => handle_tools_call(req_id, &params, workspace_root, cache).await,
        "resources/list" => json_rpc_ok(req_id, &json!({ "resources": resource_definitions() })),
        "resources/read" => handle_resources_read(req_id, &params, workspace_root),
        other => json_rpc_error(req_id, -32601, &format!("Method not found: {other}")),
    };

    Some(response)
}

fn handle_initialize(id: &Value, params: &Value) -> Value {
    let requested = params
        .get("protocolVersion")
        .and_then(Value::as_str)
        .unwrap_or(DEFAULT_PROTOCOL_VERSION);
    let negotiated = if SUPPORTED_VERSIONS.contains(&requested) {
        requested
    } else {
        DEFAULT_PROTOCOL_VERSION
    };

    json_rpc_ok(
        id,
        &json!({
            "protocolVersion": negotiated,
            "capabilities": {
                "tools": { "listChanged": false },
                "resources": { "subscribe": false, "listChanged": false },
            },
            "serverInfo": {
                "name": "moonproof-mcp",
                "version": env!("CARGO_PKG_VERSION"),
            },
            "instructions": "Use `compact_check` for fast compiler + MP001-MP005 privacy audit + circuit k/rows profiling in one call, `compact_inspect` to read contract/package symbols, `compact_docs` for offline Compact syntax and ADT docs, `compact_test` for in-memory simulation and revert traces, and `compact_fmt_fixup` for deterministic formatting/migration.",
        }),
    )
}

async fn handle_tools_call(
    id: &Value,
    params: &Value,
    workspace_root: &Path,
    cache: &WorkspaceCache,
) -> Value {
    let Some(name) = params.get("name").and_then(Value::as_str) else {
        return json_rpc_error(id, -32602, "Invalid params: missing tool `name`");
    };
    let arguments = params
        .get("arguments")
        .cloned()
        .unwrap_or_else(|| json!({}));

    match call_tool(name, &arguments, workspace_root, cache).await {
        Ok(result) => {
            let text = serde_json::to_string_pretty(&result).unwrap_or_else(|_| result.to_string());
            let is_error = result.get("ok").and_then(Value::as_bool) == Some(false);
            json_rpc_ok(
                id,
                &json!({
                    "content": [{ "type": "text", "text": text }],
                    "isError": is_error,
                }),
            )
        }
        Err(err) => json_rpc_ok(
            id,
            &json!({
                "content": [{ "type": "text", "text": format!("Error: {err:#}") }],
                "isError": true,
            }),
        ),
    }
}

fn resource_definitions() -> Vec<Value> {
    vec![
        json!({
            "uri": "moonproof://compact/cheatsheet",
            "name": "Compact Quick Reference & Pitfalls",
            "description": "Concise modern Compact >= 0.28 syntax, ledger ADT methods, and top LLM pitfall fixes.",
            "mimeType": "text/markdown",
        }),
        json!({
            "uri": "moonproof://compact/privacy-rules",
            "name": "Compact Privacy Audit Rules (MP001-MP005)",
            "description": "Safe zero-knowledge patterns to resolve MP001-MP005 witness leak findings.",
            "mimeType": "text/markdown",
        }),
        json!({
            "uri": "moonproof://project/manifest",
            "name": "Project moonproof.toml",
            "description": "Active workspace `moonproof.toml` configuration.",
            "mimeType": "application/toml",
        }),
        json!({
            "uri": "moonproof://project/profile",
            "name": "Project Circuit Profile (.moonproof-profile)",
            "description": "Cached ZK circuit k/rows/headroom baseline from `.moonproof-profile`.",
            "mimeType": "application/json",
        }),
    ]
}

fn handle_resources_read(id: &Value, params: &Value, workspace_root: &Path) -> Value {
    let Some(uri) = params.get("uri").and_then(Value::as_str) else {
        return json_rpc_error(id, -32602, "Invalid params: missing resource `uri`");
    };

    match uri {
        "moonproof://compact/cheatsheet" => json_rpc_ok(
            id,
            &json!({
                "contents": [{
                    "uri": uri,
                    "mimeType": "text/markdown",
                    "text": COMPACT_CHEATSHEET_MD,
                }]
            }),
        ),
        "moonproof://compact/privacy-rules" => json_rpc_ok(
            id,
            &json!({
                "contents": [{
                    "uri": uri,
                    "mimeType": "text/markdown",
                    "text": SKILL_COMPACT_PRIVACY_AUDIT,
                }]
            }),
        ),
        "moonproof://project/manifest" => {
            let path = workspace_root.join("moonproof.toml");
            match std::fs::read_to_string(&path) {
                Ok(text) => json_rpc_ok(
                    id,
                    &json!({
                        "contents": [{
                            "uri": uri,
                            "mimeType": "application/toml",
                            "text": text,
                        }]
                    }),
                ),
                Err(_) => json_rpc_error(
                    id,
                    -32002,
                    &format!("Resource not found: {}", path.display()),
                ),
            }
        }
        "moonproof://project/profile" => {
            let path = workspace_root.join(".moonproof-profile");
            match std::fs::read_to_string(&path) {
                Ok(text) => json_rpc_ok(
                    id,
                    &json!({
                        "contents": [{
                            "uri": uri,
                            "mimeType": "application/json",
                            "text": text,
                        }]
                    }),
                ),
                Err(_) => json_rpc_error(
                    id,
                    -32002,
                    &format!(
                        "Resource not found: {} (run `moonproof profile`)",
                        path.display()
                    ),
                ),
            }
        }
        other => json_rpc_error(id, -32002, &format!("Unknown resource URI: {other}")),
    }
}

fn json_rpc_ok(id: &Value, result: &Value) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": result,
    })
}

fn json_rpc_error(id: &Value, code: i64, message: &str) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": {
            "code": code,
            "message": message,
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn mcp_protocol_initialize_list_docs_and_inspect() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        std::fs::write(root.join("moonproof.toml"), "[project]\nname = \"demo\"\n").unwrap();
        let contract = root.join("contracts/counter.compact");
        std::fs::create_dir_all(contract.parent().unwrap()).unwrap();
        std::fs::write(
            &contract,
            "\
pragma language_version >= 0.28;
import CompactStandardLibrary;

export ledger round: Counter;
witness secretVal(): Bytes<32>;

export circuit inc(): [] {
  round.increment(1);
}
",
        )
        .unwrap();

        let cache = WorkspaceCache::new();

        // 1. Initialize
        let init = handle_raw_message(
            r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26"}}"#,
            root,
            &cache,
        )
        .await
        .unwrap();
        assert_eq!(init["result"]["protocolVersion"], "2025-03-26");
        assert_eq!(init["result"]["serverInfo"]["name"], "moonproof-mcp");

        // 2. Notification produces no response
        assert!(handle_raw_message(
            r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
            root,
            &cache,
        )
        .await
        .is_none());

        // 3. tools/list returns all 6 tools
        let tools = handle_raw_message(
            r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#,
            root,
            &cache,
        )
        .await
        .unwrap();
        assert_eq!(tools["result"]["tools"].as_array().unwrap().len(), 6);

        // 4. resources/read returns cheatsheet & manifest
        let res = handle_raw_message(
            r#"{"jsonrpc":"2.0","id":3,"method":"resources/read","params":{"uri":"moonproof://compact/cheatsheet"}}"#,
            root,
            &cache,
        )
        .await
        .unwrap();
        assert!(res["result"]["contents"][0]["text"]
            .as_str()
            .unwrap()
            .contains("export ledger"));

        // 5. tools/call compact_inspect extracts symbols
        let inspect = handle_raw_message(
            r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"compact_inspect","arguments":{"path":"contracts/counter.compact"}}}"#,
            root,
            &cache,
        )
        .await
        .unwrap();
        assert_eq!(inspect["result"]["isError"], false);
        let parsed: Value =
            serde_json::from_str(inspect["result"]["content"][0]["text"].as_str().unwrap())
                .unwrap();
        assert!(parsed["symbols"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s["name"] == "inc" && s["exported"] == true));

        // 6. tools/call compact_docs resolves MP001
        let docs = handle_raw_message(
            r#"{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"compact_docs","arguments":{"query":"MP001"}}}"#,
            root,
            &cache,
        )
        .await
        .unwrap();
        assert!(docs["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("persistentCommit"));
    }

    #[tokio::test]
    async fn mcp_compact_check_detects_privacy_leak_and_profiles_circuits() {
        if moonproof_compactc_runner::resolve_compactc().is_none() {
            return;
        }
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let leaky = r"pragma language_version >= 0.28;
import CompactStandardLibrary;
export ledger leaked: Bytes<32>;
witness secretKey(): Bytes<32>;
export circuit leak(): [] {
  leaked = disclose(secretKey());
}
";
        let cache = WorkspaceCache::new();
        let req = json!({
            "jsonrpc": "2.0",
            "id": 10,
            "method": "tools/call",
            "params": {
                "name": "compact_check",
                "arguments": { "source": leaky }
            }
        });
        let resp = handle_raw_message(&req.to_string(), root, &cache)
            .await
            .unwrap();
        let payload: Value =
            serde_json::from_str(resp["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(payload["compiled"], true);
        assert_eq!(
            payload["ok"], false,
            "MP001 high finding should set ok=false"
        );
        assert!(payload["privacy_findings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["rule_id"] == "MP001"));
        assert!(payload["circuits"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["name"] == "leak" && c["k"].as_u64().unwrap_or(0) > 0));
    }
}
