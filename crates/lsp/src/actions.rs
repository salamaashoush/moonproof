//! Code Actions & Quick Fixes (`textDocument/codeAction`):
//! - Compiler disclosure error → wrap expression in `persistentHash(...)` or `disclose(...)`
//! - Privacy audit `MP001`–`MP005` → allow finding in `moonproof.toml` `[audit] allow`
//! - Missing `pragma language_version >= 0.28;` / `import CompactStandardLibrary;`

use std::collections::HashMap;
use std::path::Path;

use tower_lsp_server::ls_types::{
    CodeAction, CodeActionKind, CodeActionOrCommand, Diagnostic, NumberOrString, Position, Range,
    TextEdit, Uri, WorkspaceEdit,
};

use crate::analysis::discover_project;
use crate::line_index::LineIndex;

/// Compute contextual Quick Fixes for diagnostics and document state in `uri`.
#[must_use]
pub fn compute_code_actions(
    uri: &Uri,
    source_path: Option<&Path>,
    text: &str,
    index: &LineIndex,
    diagnostics: &[Diagnostic],
) -> Vec<CodeActionOrCommand> {
    let mut actions = Vec::new();

    // 1. Quick fixes driven by compiler & privacy-audit diagnostics.
    for diag in diagnostics {
        if diag.source.as_deref() == Some("compactc")
            && diag
                .message
                .contains("potential witness-value disclosure must be declared")
        {
            if let Some(expr_text) = slice_range(text, index, diag.range) {
                let expr = expr_text.trim();
                if !expr.is_empty() && !expr.starts_with("disclose(") {
                    actions.push(make_replace_action(
                        uri,
                        "Wrap in persistentHash(...) (privacy-safe)",
                        CodeActionKind::QUICKFIX,
                        diag.range,
                        format!("disclose(persistentHash({expr}))"),
                        Some(diag.clone()),
                        true,
                    ));
                    actions.push(make_replace_action(
                        uri,
                        "Wrap in disclose(...) (explicit public disclosure)",
                        CodeActionKind::QUICKFIX,
                        diag.range,
                        format!("disclose({expr})"),
                        Some(diag.clone()),
                        false,
                    ));
                }
            }
        }

        if diag.source.as_deref() == Some("moonproof-audit") {
            if let Some(NumberOrString::String(rule_id)) = &diag.code {
                if let Some(allow_key) = diag
                    .data
                    .as_ref()
                    .and_then(|d| d.get("allow_key"))
                    .and_then(|v| v.as_str())
                {
                    if let Some(path) = source_path {
                        if let Some(edit) = build_allow_in_manifest_edit(path, allow_key) {
                            actions.push(CodeActionOrCommand::CodeAction(CodeAction {
                                title: format!("Allow {rule_id} (`{allow_key}`) in moonproof.toml"),
                                kind: Some(CodeActionKind::QUICKFIX),
                                diagnostics: Some(vec![diag.clone()]),
                                edit: Some(edit),
                                is_preferred: Some(false),
                                ..CodeAction::default()
                            }));
                        }
                    }
                }
            }
        }
    }

    // 2. Document-level boilerplate quick fixes (missing pragma / stdlib import).
    if !text.contains("pragma language_version") {
        actions.push(make_replace_action(
            uri,
            "Insert `pragma language_version >= 0.28;`",
            CodeActionKind::QUICKFIX,
            Range::new(Position::new(0, 0), Position::new(0, 0)),
            "pragma language_version >= 0.28;\n\n".to_owned(),
            None,
            false,
        ));
    }
    if !text.contains("import CompactStandardLibrary;") {
        let insert_line = text
            .lines()
            .position(|l| l.trim_start().starts_with("pragma "))
            .map_or(0, |idx| u32::try_from(idx + 1).unwrap_or(0));
        let pos = Position::new(insert_line, 0);
        actions.push(make_replace_action(
            uri,
            "Insert `import CompactStandardLibrary;`",
            CodeActionKind::QUICKFIX,
            Range::new(pos, pos),
            "import CompactStandardLibrary;\n".to_owned(),
            None,
            false,
        ));
    }

    actions
}

fn make_replace_action(
    uri: &Uri,
    title: &str,
    kind: CodeActionKind,
    range: Range,
    new_text: String,
    diagnostic: Option<Diagnostic>,
    preferred: bool,
) -> CodeActionOrCommand {
    let mut changes = HashMap::new();
    changes.insert(uri.clone(), vec![TextEdit { range, new_text }]);
    CodeActionOrCommand::CodeAction(CodeAction {
        title: title.to_owned(),
        kind: Some(kind),
        diagnostics: diagnostic.map(|d| vec![d]),
        edit: Some(WorkspaceEdit {
            changes: Some(changes),
            ..WorkspaceEdit::default()
        }),
        is_preferred: Some(preferred),
        ..CodeAction::default()
    })
}

