//! High-performance `tower-lsp-server` stdio backend for `moonproof lsp`.
//!
//! Features incremental Tree-sitter re-parsing (`TextDocumentSyncKind::INCREMENTAL`),
//! an mtime-keyed [`WorkspaceCache`], OS child-process cancellation
//! (`kill_on_drop(true)`) for debounced `compactc` runs, content-hash
//! deduplication, cross-file go-to-implementation / references / rename,
//! call hierarchy, auto-import & snippet completions, semantic tokens
//! (full + viewport range), inlay hints, signature help, and quick-fix code actions.

use std::collections::hash_map::DefaultHasher;
use std::collections::HashMap;
use std::fmt::Write as _;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use dashmap::DashMap;
use moonproof_compactc_runner::{format_text, FormatOptions};
use tokio::task::JoinHandle;
use tower_lsp_server::jsonrpc::Result as LspResult;
use tower_lsp_server::ls_types::{
    CallHierarchyIncomingCall, CallHierarchyIncomingCallsParams, CallHierarchyItem,
    CallHierarchyOutgoingCall, CallHierarchyOutgoingCallsParams, CallHierarchyPrepareParams,
    CallHierarchyServerCapability, CodeActionOrCommand, CodeActionParams,
    CodeActionProviderCapability, CodeActionResponse, CodeLens, CodeLensOptions, CodeLensParams,
    Command, CompletionItem, CompletionItemKind, CompletionOptions, CompletionParams,
    CompletionResponse, Diagnostic, DidChangeTextDocumentParams, DidChangeWatchedFilesParams,
    DidChangeWatchedFilesRegistrationOptions, DidCloseTextDocumentParams,
    DidOpenTextDocumentParams, DidSaveTextDocumentParams, DocumentFormattingParams,
    DocumentHighlight, DocumentHighlightKind, DocumentHighlightParams, DocumentSymbol,
    DocumentSymbolParams, DocumentSymbolResponse, FileSystemWatcher, FoldingRange,
    FoldingRangeParams, FoldingRangeProviderCapability, GlobPattern, GotoDefinitionParams,
    GotoDefinitionResponse, Hover, HoverContents, HoverParams, HoverProviderCapability,
    ImplementationProviderCapability, InitializeParams, InitializeResult, InitializedParams,
    InlayHint, InlayHintParams, Location, MarkupContent, MarkupKind, MessageType, OneOf,
    ParameterInformation, ParameterLabel, Position, PrepareRenameResponse, Range, ReferenceParams,
    Registration, RenameOptions, RenameParams, SemanticTokens, SemanticTokensFullOptions,
    SemanticTokensOptions, SemanticTokensParams, SemanticTokensRangeParams,
    SemanticTokensRangeResult, SemanticTokensResult, SemanticTokensServerCapabilities,
    ServerCapabilities, ServerInfo, SignatureHelp, SignatureHelpOptions, SignatureHelpParams,
    SignatureInformation, TextDocumentContentChangeEvent, TextDocumentPositionParams,
    TextDocumentSyncCapability, TextDocumentSyncKind, TextEdit, Uri, WatchKind,
    WorkDoneProgressOptions, WorkspaceEdit, WorkspaceSymbolParams, WorkspaceSymbolResponse,
};
use tower_lsp_server::{Client, LanguageServer, LspService, Server};
use tree_sitter::Tree;

use crate::actions::compute_code_actions;
use crate::analysis::{analyze_document_async, list_package_imports, resolve_import_path};
use crate::cache::WorkspaceCache;
use crate::line_index::{apply_lsp_change, LineIndex};
use crate::semantics::{
    compact_snippet_completions, compute_inlay_hints, compute_semantic_tokens,
    compute_semantic_tokens_in_range, member_completions, resolve_callable_params,
    semantic_tokens_legend,
};
use crate::syntax::{
    active_call_at_position, builtin_hover, builtin_signature, collect_call_sites,
    collect_const_bindings, collect_identifier_occurrences, extract_folding_ranges,
    extract_imports, extract_symbols, flatten_symbols, import_string_at_position, is_simple_ident,
    member_access_at_position, parse_compact_incremental, word_at_position, word_range_at_position,
    CallSite, CompactImport, CompactSymbol, CompactSymbolKind, ConstBindingInfo,
    IdentifierOccurrence, COMPACT_KEYWORDS,
};
use crate::workspace::{
    collect_auto_import_candidates, find_circuit_implementations, find_incoming_calls,
    find_outgoing_calls, find_workspace_references, make_auto_import_edit,
    resolve_imported_symbols, search_workspace_symbols, symbol_to_call_hierarchy_item,
    ImportedSymbol, OpenBufferView,
};

