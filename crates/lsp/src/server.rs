//! `tower-lsp-server` stdio implementation for `moonproof lsp`.

use std::fmt::Write as _;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use dashmap::DashMap;
use moonproof_compactc_runner::{format_text, FormatOptions};
use tokio::task::JoinHandle;
use tower_lsp_server::jsonrpc::Result as LspResult;
use tower_lsp_server::ls_types::{
    CodeLens, CodeLensOptions, CodeLensParams, Command, CompletionItem, CompletionItemKind,
    CompletionOptions, CompletionParams, CompletionResponse, DidChangeTextDocumentParams,
    DidCloseTextDocumentParams, DidOpenTextDocumentParams, DidSaveTextDocumentParams,
    DocumentFormattingParams, DocumentSymbol, DocumentSymbolParams, DocumentSymbolResponse,
    FoldingRange, FoldingRangeParams, FoldingRangeProviderCapability, GotoDefinitionParams,
    GotoDefinitionResponse, Hover, HoverContents, HoverParams, HoverProviderCapability,
    InitializeParams, InitializeResult, InitializedParams, Location, MarkupContent, MarkupKind,
    MessageType, OneOf, Position, Range, ServerCapabilities, ServerInfo, TextDocumentSyncCapability,
    TextDocumentSyncKind, TextEdit, Uri,
};
use tower_lsp_server::{Client, LanguageServer, LspService, Server};

use crate::analysis::{
    analyze_document, list_package_imports, load_circuit_profile_hints, resolve_import_path,
};
use crate::syntax::{
    builtin_hover, extract_folding_ranges, extract_imports, extract_symbols,
    import_string_at_position, parse_compact, word_at_position, CompactSymbol, CompactSymbolKind,
    COMPACT_KEYWORDS,
};

const DEBOUNCE_MS: u64 = 250;

#[derive(Debug, Clone)]
struct DocumentState {
    text: String,
    symbols: Vec<CompactSymbol>,
    folds: Vec<FoldingRange>,
    imports: Vec<crate::syntax::CompactImport>,
}

impl DocumentState {
    fn from_text(text: String) -> Self {
        let (symbols, folds, imports) = if let Some(tree) = parse_compact(&text) {
            (
                extract_symbols(&text, &tree),
                extract_folding_ranges(&tree),
                extract_imports(&text, &tree),
            )
        } else {
            (Vec::new(), Vec::new(), Vec::new())
        };
        Self {
            text,
            symbols,
            folds,
            imports,
        }
    }
}

/// Moonproof Compact Language Server backend.
#[derive(Debug)]
pub struct Backend {
    client: Client,
    documents: Arc<DashMap<Uri, DocumentState>>,
    pending_checks: Arc<DashMap<Uri, JoinHandle<()>>>,
}

impl Backend {
    #[must_use]
    pub fn new(client: Client) -> Self {
        Self {
            client,
            documents: Arc::new(DashMap::new()),
            pending_checks: Arc::new(DashMap::new()),
        }
    }

    fn schedule_analysis(&self, uri: Uri, debounce: Duration) {
        if let Some((_, prev)) = self.pending_checks.remove(&uri) {
            prev.abort();
        }
        let client = self.client.clone();
        let documents = Arc::clone(&self.documents);
        let uri_key = uri.clone();
        let handle = tokio::spawn(async move {
            if !debounce.is_zero() {
                tokio::time::sleep(debounce).await;
            }
            let Some(doc) = documents.get(&uri).map(|d| d.clone()) else {
                return;
            };
            let Some(path) = uri_to_path(&uri) else {
                return;
            };
            let diagnostics = tokio::task::spawn_blocking(move || {
                analyze_document(&path, &doc.text, &doc.symbols)
            })
            .await
            .unwrap_or_default();
            client.publish_diagnostics(uri, diagnostics, None).await;
        });
        self.pending_checks.insert(uri_key, handle);
    }
}