fn slice_range<'a>(text: &'a str, index: &LineIndex, range: Range) -> Option<&'a str> {
    let start = index.offset(text, range.start)?;
    let end = index.offset(text, range.end)?;
    if end > start {
        text.get(start..end)
    } else {
        None
    }
}

fn build_allow_in_manifest_edit(source_path: &Path, allow_key: &str) -> Option<WorkspaceEdit> {
    let project = discover_project(source_path);
    let manifest_path = project.root?.join("moonproof.toml");
    let raw = std::fs::read_to_string(&manifest_path).ok()?;
    if raw.contains(allow_key) {
        return None;
    }
    let manifest_uri = Uri::from_file_path(&manifest_path)?;
    let idx = LineIndex::new(&raw);

    // If `[audit]` with `allow = [...]` exists, insert inside the array; otherwise append `[audit]`.
    let edit = if let Some(audit_pos) = raw.find("[audit]") {
        let tail = &raw[audit_pos..];
        if let Some(allow_rel) = tail.find("allow") {
            let after_allow = &tail[allow_rel..];
            if let Some(bracket_rel) = after_allow.find('[') {
                let insert_byte = audit_pos + allow_rel + bracket_rel + 1;
                let pos = idx.position(&raw, insert_byte);
                TextEdit {
                    range: Range::new(pos, pos),
                    new_text: format!("\n  \"{allow_key}\","),
                }
            } else {
                append_audit_section(&raw, &idx, allow_key)
            }
        } else {
            let line_end = tail.find('\n').map_or(raw.len(), |n| audit_pos + n + 1);
            let pos = idx.position(&raw, line_end);
            TextEdit {
                range: Range::new(pos, pos),
                new_text: format!("allow = [\n  \"{allow_key}\",\n]\n"),
            }
        }
    } else {
        append_audit_section(&raw, &idx, allow_key)
    };

    let mut changes = HashMap::new();
    changes.insert(manifest_uri, vec![edit]);
    Some(WorkspaceEdit {
        changes: Some(changes),
        ..WorkspaceEdit::default()
    })
}

fn append_audit_section(raw: &str, idx: &LineIndex, allow_key: &str) -> TextEdit {
    let end = idx.position(raw, raw.len());
    let prefix = if raw.ends_with('\n') { "\n" } else { "\n\n" };
    TextEdit {
        range: Range::new(end, end),
        new_text: format!("{prefix}[audit]\nallow = [\n  \"{allow_key}\",\n]\n"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tower_lsp_server::ls_types::DiagnosticSeverity;

    #[test]
    fn generates_disclosure_and_allowlist_quick_fixes() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        std::fs::write(
            root.join("moonproof.toml"),
            "[project]\nname = \"demo\"\n\n[audit]\nfail_on = \"high\"\n",
        )
        .unwrap();
        let contract = root.join("contracts/vault.compact");
        std::fs::create_dir_all(contract.parent().unwrap()).unwrap();
        let text = "export circuit leak(): Field {\n  return secret();\n}\n";
        std::fs::write(&contract, text).unwrap();
        let uri = Uri::from_file_path(&contract).unwrap();
        let idx = LineIndex::new(text);

        let diags = vec![
            Diagnostic {
                range: Range::new(Position::new(1, 9), Position::new(1, 17)),
                severity: Some(DiagnosticSeverity::ERROR),
                source: Some("compactc".into()),
                message: "potential witness-value disclosure must be declared".into(),
                ..Diagnostic::default()
            },
            Diagnostic {
                range: Range::new(Position::new(0, 15), Position::new(0, 19)),
                severity: Some(DiagnosticSeverity::INFORMATION),
                code: Some(NumberOrString::String("MP005".into())),
                source: Some("moonproof-audit".into()),
                message: "unconstrained witness".into(),
                data: Some(serde_json::json!({ "allow_key": "MP005:vault.leak:secret" })),
                ..Diagnostic::default()
            },
        ];

        let actions = compute_code_actions(&uri, Some(&contract), text, &idx, &diags);
        let titles: Vec<String> = actions
            .iter()
            .filter_map(|a| match a {
                CodeActionOrCommand::CodeAction(ca) => Some(ca.title.clone()),
                CodeActionOrCommand::Command(_) => None,
            })
            .collect();
        assert!(
            titles.iter().any(|t| t.contains("persistentHash")),
            "{titles:?}"
        );
        assert!(titles.iter().any(|t| t.contains("disclose")), "{titles:?}");
        assert!(
            titles.iter().any(|t| t.contains("MP005:vault.leak:secret")),
            "{titles:?}"
        );
        assert!(titles.iter().any(|t| t.contains("pragma")), "{titles:?}");
    }
}
