//! rust-analyzer-grade `tower-lsp-server` stdio backend for `moonproof lsp`.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use dashmap::DashMap;
use moonproof_compactc_runner::{format_text, FormatOptions};
use tokio::task::JoinHandle;
use tower_lsp_server::jsonrpc::Result as LspResult;
use tower_lsp_server::ls_types::{
    CodeActionOrCommand, CodeActionParams, CodeActionProviderCapability, CodeActionResponse,
    CodeLens, CodeLensOptions, CodeLensParams, Command, CompletionItem, CompletionItemKind,
    CompletionOptions, CompletionParams, CompletionResponse, Diagnostic,
    DidChangeTextDocumentParams, DidCloseTextDocumentParams, DidOpenTextDocumentParams,
    DidSaveTextDocumentParams, DocumentFormattingParams, DocumentHighlight, DocumentHighlightKind,
    DocumentHighlightParams, DocumentSymbol, DocumentSymbolParams, DocumentSymbolResponse,
    FoldingRange, FoldingRangeParams, FoldingRangeProviderCapability, GotoDefinitionParams,
    GotoDefinitionResponse, Hover, HoverContents, HoverParams, HoverProviderCapability, InlayHint,
    InlayHintParams, InitializeParams, InitializeResult, InitializedParams, Location,
    MarkupContent, MarkupKind, MessageType, OneOf, ParameterInformation, ParameterLabel, Position,
    PrepareRenameResponse, Range, ReferenceParams, RenameOptions, RenameParams, SemanticTokens,
    SemanticTokensFullOptions, SemanticTokensOptions, SemanticTokensParams, SemanticTokensResult,
    SemanticTokensServerCapabilities, ServerCapabilities, ServerInfo, SignatureHelp,
    SignatureHelpOptions, SignatureHelpParams, SignatureInformation, TextDocumentPositionParams,
    TextDocumentSyncCapability, TextDocumentSyncKind, TextEdit, Uri, WorkDoneProgressOptions,
    WorkspaceEdit, WorkspaceSymbolParams, WorkspaceSymbolResponse,
};
use tower_lsp_server::{Client, LanguageServer, LspService, Server};

use crate::actions::compute_code_actions;
use crate::analysis::{
    analyze_document, list_package_imports, load_circuit_profile_hints, resolve_import_path,
};
use crate::line_index::LineIndex;
use crate::semantics::{
    compute_inlay_hints, compute_semantic_tokens, member_completions, resolve_callable_params,
    semantic_tokens_legend,
};
use crate::syntax::{
    active_call_at_position, builtin_hover, builtin_signature, collect_call_sites,
    collect_const_bindings, collect_identifier_occurrences, extract_folding_ranges,
    extract_imports, extract_symbols, flatten_symbols, import_string_at_position, is_simple_ident,
    member_access_at_position, parse_compact, word_at_position, word_range_at_position, CallSite,
    CompactImport, CompactSymbol, CompactSymbolKind, ConstBindingInfo, IdentifierOccurrence,
    COMPACT_KEYWORDS,
};
use crate::workspace::{resolve_imported_symbols, search_workspace_symbols, ImportedSymbol};

const DEBOUNCE_MS: u64 = 250;

#[derive(Debug, Clone)]
struct DocumentState {
    text: String,
    index: LineIndex,
    symbols: Vec<CompactSymbol>,
    folds: Vec<FoldingRange>,
    imports: Vec<CompactImport>,
    imported: Vec<ImportedSymbol>,
    occurrences: Vec<IdentifierOccurrence>,
    consts: Vec<ConstBindingInfo>,
    calls: Vec<CallSite>,
}