#[allow(clippy::unused_async_trait_impl)]
impl LanguageServer for Backend {
    async fn initialize(&self, _: InitializeParams) -> LspResult<InitializeResult> {
        Ok(InitializeResult {
            capabilities: ServerCapabilities {
                text_document_sync: Some(TextDocumentSyncCapability::Kind(
                    TextDocumentSyncKind::FULL,
                )),
                hover_provider: Some(HoverProviderCapability::Simple(true)),
                definition_provider: Some(OneOf::Left(true)),
                document_symbol_provider: Some(OneOf::Left(true)),
                folding_range_provider: Some(FoldingRangeProviderCapability::Simple(true)),
                document_formatting_provider: Some(OneOf::Left(true)),
                completion_provider: Some(CompletionOptions {
                    trigger_characters: Some(vec!["\"".into(), "/".into(), ".".into()]),
                    ..CompletionOptions::default()
                }),
                code_lens_provider: Some(CodeLensOptions {
                    resolve_provider: Some(false),
                }),
                ..ServerCapabilities::default()
            },
            server_info: Some(ServerInfo {
                name: "moonproof-lsp".to_owned(),
                version: Some(env!("CARGO_PKG_VERSION").to_owned()),
            }),
            offset_encoding: None,
        })
    }

    async fn initialized(&self, _: InitializedParams) {
        self.client
            .log_message(MessageType::INFO, "moonproof-lsp initialized")
            .await;
    }

    async fn shutdown(&self) -> LspResult<()> {
        for entry in self.pending_checks.iter() {
            entry.value().abort();
        }
        self.pending_checks.clear();
        Ok(())
    }

    async fn did_open(&self, params: DidOpenTextDocumentParams) {
        let uri = params.text_document.uri;
        self.documents
            .insert(uri.clone(), DocumentState::from_text(params.text_document.text));
        self.schedule_analysis(uri, Duration::ZERO);
    }

    async fn did_change(&self, params: DidChangeTextDocumentParams) {
        let uri = params.text_document.uri;
        if let Some(change) = params.content_changes.into_iter().last() {
            self.documents
                .insert(uri.clone(), DocumentState::from_text(change.text));
            self.schedule_analysis(uri, Duration::from_millis(DEBOUNCE_MS));
        }
    }

    async fn did_save(&self, params: DidSaveTextDocumentParams) {
        let uri = params.text_document.uri;
        if let Some(text) = params.text {
            self.documents
                .insert(uri.clone(), DocumentState::from_text(text));
        }
        self.schedule_analysis(uri, Duration::ZERO);
    }

    async fn did_close(&self, params: DidCloseTextDocumentParams) {
        let uri = params.text_document.uri;
        if let Some((_, prev)) = self.pending_checks.remove(&uri) {
            prev.abort();
        }
        self.documents.remove(&uri);
        self.client.publish_diagnostics(uri, Vec::new(), None).await;
    }

    async fn document_symbol(
        &self,
        params: DocumentSymbolParams,
    ) -> LspResult<Option<DocumentSymbolResponse>> {
        let Some(doc) = self.documents.get(&params.text_document.uri) else {
            return Ok(None);
        };
        #[allow(deprecated)]
        let symbols: Vec<DocumentSymbol> = doc
            .symbols
            .iter()
            .map(|s| DocumentSymbol {
                name: s.name.clone(),
                detail: Some(s.kind.label().to_owned()),
                kind: s.kind.lsp_kind(),
                tags: None,
                deprecated: None,
                range: s.full_range,
                selection_range: s.selection_range,
                children: None,
            })
            .collect();
        Ok(Some(DocumentSymbolResponse::Nested(symbols)))
    }

    async fn folding_range(
        &self,
        params: FoldingRangeParams,
    ) -> LspResult<Option<Vec<FoldingRange>>> {
        Ok(self
            .documents
            .get(&params.text_document.uri)
            .map(|d| d.folds.clone()))
    }

    async fn hover(&self, params: HoverParams) -> LspResult<Option<Hover>> {
        let uri = &params.text_document_position_params.text_document.uri;
        let pos = params.text_document_position_params.position;
        let Some(doc) = self.documents.get(uri) else {
            return Ok(None);
        };
        let Some(word) = word_at_position(&doc.text, pos) else {
            return Ok(None);
        };

        // 1. Local CST declaration hover (with doc comment + `.moonproof-profile` cost hint).
        if let Some(sym) = doc.symbols.iter().find(|s| s.name == word) {
            let mut md = format!("```compact\n{}\n```", sym.signature);
            if let Some(doc_text) = &sym.doc_comment {
                md.push_str("\n\n");
                md.push_str(doc_text);
            }
            if sym.kind == CompactSymbolKind::Circuit && sym.exported {
                if let Some(path) = uri_to_path(uri) {
                    let hints = load_circuit_profile_hints(&path);
                    if let Some(h) = hints.get(&sym.name) {
                        let warn = if h.cliff_warning { " (near k-cliff!)" } else { "" };
                        let _ = write!(
                            md,
                            "\n\n---\n**Profile:** `k={}` · `{}/{}` rows (`{:.1}%`){warn}",
                            h.k, h.rows, h.domain_size, h.utilization_pct
                        );
                    }
                }
            }
            return Ok(Some(Hover {
                contents: HoverContents::Markup(MarkupContent {
                    kind: MarkupKind::Markdown,
                    value: md,
                }),
                range: None,
            }));
        }

        // 2. Built-in Compact stdlib hover.
        if let Some(help) = builtin_hover(&word) {
            return Ok(Some(Hover {
                contents: HoverContents::Markup(MarkupContent {
                    kind: MarkupKind::Markdown,
                    value: help.to_owned(),
                }),
                range: None,
            }));
        }

        Ok(None)
    }

