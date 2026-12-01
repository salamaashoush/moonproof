#![forbid(unsafe_code)]

use zed_extension_api::{
    self as zed,
    lsp::{Completion, CompletionKind, Symbol, SymbolKind},
    settings::LspSettings,
    CodeLabel, CodeLabelSpan, LanguageServerId, Result, Worktree,
};

const SERVER_ID: &str = "moonproof-lsp";
const BINARY_NAME: &str = "moonproof";

struct MoonproofExtension;

impl zed::Extension for MoonproofExtension {
    fn new() -> Self {
        Self
    }

    fn language_server_command(
        &mut self,
        language_server_id: &LanguageServerId,
        worktree: &Worktree,
    ) -> Result<zed::Command> {
        let server_name = if language_server_id.as_ref().is_empty() {
            SERVER_ID
        } else {
            language_server_id.as_ref()
        };

        let lsp_settings = LspSettings::for_worktree(server_name, worktree).ok();
        let binary_settings = lsp_settings.as_ref().and_then(|s| s.binary.as_ref());

        let command = if let Some(path) = binary_settings.and_then(|b| b.path.clone()) {
            path
        } else {
            worktree.which(BINARY_NAME).ok_or_else(|| {
                "Could not find `moonproof` on PATH. Install the Moonproof CLI or configure `lsp.moonproof-lsp.binary.path` in Zed settings.".to_owned()
            })?
        };

        let args = binary_settings
            .and_then(|b| b.arguments.clone())
            .unwrap_or_else(|| vec!["lsp".to_owned()]);

        let mut env = worktree.shell_env();
        if let Some(extra_env) = binary_settings.and_then(|b| b.env.as_ref()) {
            for (k, v) in extra_env {
                env.push((k.clone(), v.clone()));
            }
        }

        Ok(zed::Command { command, args, env })
    }

    fn label_for_completion(
        &self,
        _language_server_id: &LanguageServerId,
        completion: Completion,
    ) -> Option<CodeLabel> {
        let name = completion.label;
        let highlight = match completion.kind? {
            CompletionKind::Function | CompletionKind::Constructor => Some("function"),
            CompletionKind::Method => Some("function.method"),
            CompletionKind::Struct
            | CompletionKind::Enum
            | CompletionKind::Class
            | CompletionKind::Module
            | CompletionKind::TypeParameter
            | CompletionKind::Interface => Some("type"),
            CompletionKind::Field | CompletionKind::Property => Some("property"),
            CompletionKind::EnumMember | CompletionKind::Constant => Some("constant"),
            CompletionKind::Variable => Some("variable"),
            CompletionKind::Keyword | CompletionKind::Snippet => Some("keyword"),
            _ => None,
        };

        let mut spans = vec![CodeLabelSpan::literal(
            name.clone(),
            highlight.map(str::to_owned),
        )];

        if let Some(detail) = completion.detail.filter(|d| !d.trim().is_empty()) {
            let trimmed = detail.trim();
            if trimmed != name {
                spans.push(CodeLabelSpan::literal("  ", None));
                spans.push(CodeLabelSpan::literal(
                    trimmed.to_owned(),
                    Some("comment".to_owned()),
                ));
            }
        }

        Some(CodeLabel {
            filter_range: (0..name.len()).into(),
            code: name,
            spans,
        })
    }

    fn label_for_symbol(
        &self,
        _language_server_id: &LanguageServerId,
        symbol: Symbol,
    ) -> Option<CodeLabel> {
        let name = symbol.name;
        let (prefix, name_highlight): (Option<&str>, Option<&str>) = match symbol.kind {
            SymbolKind::Function | SymbolKind::Method => (Some("circuit "), Some("function")),
            SymbolKind::Variable => (Some("ledger "), Some("variable")),
            SymbolKind::Struct => (Some("struct "), Some("type")),
            SymbolKind::Enum => (Some("enum "), Some("type")),
            SymbolKind::Class | SymbolKind::Interface => (Some("contract "), Some("type")),
            SymbolKind::Module | SymbolKind::Namespace | SymbolKind::Package => {
                (Some("module "), Some("type"))
            }
            SymbolKind::TypeParameter => (Some("type "), Some("type")),
            SymbolKind::Constructor => (None, Some("keyword")),
            SymbolKind::Field | SymbolKind::Property => (None, Some("property")),
            SymbolKind::EnumMember | SymbolKind::Constant => (None, Some("constant")),
            _ => (None, None),
        };

        let mut spans = Vec::with_capacity(2);
        let mut filter_start = 0;
        let mut code = String::new();

        if let Some(kw) = prefix {
            spans.push(CodeLabelSpan::literal(
                kw.to_owned(),
                Some("keyword".to_owned()),
            ));
            code.push_str(kw);
            filter_start = kw.len();
        }

        code.push_str(&name);
        spans.push(CodeLabelSpan::literal(
            name.clone(),
            name_highlight.map(str::to_owned),
        ));

        Some(CodeLabel {
            code,
            spans,
            filter_range: (filter_start..filter_start + name.len()).into(),
        })
    }
}

zed::register_extension!(MoonproofExtension);