impl DocumentState {
    fn from_text(text: String, source_path: Option<&Path>) -> Self {
        let index = LineIndex::new(&text);
        let (symbols, folds, imports, occurrences, consts, calls) =
            if let Some(tree) = parse_compact(&text) {
                (
                    extract_symbols(&text, &index, &tree),
                    extract_folding_ranges(&tree),
                    extract_imports(&text, &index, &tree),
                    collect_identifier_occurrences(&text, &index, &tree),
                    collect_const_bindings(&text, &index, &tree),
                    collect_call_sites(&text, &index, &tree),
                )
            } else {
                (
                    Vec::new(),
                    Vec::new(),
                    Vec::new(),
                    Vec::new(),
                    Vec::new(),
                    Vec::new(),
                )
            };

        let imported =
            source_path.map_or_default(|p| resolve_imported_symbols(p, &imports));

        Self {
            text,
            index,
            symbols,
            folds,
            imports,
            imported,
            occurrences,
            consts,
            calls,
        }
    }
}

/// Moonproof Compact Language Server backend.
#[derive(Debug)]
pub struct Backend {
    client: Client,
    documents: Arc<DashMap<Uri, DocumentState>>,
    diagnostics: Arc<DashMap<Uri, Vec<Diagnostic>>>,
    pending_checks: Arc<DashMap<Uri, JoinHandle<()>>>,
}

impl Backend {
    #[must_use]
    pub fn new(client: Client) -> Self {
        Self {
            client,
            documents: Arc::new(DashMap::new()),
            diagnostics: Arc::new(DashMap::new()),
            pending_checks: Arc::new(DashMap::new()),
        }
    }

    fn schedule_analysis(&self, uri: Uri, debounce: Duration) {
        if let Some((_, prev)) = self.pending_checks.remove(&uri) {
            prev.abort();
        }
        let client = self.client.clone();
        let documents = Arc::clone(&self.documents);
        let diagnostics_store = Arc::clone(&self.diagnostics);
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
            let uri_for_analysis = uri.clone();
            let diags = tokio::task::spawn_blocking(move || {
                let tree = parse_compact(&doc.text);
                analyze_document(
                    &uri_for_analysis,
                    &path,
                    &doc.text,
                    &doc.index,
                    tree.as_ref(),
                    &doc.symbols,
                )
            })
            .await
            .unwrap_or_default();
            diagnostics_store.insert(uri.clone(), diags.clone());
            client.publish_diagnostics(uri, diags, None).await;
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
                references_provider: Some(OneOf::Left(true)),
                document_highlight_provider: Some(OneOf::Left(true)),
                document_symbol_provider: Some(OneOf::Left(true)),
                workspace_symbol_provider: Some(OneOf::Left(true)),
                folding_range_provider: Some(FoldingRangeProviderCapability::Simple(true)),
                document_formatting_provider: Some(OneOf::Left(true)),
                completion_provider: Some(CompletionOptions {
                    trigger_characters: Some(vec!["\"".into(), "/".into(), ".".into(), "_".into()]),
                    ..CompletionOptions::default()
                }),
                signature_help_provider: Some(SignatureHelpOptions {
                    trigger_characters: Some(vec!["(".into(), ",".into()]),
                    retrigger_characters: Some(vec![",".into()]),
                    ..SignatureHelpOptions::default()
                }),
                inlay_hint_provider: Some(OneOf::Left(true)),
                semantic_tokens_provider: Some(
                    SemanticTokensServerCapabilities::SemanticTokensOptions(
                        SemanticTokensOptions {
                            legend: semantic_tokens_legend(),
                            full: Some(SemanticTokensFullOptions::Bool(true)),
                            range: None,
                            ..SemanticTokensOptions::default()
                        },
                    ),
                ),
                code_action_provider: Some(CodeActionProviderCapability::Simple(true)),
                rename_provider: Some(OneOf::Right(RenameOptions {
                    prepare_provider: Some(true),
                    work_done_progress_options: WorkDoneProgressOptions::default(),
                })),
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
        let path = uri_to_path(&uri);
        self.documents.insert(
            uri.clone(),
            DocumentState::from_text(params.text_document.text, path.as_deref()),
        );
        self.schedule_analysis(uri, Duration::ZERO);
    }