    async fn goto_definition(
        &self,
        params: GotoDefinitionParams,
    ) -> LspResult<Option<GotoDefinitionResponse>> {
        let uri = &params.text_document_position_params.text_document.uri;
        let pos = params.text_document_position_params.position;
        let Some(doc) = self.documents.get(uri) else {
            return Ok(None);
        };

        // 1. `import "..."` jump to relative file or `.moonproof/deps/<pkg>/...`
        if let Some(imp) = doc
            .imports
            .iter()
            .find(|imp| pos_in_range(pos, imp.range))
        {
            if let Some(source_path) = uri_to_path(uri) {
                if let Some(target) = resolve_import_path(&source_path, &imp.module_path) {
                    if let Some(target_uri) = Uri::from_file_path(&target) {
                        return Ok(Some(GotoDefinitionResponse::Scalar(Location::new(
                            target_uri,
                            Range::new(Position::new(0, 0), Position::new(0, 0)),
                        ))));
                    }
                }
            }
        }

        // 2. Local declaration jump
        if let Some(word) = word_at_position(&doc.text, pos) {
            if let Some(sym) = doc.symbols.iter().find(|s| s.name == word) {
                return Ok(Some(GotoDefinitionResponse::Scalar(Location::new(
                    uri.clone(),
                    sym.selection_range,
                ))));
            }
        }

        Ok(None)
    }

    async fn completion(
        &self,
        params: CompletionParams,
    ) -> LspResult<Option<CompletionResponse>> {
        let uri = &params.text_document_position.text_document.uri;
        let pos = params.text_document_position.position;
        let Some(doc) = self.documents.get(uri) else {
            return Ok(None);
        };

        // Context 1: inside `import "..."` -> suggest installed `moonproof pkg` modules.
        if import_string_at_position(&doc.text, pos).is_some() {
            if let Some(path) = uri_to_path(uri) {
                let items: Vec<CompletionItem> = list_package_imports(&path)
                    .into_iter()
                    .map(|module| CompletionItem {
                        label: module,
                        kind: Some(CompletionItemKind::MODULE),
                        detail: Some("moonproof pkg".to_owned()),
                        ..CompletionItem::default()
                    })
                    .collect();
                return Ok(Some(CompletionResponse::Array(items)));
            }
        }

        // Context 2: local symbols + Compact keywords/builtins.
        let mut items = Vec::with_capacity(doc.symbols.len() + COMPACT_KEYWORDS.len());
        for sym in &doc.symbols {
            items.push(CompletionItem {
                label: sym.name.clone(),
                kind: Some(match sym.kind {
                    CompactSymbolKind::Circuit | CompactSymbolKind::Witness => {
                        CompletionItemKind::FUNCTION
                    }
                    CompactSymbolKind::Ledger => CompletionItemKind::VARIABLE,
                    CompactSymbolKind::Struct => CompletionItemKind::STRUCT,
                    CompactSymbolKind::Enum => CompletionItemKind::ENUM,
                    CompactSymbolKind::Module => CompletionItemKind::MODULE,
                    CompactSymbolKind::Contract => CompletionItemKind::CLASS,
                    CompactSymbolKind::Constructor => CompletionItemKind::CONSTRUCTOR,
                }),
                detail: Some(sym.signature.clone()),
                ..CompletionItem::default()
            });
        }
        for &kw in COMPACT_KEYWORDS {
            items.push(CompletionItem {
                label: kw.to_owned(),
                kind: Some(CompletionItemKind::KEYWORD),
                ..CompletionItem::default()
            });
        }
        Ok(Some(CompletionResponse::Array(items)))
    }