const DEBOUNCE_MS: u64 = 200;

#[derive(Debug, Clone)]
struct DocumentState {
    text: String,
    content_hash: u64,
    index: LineIndex,
    tree: Option<Tree>,
    symbols: Vec<CompactSymbol>,
    folds: Vec<FoldingRange>,
    imports: Vec<CompactImport>,
    imported: Vec<ImportedSymbol>,
    occurrences: Vec<IdentifierOccurrence>,
    consts: Vec<ConstBindingInfo>,
    calls: Vec<CallSite>,
}

impl DocumentState {
    fn build(
        text: String,
        old_tree: Option<&Tree>,
        cache: &WorkspaceCache,
        source_path: Option<&Path>,
    ) -> Self {
        let content_hash = hash_str(&text);
        let index = LineIndex::new(&text);
        let tree = parse_compact_incremental(&text, old_tree);
        let (symbols, folds, imports, occurrences, consts, calls) = if let Some(t) = &tree {
            (
                extract_symbols(&text, &index, t),
                extract_folding_ranges(t),
                extract_imports(&text, &index, t),
                collect_identifier_occurrences(&text, &index, t),
                collect_const_bindings(&text, &index, t),
                collect_call_sites(&text, &index, t),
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

        let imported = source_path.map_or_default(|p| resolve_imported_symbols(cache, p, &imports));

        Self {
            text,
            content_hash,
            index,
            tree,
            symbols,
            folds,
            imports,
            imported,
            occurrences,
            consts,
            calls,
        }
    }

    /// Apply LSP incremental or full edits, updating the persistent Tree-sitter
    /// `Tree` in-place via `Tree::edit` before re-parsing.
    fn apply_changes(
        &mut self,
        changes: Vec<TextDocumentContentChangeEvent>,
        cache: &WorkspaceCache,
        source_path: Option<&Path>,
    ) {
        let mut text = std::mem::take(&mut self.text);
        let mut tree = self.tree.take();
        let mut index = std::mem::replace(&mut self.index, LineIndex::new(""));

        for change in changes {
            if let Some(input_edit) =
                apply_lsp_change(&mut text, &index, change.range, &change.text)
            {
                if let Some(t) = tree.as_mut() {
                    t.edit(&input_edit);
                }
            } else {
                tree = None;
            }
            index = LineIndex::new(&text);
        }

        *self = Self::build(text, tree.as_ref(), cache, source_path);
    }
}

fn hash_str(s: &str) -> u64 {
    let mut h = DefaultHasher::new();
    s.hash(&mut h);
    h.finish()
}

/// Moonproof Compact Language Server backend.
#[derive(Debug)]
pub struct Backend {
    client: Client,
    cache: Arc<WorkspaceCache>,
    documents: Arc<DashMap<Uri, DocumentState>>,
    diagnostics: Arc<DashMap<Uri, Vec<Diagnostic>>>,
    analyzed_hashes: Arc<DashMap<Uri, u64>>,
    pending_checks: Arc<DashMap<Uri, JoinHandle<()>>>,
    supports_dynamic_file_watch: AtomicBool,
}

impl Backend {
    #[must_use]
    pub fn new(client: Client) -> Self {
        Self {
            client,
            cache: Arc::new(WorkspaceCache::new()),
            documents: Arc::new(DashMap::new()),
            diagnostics: Arc::new(DashMap::new()),
            analyzed_hashes: Arc::new(DashMap::new()),
            pending_checks: Arc::new(DashMap::new()),
            supports_dynamic_file_watch: AtomicBool::new(false),
        }
    }

    fn open_buffer_views(&self) -> Vec<OpenBufferView> {
        self.documents
            .iter()
            .filter_map(|entry| {
                let path = uri_to_path(entry.key())?;
                Some(OpenBufferView {
                    uri: entry.key().clone(),
                    path,
                    symbols: entry.value().symbols.clone(),
                    occurrences: entry.value().occurrences.clone(),
                    calls: entry.value().calls.clone(),
                })
            })
            .collect()
    }

    fn schedule_analysis(&self, uri: Uri, debounce: Duration, force: bool) {
        if let Some((_, prev)) = self.pending_checks.remove(&uri) {
            prev.abort();
        }
        let client = self.client.clone();
        let cache = Arc::clone(&self.cache);
        let documents = Arc::clone(&self.documents);
        let diagnostics_store = Arc::clone(&self.diagnostics);
        let analyzed_hashes = Arc::clone(&self.analyzed_hashes);
        let uri_key = uri.clone();

        let handle = tokio::spawn(async move {
            if !debounce.is_zero() {
                tokio::time::sleep(debounce).await;
            }
            let Some((text, content_hash, index, symbols)) = documents.get(&uri).map(|d| {
                (
                    d.text.clone(),
                    d.content_hash,
                    d.index.clone(),
                    d.symbols.clone(),
                )
            }) else {
                return;
            };
            if !force
                && analyzed_hashes
                    .get(&uri)
                    .is_some_and(|h| *h == content_hash)
            {
                return;
            }
            let Some(path) = uri_to_path(&uri) else {
                return;
            };
            let project = cache.project_for(&path);
            let diags =
                analyze_document_async(uri.clone(), path, text, index, symbols, project).await;
            analyzed_hashes.insert(uri.clone(), content_hash);
            diagnostics_store.insert(uri.clone(), diags.clone());
            client.publish_diagnostics(uri, diags, None).await;
        });
        self.pending_checks.insert(uri_key, handle);
    }
}

#[allow(clippy::unused_async_trait_impl)]
impl LanguageServer for Backend {
    async fn initialize(&self, params: InitializeParams) -> LspResult<InitializeResult> {
        let dynamic_watch = params
            .capabilities
            .workspace
            .as_ref()
            .and_then(|w| w.did_change_watched_files)
            .and_then(|f| f.dynamic_registration)
            .unwrap_or(false);
        self.supports_dynamic_file_watch
            .store(dynamic_watch, Ordering::Relaxed);

        Ok(InitializeResult {
            capabilities: ServerCapabilities {
                text_document_sync: Some(TextDocumentSyncCapability::Kind(
                    TextDocumentSyncKind::INCREMENTAL,
                )),
                hover_provider: Some(HoverProviderCapability::Simple(true)),
                definition_provider: Some(OneOf::Left(true)),
                implementation_provider: Some(ImplementationProviderCapability::Simple(true)),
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
                            range: Some(true),
                            ..SemanticTokensOptions::default()
                        },
                    ),
                ),
                code_action_provider: Some(CodeActionProviderCapability::Simple(true)),
                rename_provider: Some(OneOf::Right(RenameOptions {
                    prepare_provider: Some(true),
                    work_done_progress_options: WorkDoneProgressOptions::default(),
                })),
                call_hierarchy_provider: Some(CallHierarchyServerCapability::Simple(true)),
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
        if self.supports_dynamic_file_watch.load(Ordering::Relaxed) {
            let watchers = [
                "**/moonproof.toml",
                "**/moonproof.lock",
                "**/.moonproof-profile",
                "**/*.compact",
            ]
            .into_iter()
            .map(|pattern| FileSystemWatcher {
                glob_pattern: GlobPattern::String(pattern.to_owned()),
                kind: Some(WatchKind::Create | WatchKind::Change | WatchKind::Delete),
            })
            .collect();

            if let Ok(options) =
                serde_json::to_value(DidChangeWatchedFilesRegistrationOptions { watchers })
            {
                let _ = self
                    .client
                    .register_capability(vec![Registration {
                        id: "moonproof-watch-files".to_owned(),
                        method: "workspace/didChangeWatchedFiles".to_owned(),
                        register_options: Some(options),
                    }])
                    .await;
            }
        }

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
            DocumentState::build(
                params.text_document.text,
                None,
                &self.cache,
                path.as_deref(),
            ),
        );
        self.schedule_analysis(uri, Duration::ZERO, true);
    }

    async fn did_change(&self, params: DidChangeTextDocumentParams) {
        let uri = params.text_document.uri;
        let path = uri_to_path(&uri);
        if let Some(mut doc) = self.documents.get_mut(&uri) {
            doc.apply_changes(params.content_changes, &self.cache, path.as_deref());
        } else if let Some(change) = params.content_changes.into_iter().last() {
            self.documents.insert(
                uri.clone(),
                DocumentState::build(change.text, None, &self.cache, path.as_deref()),
            );
        }
        self.schedule_analysis(uri, Duration::from_millis(DEBOUNCE_MS), false);
    }

    async fn did_save(&self, params: DidSaveTextDocumentParams) {
        let uri = params.text_document.uri;
        let path = uri_to_path(&uri);
        if let Some(p) = &path {
            self.cache.invalidate_path(p);
        }
        if let Some(text) = params.text {
            self.documents.insert(
                uri.clone(),
                DocumentState::build(text, None, &self.cache, path.as_deref()),
            );
        }
        self.schedule_analysis(uri, Duration::ZERO, true);
    }

    async fn did_close(&self, params: DidCloseTextDocumentParams) {
        let uri = params.text_document.uri;
        if let Some((_, prev)) = self.pending_checks.remove(&uri) {
            prev.abort();
        }
        self.documents.remove(&uri);
        self.diagnostics.remove(&uri);
        self.analyzed_hashes.remove(&uri);
        self.client.publish_diagnostics(uri, Vec::new(), None).await;
    }

    async fn did_change_watched_files(&self, params: DidChangeWatchedFilesParams) {
        for change in params.changes {
            if let Some(path) = uri_to_path(&change.uri) {
                self.cache.invalidate_path(&path);
            }
        }
        // Re-schedule open documents cleanly if manifest/deps changed.
        let open_uris: Vec<Uri> = self.documents.iter().map(|e| e.key().clone()).collect();
        for uri in open_uris {
            self.schedule_analysis(uri, Duration::from_millis(DEBOUNCE_MS), true);
        }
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
        let items = search_workspace_symbols(&self.cache, &seeds, &params.query);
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
        let Some(tree) = &doc.tree else {
            return Ok(None);
        };
        let data =
            compute_semantic_tokens(&doc.text, &doc.index, tree, &doc.symbols, &doc.imported);
        Ok(Some(SemanticTokensResult::Tokens(SemanticTokens {
            result_id: None,
            data,
        })))
    }

    async fn semantic_tokens_range(
        &self,
        params: SemanticTokensRangeParams,
    ) -> LspResult<Option<SemanticTokensRangeResult>> {
        let Some(doc) = self.documents.get(&params.text_document.uri) else {
            return Ok(None);
        };
        let Some(tree) = &doc.tree else {
            return Ok(None);
        };
        let data = compute_semantic_tokens_in_range(
            &doc.text,
            &doc.index,
            tree,
            &doc.symbols,
            &doc.imported,
            Some(params.range),
        );
        Ok(Some(SemanticTokensRangeResult::Tokens(SemanticTokens {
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
        drop(doc);

        if let Some(path) = uri_to_path(uri) {
            let open = self.open_buffer_views();
            let locs = find_workspace_references(&self.cache, &open, &path, &word, include_decl);
            return Ok(Some(locs));
        }

        let Some(doc) = self.documents.get(uri) else {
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
        let Some(old_name) = self
            .documents
            .get(uri)
            .and_then(|d| word_at_position(&d.text, &d.index, pos))
        else {
            return Ok(None);
        };
        if COMPACT_KEYWORDS.contains(&old_name.as_str()) {
            return Ok(None);
        }

        let locations = if let Some(path) = uri_to_path(uri) {
            let open = self.open_buffer_views();
            find_workspace_references(&self.cache, &open, &path, &old_name, true)
        } else if let Some(doc) = self.documents.get(uri) {
            doc.occurrences
                .iter()
                .filter(|o| o.name == old_name)
                .map(|o| Location::new(uri.clone(), o.range))
                .collect()
        } else {
            Vec::new()
        };

        if locations.is_empty() {
            return Ok(None);
        }

        let mut changes: HashMap<Uri, Vec<TextEdit>> = HashMap::new();
        for loc in locations {
            changes.entry(loc.uri).or_default().push(TextEdit {
                range: loc.range,
                new_text: new_name.to_owned(),
            });
        }
        Ok(Some(WorkspaceEdit {
            changes: Some(changes),
            ..WorkspaceEdit::default()
        }))
    }

    async fn prepare_call_hierarchy(
        &self,
        params: CallHierarchyPrepareParams,
    ) -> LspResult<Option<Vec<CallHierarchyItem>>> {
        let uri = &params.text_document_position_params.text_document.uri;
        let pos = params.text_document_position_params.position;
        let Some(doc) = self.documents.get(uri) else {
            return Ok(None);
        };
        let Some(word) = word_at_position(&doc.text, &doc.index, pos) else {
            return Ok(None);
        };

        let flat = flatten_symbols(&doc.symbols);
        if let Some(sym) = flat.iter().find(|s| {
            matches!(
                s.kind,
                CompactSymbolKind::Circuit
                    | CompactSymbolKind::Witness
                    | CompactSymbolKind::Constructor
            ) && s.name == word
        }) {
            return Ok(Some(vec![symbol_to_call_hierarchy_item(uri, sym)]));
        }
        Ok(None)
    }

    async fn incoming_calls(
        &self,
        params: CallHierarchyIncomingCallsParams,
    ) -> LspResult<Option<Vec<CallHierarchyIncomingCall>>> {
        let Some(path) = uri_to_path(&params.item.uri) else {
            return Ok(None);
        };
        let open = self.open_buffer_views();
        let calls = find_incoming_calls(&self.cache, &open, &path, &params.item.name);
        Ok(Some(calls))
    }

    async fn outgoing_calls(
        &self,
        params: CallHierarchyOutgoingCallsParams,
    ) -> LspResult<Option<Vec<CallHierarchyOutgoingCall>>> {
        let uri = &params.item.uri;
        let Some(doc) = self.documents.get(uri) else {
            return Ok(None);
        };
        let calls = find_outgoing_calls(
            uri,
            &doc.symbols,
            &doc.imported,
            &doc.calls,
            &params.item.name,
        );
        Ok(Some(calls))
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

        let flat = flatten_symbols(&doc.symbols);
        if let Some(sym) = flat.iter().find(|s| s.name == word) {
            let mut md = format!("```compact\n{}\n```", sym.signature);
            if let Some(doc_text) = &sym.doc_comment {
                md.push_str("\n\n");
                md.push_str(doc_text);
            }
            if sym.kind == CompactSymbolKind::Circuit && sym.exported {
                if let Some(path) = uri_to_path(uri) {
                    let hints = self.cache.profile_hints_for(&path);
                    if let Some(h) = hints.get(&sym.name) {
                        let warn = if h.cliff_warning {
                            " (near k-cliff!)"
                        } else {
                            ""
                        };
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
            let flat = flatten_symbols(&doc.symbols);
            if let Some(sym) = flat.iter().find(|s| s.name == word) {
                return Ok(Some(GotoDefinitionResponse::Scalar(Location::new(
                    uri.clone(),
                    sym.selection_range,
                ))));
            }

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

    async fn goto_implementation(
        &self,
        params: GotoDefinitionParams,
    ) -> LspResult<Option<GotoDefinitionResponse>> {
        let uri = &params.text_document_position_params.text_document.uri;
        let pos = params.text_document_position_params.position;
        let Some(word) = self
            .documents
            .get(uri)
            .and_then(|d| word_at_position(&d.text, &d.index, pos))
        else {
            return Ok(None);
        };

        // 1. Check prefixed imports first (`Ownable_initialize` -> `Ownable.compact`).
        if let Some(doc) = self.documents.get(uri) {
            if let Some(imp) = doc.imported.iter().find(|i| i.qualified_name == word) {
                if let Some(target_uri) = Uri::from_file_path(&imp.target_path) {
                    return Ok(Some(GotoDefinitionResponse::Scalar(Location::new(
                        target_uri,
                        imp.target_range,
                    ))));
                }
            }
        }

        // 2. Resolve matching exported `circuit` across all workspace contracts
        //    (e.g. `trustRegistry.isRevoked` -> `trust_registry.compact::isRevoked`).
        let Some(path) = uri_to_path(uri) else {
            return Ok(None);
        };
        let open = self.open_buffer_views();
        let impls = find_circuit_implementations(&self.cache, &open, &path, &word);
        if impls.is_empty() {
            Ok(None)
        } else if impls.len() == 1 {
            Ok(Some(GotoDefinitionResponse::Scalar(impls[0].clone())))
        } else {
            Ok(Some(GotoDefinitionResponse::Array(impls)))
        }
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

        // Context 2: `receiver.<partial>` -> smart ADT / Struct / Enum / Contract dot-completion.
        let flat = flatten_symbols(&doc.symbols);
        if let Some(member_ctx) = member_access_at_position(&doc.text, &doc.index, pos) {
            let items = member_completions(&member_ctx.receiver, &flat, &doc.consts);
            if !items.is_empty() {
                return Ok(Some(CompletionResponse::Array(items)));
            }
        }

        // Context 3: local symbols + imported symbols + auto-import candidates + snippets + keywords.
        let mut items =
            Vec::with_capacity(flat.len() + doc.imported.len() + COMPACT_KEYWORDS.len() + 16);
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
        if let Some(path) = uri_to_path(uri) {
            for cand in collect_auto_import_candidates(&self.cache, &path, &doc.imports) {
                let edit = make_auto_import_edit(&doc.text, &cand.module_path, &cand.prefix);
                items.push(CompletionItem {
                    label: cand.qualified_name,
                    kind: Some(symbol_completion_kind(cand.kind)),
                    detail: Some(format!("auto-import \"{}\"", cand.module_path)),
                    additional_text_edits: Some(vec![edit]),
                    ..CompletionItem::default()
                });
            }
        }
        items.extend(compact_snippet_completions());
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
        let hints = uri_to_path(uri).map_or_default(|p| self.cache.profile_hints_for(&p));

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
        PartialResultParams, ReferenceContext, TextDocumentIdentifier, TextDocumentItem,
        VersionedTextDocumentIdentifier, WorkDoneProgressParams,
    };

    #[tokio::test]
    #[allow(clippy::too_many_lines)]
    async fn lsp_incremental_edit_cross_file_impl_call_hierarchy_and_auto_import() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        std::fs::write(root.join("moonproof.toml"), "[project]\nname = \"demo\"\n").unwrap();

        let oz = root.join(".moonproof/deps/openzeppelin/security");
        std::fs::create_dir_all(&oz).unwrap();
        std::fs::write(
            oz.join("Pausable.compact"),
            "\
pragma language_version >= 0.28;
module Pausable {
  import CompactStandardLibrary;
  export circuit assertNotPaused(): [] { assert(true, \"ok\"); }
}
",
        )
        .unwrap();

        let trust_path = root.join("contracts/trust_registry.compact");
        std::fs::create_dir_all(trust_path.parent().unwrap()).unwrap();
        std::fs::write(
            &trust_path,
            "\
pragma language_version >= 0.28;
import CompactStandardLibrary;
export circuit isRevoked(rootHash: Bytes<32>): Boolean { return false; }
",
        )
        .unwrap();

        let id_path = root.join("contracts/identity_registry.compact");
        let text = "\
pragma language_version >= 0.28;
import CompactStandardLibrary;
contract TrustRegistry { circuit isRevoked(rootHash: Bytes<32>): Boolean; }
export ledger trustRegistry: TrustRegistry;
witness ownerKey(): Bytes<32>;
export circuit register(h: Bytes<32>): [] {
  const k = ownerKey();
  assert(!trustRegistry.isRevoked(h), \"revoked\");
}
";
        std::fs::write(&id_path, text).unwrap();
        let id_uri = Uri::from_file_path(&id_path).unwrap();

        let (service, _socket) = LspService::new(Backend::new);
        let backend = service.inner();

        let init = backend
            .initialize(InitializeParams::default())
            .await
            .expect("initialize");
        assert_eq!(
            init.capabilities.text_document_sync,
            Some(TextDocumentSyncCapability::Kind(
                TextDocumentSyncKind::INCREMENTAL
            ))
        );
        assert!(init.capabilities.implementation_provider.is_some());
        assert!(init.capabilities.call_hierarchy_provider.is_some());

        backend
            .did_open(DidOpenTextDocumentParams {
                text_document: TextDocumentItem {
                    uri: id_uri.clone(),
                    language_id: "compact".into(),
                    version: 1,
                    text: text.into(),
                },
            })
            .await;

        // 1. Go-to-Implementation on `trustRegistry.isRevoked` jumps to `trust_registry.compact`!
        let impl_res = backend
            .goto_implementation(GotoDefinitionParams {
                text_document_position_params: TextDocumentPositionParams {
                    text_document: TextDocumentIdentifier {
                        uri: id_uri.clone(),
                    },
                    position: Position::new(7, 26),
                },
                work_done_progress_params: WorkDoneProgressParams::default(),
                partial_result_params: PartialResultParams::default(),
            })
            .await
            .unwrap()
            .expect("implementation location");
        let GotoDefinitionResponse::Scalar(loc) = impl_res else {
            panic!()
        };
        assert!(loc
            .uri
            .to_file_path()
            .unwrap()
            .ends_with("trust_registry.compact"));

        // 2. Cross-file references for `isRevoked` finds BOTH files!
        let refs = backend
            .references(ReferenceParams {
                text_document_position: TextDocumentPositionParams {
                    text_document: TextDocumentIdentifier {
                        uri: id_uri.clone(),
                    },
                    position: Position::new(7, 26),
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
        assert!(refs.len() >= 3, "expected cross-file refs, got {refs:?}");

        // 3. Call Hierarchy: incomingCalls on `ownerKey` finds `register`!
        let prepared = backend
            .prepare_call_hierarchy(CallHierarchyPrepareParams {
                text_document_position_params: TextDocumentPositionParams {
                    text_document: TextDocumentIdentifier {
                        uri: id_uri.clone(),
                    },
                    position: Position::new(4, 10),
                },
                work_done_progress_params: WorkDoneProgressParams::default(),
            })
            .await
            .unwrap()
            .unwrap();
        assert_eq!(prepared[0].name, "ownerKey");
        let incoming = backend
            .incoming_calls(CallHierarchyIncomingCallsParams {
                item: prepared[0].clone(),
                work_done_progress_params: WorkDoneProgressParams::default(),
                partial_result_params: PartialResultParams::default(),
            })
            .await
            .unwrap()
            .unwrap();
        assert_eq!(incoming.len(), 1);
        assert_eq!(incoming[0].from.name, "register");

        // 4. Incremental edit via `TextDocumentContentChangeEvent` with Range
        backend
            .did_change(DidChangeTextDocumentParams {
                text_document: VersionedTextDocumentIdentifier {
                    uri: id_uri.clone(),
                    version: 2,
                },
                content_changes: vec![TextDocumentContentChangeEvent {
                    range: Some(Range::new(Position::new(5, 15), Position::new(5, 23))),
                    range_length: None,
                    text: "registerV2".into(),
                }],
            })
            .await;
        let doc = backend.documents.get(&id_uri).unwrap();
        assert!(doc.symbols.iter().any(|s| s.name == "registerV2"));
        drop(doc);

        // 5. Semantic tokens range
        let sem_range = backend
            .semantic_tokens_range(SemanticTokensRangeParams {
                text_document: TextDocumentIdentifier {
                    uri: id_uri.clone(),
                },
                range: Range::new(Position::new(4, 0), Position::new(7, 0)),
                work_done_progress_params: WorkDoneProgressParams::default(),
                partial_result_params: PartialResultParams::default(),
            })
            .await
            .unwrap()
            .unwrap();
        let SemanticTokensRangeResult::Tokens(t) = sem_range else {
            panic!()
        };
        assert_ne!(t.data.len(), 0);

        // 6. Auto-import completion for `Pausable_assertNotPaused` carries `additional_text_edits`
        let comp = backend
            .completion(CompletionParams {
                text_document_position: TextDocumentPositionParams {
                    text_document: TextDocumentIdentifier {
                        uri: id_uri.clone(),
                    },
                    position: Position::new(6, 2),
                },
                work_done_progress_params: WorkDoneProgressParams::default(),
                partial_result_params: PartialResultParams::default(),
                context: None,
            })
            .await
            .unwrap()
            .unwrap();
        let CompletionResponse::Array(items) = comp else {
            panic!()
        };
        let auto_item = items
            .iter()
            .find(|i| i.label == "Pausable_assertNotPaused")
            .expect("auto-import item");
        assert!(auto_item.additional_text_edits.is_some());

        backend.shutdown().await.unwrap();
    }
}