    async fn did_change(&self, params: DidChangeTextDocumentParams) {
        let uri = params.text_document.uri;
        if let Some(change) = params.content_changes.into_iter().last() {
            let path = uri_to_path(&uri);
            self.documents.insert(
                uri.clone(),
                DocumentState::from_text(change.text, path.as_deref()),
            );
            self.schedule_analysis(uri, Duration::from_millis(DEBOUNCE_MS));
        }
    }

    async fn did_save(&self, params: DidSaveTextDocumentParams) {
        let uri = params.text_document.uri;
        if let Some(text) = params.text {
            let path = uri_to_path(&uri);
            self.documents
                .insert(uri.clone(), DocumentState::from_text(text, path.as_deref()));
        }
        self.schedule_analysis(uri, Duration::ZERO);
    }

    async fn did_close(&self, params: DidCloseTextDocumentParams) {
        let uri = params.text_document.uri;
        if let Some((_, prev)) = self.pending_checks.remove(&uri) {
            prev.abort();
        }
        self.documents.remove(&uri);
        self.diagnostics.remove(&uri);
        self.client.publish_diagnostics(uri, Vec::new(), None).await;
    }

    async fn document_symbol(
        &self,
        params: DocumentSymbolParams,
    ) -> LspResult<Option<DocumentSymbolResponse>> {
        let Some(doc) = self.documents.get(&params.text_document.uri) else {
            return Ok(None);
        };
        let symbols: Vec<DocumentSymbol> = doc.symbols.iter().map(to_document_symbol).collect();
        Ok(Some(DocumentSymbolResponse::Nested(symbols)))
    }