    async fn formatting(
        &self,
        params: DocumentFormattingParams,
    ) -> LspResult<Option<Vec<TextEdit>>> {
        let uri = &params.text_document.uri;
        let Some(text) = self.documents.get(uri).map(|d| d.text.clone()) else {
            return Ok(None);
        };

        let formatted = tokio::task::spawn_blocking(move || {
            format_text(&text, &FormatOptions::default()).map(|f| (text, f))
        })
        .await
        .ok()
        .and_then(Result::ok);

        let Some((original, formatted)) = formatted else {
            return Ok(None);
        };
        if formatted == original {
            return Ok(Some(Vec::new()));
        }

        let end_line = u32::try_from(original.lines().count()).unwrap_or(u32::MAX);
        Ok(Some(vec![TextEdit {
            range: Range::new(Position::new(0, 0), Position::new(end_line + 1, 0)),
            new_text: formatted,
        }]))
    }

    async fn code_lens(&self, params: CodeLensParams) -> LspResult<Option<Vec<CodeLens>>> {
        let uri = &params.text_document.uri;
        let Some(doc) = self.documents.get(uri) else {
            return Ok(None);
        };
        let hints = uri_to_path(uri).map_or_default(|p| load_circuit_profile_hints(&p));

        let mut lenses = Vec::new();
        for sym in &doc.symbols {
            if sym.kind != CompactSymbolKind::Circuit || !sym.exported {
                continue;
            }
            if let Some(h) = hints.get(&sym.name) {
                let cliff = if h.cliff_warning { "!" } else { "" };
                lenses.push(CodeLens {
                    range: sym.selection_range,
                    command: Some(Command {
                        title: format!(
                            "k={} · {}/{} rows ({:.1}%{})",
                            h.k, h.rows, h.domain_size, h.utilization_pct, cliff
                        ),
                        command: "moonproof.profile".to_owned(),
                        arguments: None,
                    }),
                    data: None,
                });
            }
        }
        Ok(Some(lenses))
    }
}

fn uri_to_path(uri: &Uri) -> Option<PathBuf> {
    uri.to_file_path().map(std::borrow::Cow::into_owned)
}

fn pos_in_range(pos: Position, range: Range) -> bool {
    (pos.line > range.start.line
        || (pos.line == range.start.line && pos.character >= range.start.character))
        && (pos.line < range.end.line
            || (pos.line == range.end.line && pos.character <= range.end.character))
}