    async fn symbol(
        &self,
        params: WorkspaceSymbolParams,
    ) -> LspResult<Option<WorkspaceSymbolResponse>> {
        let seeds: Vec<PathBuf> = self
            .documents
            .iter()
            .filter_map(|e| uri_to_path(e.key()))
            .collect();
        let items = search_workspace_symbols(&seeds, &params.query);
        Ok(Some(WorkspaceSymbolResponse::Flat(items)))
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

    async fn semantic_tokens_full(
        &self,
        params: SemanticTokensParams,
    ) -> LspResult<Option<SemanticTokensResult>> {
        let Some(doc) = self.documents.get(&params.text_document.uri) else {
            return Ok(None);
        };
        let Some(tree) = parse_compact(&doc.text) else {
            return Ok(None);
        };
        let data = compute_semantic_tokens(
            &doc.text,
            &doc.index,
            &tree,
            &doc.symbols,
            &doc.imported,
        );
        Ok(Some(SemanticTokensResult::Tokens(SemanticTokens {
            result_id: None,
            data,
        })))
    }

    async fn inlay_hint(&self, params: InlayHintParams) -> LspResult<Option<Vec<InlayHint>>> {
        let Some(doc) = self.documents.get(&params.text_document.uri) else {
            return Ok(None);
        };
        let hints = compute_inlay_hints(
            params.range,
            &doc.symbols,
            &doc.imported,
            &doc.consts,
            &doc.calls,
        );
        Ok(Some(hints))
    }

    async fn document_highlight(
        &self,
        params: DocumentHighlightParams,
    ) -> LspResult<Option<Vec<DocumentHighlight>>> {
        let uri = &params.text_document_position_params.text_document.uri;
        let pos = params.text_document_position_params.position;
        let Some(doc) = self.documents.get(uri) else {
            return Ok(None);
        };
        let Some(word) = word_at_position(&doc.text, &doc.index, pos) else {
            return Ok(None);
        };
        let highlights: Vec<DocumentHighlight> = doc
            .occurrences
            .iter()
            .filter(|o| o.name == word)
            .map(|o| DocumentHighlight {
                range: o.range,
                kind: Some(if o.is_write {
                    DocumentHighlightKind::WRITE
                } else {
                    DocumentHighlightKind::READ
                }),
            })
            .collect();
        Ok(Some(highlights))
    }

    async fn references(&self, params: ReferenceParams) -> LspResult<Option<Vec<Location>>> {
        let uri = &params.text_document_position.text_document.uri;
        let pos = params.text_document_position.position;
        let include_decl = params.context.include_declaration;
        let Some(doc) = self.documents.get(uri) else {
            return Ok(None);
        };
        let Some(word) = word_at_position(&doc.text, &doc.index, pos) else {
            return Ok(None);
        };
        let locs: Vec<Location> = doc
            .occurrences
            .iter()
            .filter(|o| o.name == word && (include_decl || !o.is_write))
            .map(|o| Location::new(uri.clone(), o.range))
            .collect();
        Ok(Some(locs))
    }

    async fn prepare_rename(
        &self,
        params: TextDocumentPositionParams,
    ) -> LspResult<Option<PrepareRenameResponse>> {
        let Some(doc) = self.documents.get(&params.text_document.uri) else {
            return Ok(None);
        };
        let Some((word, range)) = word_range_at_position(&doc.text, &doc.index, params.position)
        else {
            return Ok(None);
        };
        // Only allow renaming identifiers that actually appear as AST occurrences
        // and are not Compact reserved keywords.
        if COMPACT_KEYWORDS.contains(&word.as_str()) {
            return Ok(None);
        }
        if !doc.occurrences.iter().any(|o| o.name == word) {
            return Ok(None);
        }
        Ok(Some(PrepareRenameResponse::RangeWithPlaceholder {
            range,
            placeholder: word,
        }))
    }

    async fn rename(&self, params: RenameParams) -> LspResult<Option<WorkspaceEdit>> {
        let new_name = params.new_name.trim();
        if !is_simple_ident(new_name) || COMPACT_KEYWORDS.contains(&new_name) {
            return Ok(None);
        }
        let uri = &params.text_document_position.text_document.uri;
        let pos = params.text_document_position.position;
        let Some(doc) = self.documents.get(uri) else {
            return Ok(None);
        };
        let Some(old_name) = word_at_position(&doc.text, &doc.index, pos) else {
            return Ok(None);
        };
        if COMPACT_KEYWORDS.contains(&old_name.as_str()) {
            return Ok(None);
        }
        let edits: Vec<TextEdit> = doc
            .occurrences
            .iter()
            .filter(|o| o.name == old_name)
            .map(|o| TextEdit {
                range: o.range,
                new_text: new_name.to_owned(),
            })
            .collect();
        if edits.is_empty() {
            return Ok(None);
        }
        let mut changes = HashMap::new();
        changes.insert(uri.clone(), edits);
        Ok(Some(WorkspaceEdit {
            changes: Some(changes),
            ..WorkspaceEdit::default()
        }))
    }

    async fn signature_help(
        &self,
        params: SignatureHelpParams,
    ) -> LspResult<Option<SignatureHelp>> {
        let uri = &params.text_document_position_params.text_document.uri;
        let pos = params.text_document_position_params.position;
        let Some(doc) = self.documents.get(uri) else {
            return Ok(None);
        };
        let Some(call) = active_call_at_position(&doc.text, &doc.index, pos) else {
            return Ok(None);
        };

        let flat = flatten_symbols(&doc.symbols);
        let param_infos = resolve_callable_params(
            call.receiver.as_deref(),
            &call.callee,
            &flat,
            &doc.imported,
            &doc.consts,
        );

        let (label, doc_comment) = if call.receiver.is_none() {
            if let Some(sym) = flat.iter().find(|s| s.name == call.callee) {
                (sym.signature.clone(), sym.doc_comment.clone())
            } else if let Some(imp) = doc
                .imported
                .iter()
                .find(|i| i.qualified_name == call.callee)
            {
                (
                    format!("// from \"{}\"\n{}", imp.module_path, imp.signature),
                    imp.doc_comment.clone(),
                )
            } else if let Some((sig, _)) = builtin_signature(&call.callee) {
                (
                    sig.to_owned(),
                    builtin_hover(&call.callee).map(str::to_owned),
                )
            } else {
                return Ok(None);
            }
        } else {
            if param_infos.is_empty() {
                return Ok(None);
            }
            let rendered_params = param_infos
                .iter()
                .map(|p| format!("{}: {}", p.name, p.ty))
                .collect::<Vec<_>>()
                .join(", ");
            (format!("{}({rendered_params})", call.callee), None)
        };

        let parameters: Vec<ParameterInformation> = param_infos
            .iter()
            .map(|p| ParameterInformation {
                label: ParameterLabel::Simple(format!("{}: {}", p.name, p.ty)),
                documentation: None,
            })
            .collect();

        let active_parameter = if parameters.is_empty() {
            None
        } else {
            let max_idx = u32::try_from(parameters.len().saturating_sub(1)).unwrap_or(0);
            Some(call.active_parameter.min(max_idx))
        };

        Ok(Some(SignatureHelp {
            signatures: vec![SignatureInformation {
                label,
                documentation: doc_comment.map(|v| {
                    tower_lsp_server::ls_types::Documentation::MarkupContent(MarkupContent {
                        kind: MarkupKind::Markdown,
                        value: v,
                    })
                }),
                parameters: Some(parameters),
                active_parameter,
            }],
            active_signature: Some(0),
            active_parameter,
        }))
    }

    async fn hover(&self, params: HoverParams) -> LspResult<Option<Hover>> {
        let uri = &params.text_document_position_params.text_document.uri;
        let pos = params.text_document_position_params.position;
        let Some(doc) = self.documents.get(uri) else {
            return Ok(None);
        };
        let Some(word) = word_at_position(&doc.text, &doc.index, pos) else {
            return Ok(None);
        };

        // 1. Local CST declaration hover (with doc comment + `.moonproof-profile` cost hint).
        let flat = flatten_symbols(&doc.symbols);
        if let Some(sym) = flat.iter().find(|s| s.name == word) {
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
            return Ok(Some(markdown_hover(md)));
        }

        // 2. Prefixed imported symbol hover (`Ownable_assertOnlyOwner`, `Pausable_assertNotPaused`, ...)
        if let Some(imp) = doc.imported.iter().find(|i| i.qualified_name == word) {
            let mut md = format!(
                "```compact\n{}\n```\n\nImported from `\"{}\"`",
                imp.signature, imp.module_path
            );
            if let Some(doc_text) = &imp.doc_comment {
                md.push_str("\n\n");
                md.push_str(doc_text);
            }
            return Ok(Some(markdown_hover(md)));
        }

        // 3. Built-in Compact stdlib hover.
        if let Some(help) = builtin_hover(&word) {
            return Ok(Some(markdown_hover(help.to_owned())));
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
            .find(|imp| imp.is_file && pos_in_range(pos, imp.range))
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

        if let Some(word) = word_at_position(&doc.text, &doc.index, pos) {
            // 2. Local CST declaration jump (including nested enum variants, struct fields, contract circuits)
            let flat = flatten_symbols(&doc.symbols);
            if let Some(sym) = flat.iter().find(|s| s.name == word) {
                return Ok(Some(GotoDefinitionResponse::Scalar(Location::new(
                    uri.clone(),
                    sym.selection_range,
                ))));
            }

            // 3. Prefixed imported symbol jump (`Ownable_assertOnlyOwner` -> `Ownable.compact` exact line!)
            if let Some(imp) = doc.imported.iter().find(|i| i.qualified_name == word) {
                if let Some(target_uri) = Uri::from_file_path(&imp.target_path) {
                    return Ok(Some(GotoDefinitionResponse::Scalar(Location::new(
                        target_uri,
                        imp.target_range,
                    ))));
                }
            }
        }

        Ok(None)
    }

    async fn completion(&self, params: CompletionParams) -> LspResult<Option<CompletionResponse>> {
        let uri = &params.text_document_position.text_document.uri;
        let pos = params.text_document_position.position;
        let Some(doc) = self.documents.get(uri) else {
            return Ok(None);
        };

        // Context 1: inside `import "..."` -> installed `moonproof pkg` modules.
        if import_string_at_position(&doc.text, &doc.index, pos).is_some() {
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

        // Context 2: `receiver.<partial>` -> smart ADT / Struct / Enum / Contract dot-completion!
        let flat = flatten_symbols(&doc.symbols);
        if let Some(member_ctx) = member_access_at_position(&doc.text, &doc.index, pos) {
            let items = member_completions(&member_ctx.receiver, &flat, &doc.consts);
            if !items.is_empty() {
                return Ok(Some(CompletionResponse::Array(items)));
            }
        }

        // Context 3: local symbols + prefixed imported symbols + Compact keywords/builtins.
        let mut items = Vec::with_capacity(flat.len() + doc.imported.len() + COMPACT_KEYWORDS.len());
        for sym in &flat {
            items.push(CompletionItem {
                label: sym.name.clone(),
                kind: Some(symbol_completion_kind(sym.kind)),
                detail: Some(sym.signature.clone()),
                ..CompletionItem::default()
            });
        }
        for imp in &doc.imported {
            items.push(CompletionItem {
                label: imp.qualified_name.clone(),
                kind: Some(symbol_completion_kind(imp.kind)),
                detail: Some(format!("({}) {}", imp.module_path, imp.signature)),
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

    async fn code_action(&self, params: CodeActionParams) -> LspResult<Option<CodeActionResponse>> {
        let uri = &params.text_document.uri;
        let Some(doc) = self.documents.get(uri) else {
            return Ok(None);
        };
        let path = uri_to_path(uri);
        // Merge client-passed diagnostics with our cached diagnostics (which retain `data`).
        let mut diags = params.context.diagnostics;
        if let Some(cached) = self.diagnostics.get(uri) {
            for d in cached.value() {
                if !diags.iter().any(|existing| existing.message == d.message) {
                    diags.push(d.clone());
                }
            }
        }
        let actions: Vec<CodeActionOrCommand> =
            compute_code_actions(uri, path.as_deref(), &doc.text, &doc.index, &diags);
        Ok(Some(actions))
    }

    async fn formatting(
        &self,
        params: DocumentFormattingParams,
    ) -> LspResult<Option<Vec<TextEdit>>> {
        let uri = &params.text_document.uri;
        let Some((text, full_range)) = self
            .documents
            .get(uri)
            .map(|d| (d.text.clone(), d.index.full_range(&d.text)))
        else {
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

        Ok(Some(vec![TextEdit {
            range: full_range,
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

#[allow(deprecated)]
fn to_document_symbol(sym: &CompactSymbol) -> DocumentSymbol {
    let children = if sym.children.is_empty() {
        None
    } else {
        Some(sym.children.iter().map(to_document_symbol).collect())
    };
    DocumentSymbol {
        name: sym.name.clone(),
        detail: Some(sym.kind.label().to_owned()),
        kind: sym.kind.lsp_kind(),
        tags: None,
        deprecated: None,
        range: sym.full_range,
        selection_range: sym.selection_range,
        children,
    }
}

fn symbol_completion_kind(kind: CompactSymbolKind) -> CompletionItemKind {
    match kind {
        CompactSymbolKind::Circuit | CompactSymbolKind::Witness => CompletionItemKind::FUNCTION,
        CompactSymbolKind::Ledger => CompletionItemKind::VARIABLE,
        CompactSymbolKind::Struct => CompletionItemKind::STRUCT,
        CompactSymbolKind::StructField => CompletionItemKind::FIELD,
        CompactSymbolKind::Enum => CompletionItemKind::ENUM,
        CompactSymbolKind::EnumVariant => CompletionItemKind::ENUM_MEMBER,
        CompactSymbolKind::TypeAlias => CompletionItemKind::TYPE_PARAMETER,
        CompactSymbolKind::Module => CompletionItemKind::MODULE,
        CompactSymbolKind::Contract => CompletionItemKind::CLASS,
        CompactSymbolKind::Constructor => CompletionItemKind::CONSTRUCTOR,
    }
}

fn markdown_hover(value: String) -> Hover {
    Hover {
        contents: HoverContents::Markup(MarkupContent {
            kind: MarkupKind::Markdown,
            value,
        }),
        range: None,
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
        CodeActionContext, FormattingOptions, PartialResultParams, ReferenceContext,
        TextDocumentIdentifier, TextDocumentItem, WorkDoneProgressParams,
    };

    #[tokio::test]
    #[allow(clippy::too_many_lines)]
    async fn lsp_backend_end_to_end_rust_analyzer_capabilities() {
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
        std::fs::write(
            oz.join("Ownable.compact"),
            "\
pragma language_version >= 0.28;
module Ownable {
  import CompactStandardLibrary;
  // Asserts caller is the owner.
  export circuit assertOnlyOwner(): [] {
    assert(true, \"ok\");
  }
  export circuit initialize(initialOwner: Bytes<32>): [] {}
}
",
        )
        .unwrap();

        let src_path = root.join("contracts/counter.compact");
        std::fs::create_dir_all(src_path.parent().unwrap()).unwrap();
        let text = "\
pragma language_version >= 0.28;
import CompactStandardLibrary;
import \"openzeppelin/access/Ownable\" prefix Ownable_;
// ── Unicode comment ──
export ledger round: Counter;
// Advances round by step.
export circuit increment(step: Uint<16>, tag: Bytes<32>): [] {
  Ownable_assertOnlyOwner();
  const h = persistentHash<Bytes<32>>(tag);
  round.increment(step);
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
        assert!(init.capabilities.semantic_tokens_provider.is_some());
        assert!(init.capabilities.inlay_hint_provider.is_some());
        assert!(init.capabilities.signature_help_provider.is_some());
        assert!(init.capabilities.code_action_provider.is_some());
        assert!(init.capabilities.rename_provider.is_some());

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

        // 1. Hover over prefixed imported call `Ownable_assertOnlyOwner` (line 7, col 6)
        let imp_hover = backend
            .hover(HoverParams {
                text_document_position_params: TextDocumentPositionParams {
                    text_document: TextDocumentIdentifier { uri: uri.clone() },
                    position: Position::new(7, 6),
                },
                work_done_progress_params: WorkDoneProgressParams::default(),
            })
            .await
            .unwrap()
            .expect("prefixed import hover");
        let HoverContents::Markup(m) = imp_hover.contents else {
            panic!()
        };
        assert!(
            m.value.contains("Asserts caller is the owner."),
            "{}",
            m.value
        );

        // 2. Go-to-definition on `Ownable_assertOnlyOwner` jumps into Ownable.compact!
        let imp_def = backend
            .goto_definition(GotoDefinitionParams {
                text_document_position_params: TextDocumentPositionParams {
                    text_document: TextDocumentIdentifier { uri: uri.clone() },
                    position: Position::new(7, 6),
                },
                work_done_progress_params: WorkDoneProgressParams::default(),
                partial_result_params: PartialResultParams::default(),
            })
            .await
            .unwrap()
            .expect("prefixed import goto def");
        let GotoDefinitionResponse::Scalar(loc) = imp_def else {
            panic!()
        };
        assert!(loc
            .uri
            .to_file_path()
            .unwrap()
            .ends_with("openzeppelin/access/Ownable.compact"));
        assert_eq!(loc.range.start.line, 4);

        // 3. Semantic tokens emitted
        let sem = backend
            .semantic_tokens_full(SemanticTokensParams {
                text_document: TextDocumentIdentifier { uri: uri.clone() },
                work_done_progress_params: WorkDoneProgressParams::default(),
                partial_result_params: PartialResultParams::default(),
            })
            .await
            .unwrap()
            .unwrap();
        let SemanticTokensResult::Tokens(tokens) = sem else {
            panic!()
        };
        assert_ne!(tokens.data.len(), 0);

        // 4. Inlay hints infer `const h: Bytes<32>`
        let hints = backend
            .inlay_hint(InlayHintParams {
                text_document: TextDocumentIdentifier { uri: uri.clone() },
                range: Range::new(Position::new(0, 0), Position::new(15, 0)),
                work_done_progress_params: WorkDoneProgressParams::default(),
            })
            .await
            .unwrap()
            .unwrap();
        assert!(hints.iter().any(|h| matches!(
            &h.label,
            tower_lsp_server::ls_types::InlayHintLabel::String(s) if s == ": Bytes<32>"
        )));

        // 5. References & Safe Rename on `round`
        let refs = backend
            .references(ReferenceParams {
                text_document_position: TextDocumentPositionParams {
                    text_document: TextDocumentIdentifier { uri: uri.clone() },
                    position: Position::new(4, 15),
                },
                context: ReferenceContext {
                    include_declaration: true,
                },
                work_done_progress_params: WorkDoneProgressParams::default(),
                partial_result_params: PartialResultParams::default(),
            })
            .await
            .unwrap()
            .unwrap();
        assert_eq!(refs.len(), 2);

        let renamed = backend
            .rename(RenameParams {
                text_document_position: TextDocumentPositionParams {
                    text_document: TextDocumentIdentifier { uri: uri.clone() },
                    position: Position::new(4, 15),
                },
                new_name: "counterVal".into(),
                work_done_progress_params: WorkDoneProgressParams::default(),
            })
            .await
            .unwrap()
            .expect("rename edit");
        assert_eq!(renamed.changes.unwrap().get(&uri).unwrap().len(), 2);

        // 6. Signature help on `round.increment(step)` (line 9, inside parens at col 19)
        let sig = backend
            .signature_help(SignatureHelpParams {
                text_document_position_params: TextDocumentPositionParams {
                    text_document: TextDocumentIdentifier { uri: uri.clone() },
                    position: Position::new(9, 19),
                },
                work_done_progress_params: WorkDoneProgressParams::default(),
                context: None,
            })
            .await
            .unwrap()
            .expect("signature help");
        assert!(sig.signatures[0].label.contains("amount: Uint<16>"));

        // 7. Workspace symbol search finds both `increment` and `assertOnlyOwner`
        let ws = backend
            .symbol(WorkspaceSymbolParams {
                query: "assertOnly".into(),
                work_done_progress_params: WorkDoneProgressParams::default(),
                partial_result_params: PartialResultParams::default(),
            })
            .await
            .unwrap()
            .unwrap();
        let WorkspaceSymbolResponse::Flat(ws_list) = ws else {
            panic!()
        };
        assert_eq!(ws_list.len(), 1);
        assert_eq!(ws_list[0].name, "assertOnlyOwner");

        // 8. Code actions + CodeLens + Formatting
        let _ = backend
            .code_action(CodeActionParams {
                text_document: TextDocumentIdentifier { uri: uri.clone() },
                range: Range::new(Position::new(0, 0), Position::new(1, 0)),
                context: CodeActionContext::default(),
                work_done_progress_params: WorkDoneProgressParams::default(),
                partial_result_params: PartialResultParams::default(),
            })
            .await
            .unwrap();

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