/// Serve the Moonproof Compact LSP over standard input/output.
///
/// # Errors
///
/// Returns an error only if initialization fails; normally runs until EOF on
/// stdin or an LSP `exit` notification.
pub async fn serve_stdio() -> anyhow::Result<()> {
    let stdin = tokio::io::stdin();
    let stdout = tokio::io::stdout();
    let (service, socket) = LspService::new(Backend::new);
    Server::new(stdin, stdout, socket).serve(service).await;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tower_lsp_server::ls_types::{
        FormattingOptions, PartialResultParams, TextDocumentIdentifier, TextDocumentItem,
        TextDocumentPositionParams, WorkDoneProgressParams,
    };

    #[tokio::test]
    #[allow(clippy::too_many_lines)]
    async fn lsp_backend_end_to_end_initialize_symbols_hover_completion_lens_and_format() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        std::fs::write(root.join("moonproof.toml"), "[project]\nname = \"demo\"\n").unwrap();
        std::fs::write(
            root.join(".moonproof-profile"),
            r#"{"contracts":{"counter":{"circuits":{"increment":{"k":8,"rows":226}}}}}"#,
        )
        .unwrap();
        let oz = root.join(".moonproof/deps/openzeppelin/access");
        std::fs::create_dir_all(&oz).unwrap();
        std::fs::write(oz.join("Ownable.compact"), "pragma language_version >= 0.28;\n").unwrap();

        let src_path = root.join("contracts/counter.compact");
        std::fs::create_dir_all(src_path.parent().unwrap()).unwrap();
        let text = "\
pragma language_version >= 0.28;
import CompactStandardLibrary;
import \"openzeppelin/access/Ownable\" prefix Ownable_;
export ledger round: Counter;
// Advances round by 1.
export circuit increment(): [] {
  round.increment(1);
}
";
        std::fs::write(&src_path, text).unwrap();
        let uri = Uri::from_file_path(&src_path).unwrap();

        let (service, _socket) = LspService::new(Backend::new);
        let backend = service.inner();

        let init = backend
            .initialize(InitializeParams::default())
            .await
            .expect("initialize");
        assert!(init.capabilities.hover_provider.is_some());
        assert!(init.capabilities.document_formatting_provider.is_some());

        backend
            .did_open(DidOpenTextDocumentParams {
                text_document: TextDocumentItem {
                    uri: uri.clone(),
                    language_id: "compact".into(),
                    version: 1,
                    text: text.into(),
                },
            })
            .await;

        // 1. Document symbols
        let syms = backend
            .document_symbol(DocumentSymbolParams {
                text_document: TextDocumentIdentifier { uri: uri.clone() },
                work_done_progress_params: WorkDoneProgressParams::default(),
                partial_result_params: PartialResultParams::default(),
            })
            .await
            .unwrap()
            .unwrap();
        let DocumentSymbolResponse::Nested(list) = syms else {
            panic!("expected nested symbols")
        };
        assert!(list.iter().any(|s| s.name == "increment"));
        assert!(list.iter().any(|s| s.name == "round"));

        // 2. Hover over `increment` shows doc comment + cached `.moonproof-profile` stats!
        let hover = backend
            .hover(HoverParams {
                text_document_position_params: TextDocumentPositionParams {
                    text_document: TextDocumentIdentifier { uri: uri.clone() },
                    position: Position::new(5, 17),
                },
                work_done_progress_params: WorkDoneProgressParams::default(),
            })
            .await
            .unwrap()
            .expect("hover response");
        let HoverContents::Markup(m) = hover.contents else {
            panic!("expected markdown hover")
        };
        assert!(m.value.contains("Advances round by 1."), "{}", m.value);
        assert!(m.value.contains("k=8"), "{}", m.value);

        // 3. CodeLens shows k=8 and cliff warning (226/256 = 88.3%!)
        let lenses = backend
            .code_lens(CodeLensParams {
                text_document: TextDocumentIdentifier { uri: uri.clone() },
                work_done_progress_params: WorkDoneProgressParams::default(),
                partial_result_params: PartialResultParams::default(),
            })
            .await
            .unwrap()
            .unwrap();
        assert_eq!(lenses.len(), 1);
        let title = lenses[0].command.as_ref().unwrap().title.as_str();
        assert!(title.contains("k=8") && title.contains('!'), "{title}");

        // 4. Completion inside `import "..."` suggests `openzeppelin/access/Ownable`
        let comp = backend
            .completion(CompletionParams {
                text_document_position: TextDocumentPositionParams {
                    text_document: TextDocumentIdentifier { uri: uri.clone() },
                    position: Position::new(2, 12),
                },
                work_done_progress_params: WorkDoneProgressParams::default(),
                partial_result_params: PartialResultParams::default(),
                context: None,
            })
            .await
            .unwrap()
            .unwrap();
        let CompletionResponse::Array(items) = comp else {
            panic!("expected completion array")
        };
        assert!(items.iter().any(|i| i.label == "openzeppelin/access/Ownable"));

        // 5. Go-to-definition on `import "openzeppelin/access/Ownable"` resolves to `.moonproof/deps/...`
        let def = backend
            .goto_definition(GotoDefinitionParams {
                text_document_position_params: TextDocumentPositionParams {
                    text_document: TextDocumentIdentifier { uri: uri.clone() },
                    position: Position::new(2, 15),
                },
                work_done_progress_params: WorkDoneProgressParams::default(),
                partial_result_params: PartialResultParams::default(),
            })
            .await
            .unwrap()
            .expect("import definition");
        let GotoDefinitionResponse::Scalar(loc) = def else {
            panic!("expected scalar location")
        };
        assert!(
            loc.uri
                .to_file_path()
                .unwrap()
                .ends_with("openzeppelin/access/Ownable.compact")
        );

        // 6. Formatting via native `format-compact` (when installed)
        let _ = backend
            .formatting(DocumentFormattingParams {
                text_document: TextDocumentIdentifier { uri: uri.clone() },
                options: FormattingOptions::default(),
                work_done_progress_params: WorkDoneProgressParams::default(),
            })
            .await
            .unwrap();

        backend.shutdown().await.unwrap();
    }
}
