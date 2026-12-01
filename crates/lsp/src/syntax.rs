//! Rich `tree-sitter-compact` CST analyzer: hierarchical symbols with typed
//! signatures, prefixed imports, AST identifier occurrences, call-site &
//! member-access analysis, `const` bindings, diagnostic span snapping, and
//! Compact standard-library documentation.

use tower_lsp_server::ls_types::{FoldingRange, FoldingRangeKind, Position, Range, SymbolKind};
use tree_sitter::{Node, Parser, Tree};

use crate::line_index::LineIndex;

/// One parameter of a circuit, witness, constructor, or external contract method.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParamInfo {
    pub name: String,
    pub ty: String,
}

/// One declaration (possibly with nested members) extracted from a Compact CST.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompactSymbol {
    pub name: String,
    pub kind: CompactSymbolKind,
    pub exported: bool,
    pub pure: bool,
    pub sealed: bool,
    pub full_range: Range,
    pub selection_range: Range,
    pub signature: String,
    pub params: Vec<ParamInfo>,
    pub return_type: Option<String>,
    pub field_type: Option<String>,
    pub doc_comment: Option<String>,
    pub children: Vec<CompactSymbol>,
}

/// Compact declaration categories mapped onto LSP `SymbolKind`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompactSymbolKind {
    Circuit,
    Witness,
    Ledger,
    Struct,
    StructField,
    Enum,
    EnumVariant,
    TypeAlias,
    Module,
    Contract,
    Constructor,
}

impl CompactSymbolKind {
    #[must_use]
    pub const fn lsp_kind(self) -> SymbolKind {
        match self {
            Self::Circuit => SymbolKind::FUNCTION,
            Self::Witness => SymbolKind::INTERFACE,
            Self::Ledger => SymbolKind::VARIABLE,
            Self::Struct => SymbolKind::STRUCT,
            Self::StructField => SymbolKind::FIELD,
            Self::Enum => SymbolKind::ENUM,
            Self::EnumVariant => SymbolKind::ENUM_MEMBER,
            Self::TypeAlias => SymbolKind::TYPE_PARAMETER,
            Self::Module => SymbolKind::MODULE,
            Self::Contract => SymbolKind::CLASS,
            Self::Constructor => SymbolKind::CONSTRUCTOR,
        }
    }

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Circuit => "circuit",
            Self::Witness => "witness",
            Self::Ledger => "ledger",
            Self::Struct => "struct",
            Self::StructField => "field",
            Self::Enum => "enum",
            Self::EnumVariant => "variant",
            Self::TypeAlias => "type",
            Self::Module => "module",
            Self::Contract => "contract",
            Self::Constructor => "constructor",
        }
    }
}

/// One `import ...` declaration extracted from the CST.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompactImport {
    /// Module name (`CompactStandardLibrary`) or unquoted file path (`"openzeppelin/access/Ownable"`).
    pub module_path: String,
    /// True when imported via quoted path (`import "..."`).
    pub is_file: bool,
    /// Optional `prefix Foo_` qualifier.
    pub prefix: Option<String>,
    /// Range of the module path token.
    pub range: Range,
}

/// One AST identifier occurrence (guaranteed outside comments & string literals).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IdentifierOccurrence {
    pub name: String,
    pub range: Range,
    pub is_write: bool,
}

/// One call site in the AST (`callee(arg0, arg1, ...)` or `recv.method(arg0, ...)`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CallSite {
    pub callee: String,
    pub receiver: Option<String>,
    pub arg_ranges: Vec<Range>,
    pub arg_texts: Vec<String>,
    pub call_range: Range,
}

/// Active call context for `textDocument/signatureHelp`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActiveCallContext {
    pub callee: String,
    pub receiver: Option<String>,
    pub active_parameter: u32,
}

/// One `const x [: T] = expr;` binding extracted from the CST (for type inlay hints
/// and local variable type inference).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConstBindingInfo {
    pub name: String,
    pub name_range: Range,
    pub explicit_type: Option<String>,
    pub value_expr: String,
    pub scope_range: Range,
}

/// Member-access receiver immediately before `.` at cursor (`receiver.<partial>`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemberAccessContext {
    pub receiver: String,
    pub partial_member: String,
}

/// Parse a Compact source buffer with `tree-sitter-compact`.
#[must_use]
pub fn parse_compact(source: &str) -> Option<Tree> {
    parse_compact_incremental(source, None)
}

/// Incrementally re-parse `source` reusing `old_tree` (after `old_tree.edit(...)`)
/// for sub-millisecond keystroke updates.
#[must_use]
pub fn parse_compact_incremental(source: &str, old_tree: Option<&Tree>) -> Option<Tree> {
    let mut parser = Parser::new();
    let lang = tree_sitter_compact::LANGUAGE.into();
    parser.set_language(&lang).ok()?;
    parser.parse(source, old_tree)
}

/// Extract hierarchical declarations from a Compact CST with exact UTF-16 ranges.
#[must_use]
pub fn extract_symbols(source: &str, index: &LineIndex, tree: &Tree) -> Vec<CompactSymbol> {
    let mut out = Vec::new();
    collect_top_level_symbols(source, index, tree.root_node(), &mut out);
    out
}

/// Flatten a hierarchical symbol list into all symbols (parents + children).
#[must_use]
pub fn flatten_symbols(symbols: &[CompactSymbol]) -> Vec<&CompactSymbol> {
    fn visit<'a>(list: &'a [CompactSymbol], out: &mut Vec<&'a CompactSymbol>) {
        for sym in list {
            out.push(sym);
            visit(&sym.children, out);
        }
    }
    let mut out = Vec::new();
    visit(symbols, &mut out);
    out
}

fn collect_top_level_symbols(
    source: &str,
    index: &LineIndex,
    node: Node<'_>,
    out: &mut Vec<CompactSymbol>,
) {
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        if let Some(sym) = build_decl_symbol(source, index, child) {
            out.push(sym);
        } else if child.is_named()
            && !matches!(child.kind(), "block" | "comment" | "idecl" | "pragma")
        {
            collect_top_level_symbols(source, index, child, out);
        }
    }
}

fn build_decl_symbol(source: &str, index: &LineIndex, node: Node<'_>) -> Option<CompactSymbol> {
    let kind = match node.kind() {
        "cdefn" | "ecdecl_circuit" => CompactSymbolKind::Circuit,
        "wdecl" => CompactSymbolKind::Witness,
        "ldecl" => CompactSymbolKind::Ledger,
        "struct" => CompactSymbolKind::Struct,
        "enumdef" => CompactSymbolKind::Enum,
        "type_alias_declaration" => CompactSymbolKind::TypeAlias,
        "mdefn" => CompactSymbolKind::Module,
        "ecdecl" => CompactSymbolKind::Contract,
        "lconstructor" => CompactSymbolKind::Constructor,
        _ => return None,
    };

    let full_range = index.node_range(source, node);
    let raw_text = node.utf8_text(source.as_bytes()).ok()?;
    let exported = node.child_by_field_name("export").is_some()
        || raw_text.trim_start().starts_with("export ");
    let pure = node.child_by_field_name("pure").is_some();
    let sealed = node.child_by_field_name("sealed").is_some();

    let (name, selection_range) = if kind == CompactSymbolKind::Constructor {
        (
            "constructor".to_owned(),
            Range::new(
                full_range.start,
                Position::new(full_range.start.line, full_range.start.character + 11),
            ),
        )
    } else {
        let ident = find_declaration_name(node)?;
        let text = ident.utf8_text(source.as_bytes()).ok()?.to_owned();
        (text, index.node_range(source, ident))
    };

    let params = match kind {
        CompactSymbolKind::Circuit | CompactSymbolKind::Constructor => {
            extract_params(source, node, &["parg", "arg"])
        }
        CompactSymbolKind::Witness => extract_params(source, node, &["arg"]),
        _ => Vec::new(),
    };

    let return_type = match kind {
        CompactSymbolKind::Circuit | CompactSymbolKind::Witness => node
            .child_by_field_name("type")
            .and_then(|n| n.utf8_text(source.as_bytes()).ok())
            .map(normalize_ws),
        _ => None,
    };

    let field_type = match kind {
        CompactSymbolKind::Ledger | CompactSymbolKind::TypeAlias => node
            .child_by_field_name("type")
            .and_then(|n| n.utf8_text(source.as_bytes()).ok())
            .map(normalize_ws),
        _ => None,
    };

    let children = extract_children(source, index, node, kind);
    let signature = extract_signature_header(raw_text);
    let doc_comment = extract_preceding_doc_comment(source, full_range.start.line);

    Some(CompactSymbol {
        name,
        kind,
        exported,
        pure,
        sealed,
        full_range,
        selection_range,
        signature,
        params,
        return_type,
        field_type,
        doc_comment,
        children,
    })
}

fn extract_children(
    source: &str,
    index: &LineIndex,
    node: Node<'_>,
    parent_kind: CompactSymbolKind,
) -> Vec<CompactSymbol> {
    let mut children = Vec::new();
    match parent_kind {
        CompactSymbolKind::Module => {
            let mut cursor = node.walk();
            for child in node.children(&mut cursor) {
                if let Some(sym) = build_decl_symbol(source, index, child) {
                    children.push(sym);
                }
            }
        }
        CompactSymbolKind::Contract => {
            let mut cursor = node.walk();
            for child in node.children(&mut cursor) {
                if child.kind() == "ecdecl_circuit" {
                    if let Some(sym) = build_decl_symbol(source, index, child) {
                        children.push(sym);
                    }
                } else if child.is_named() {
                    let mut inner = child.walk();
                    for sub in child.children(&mut inner) {
                        if sub.kind() == "ecdecl_circuit" {
                            if let Some(sym) = build_decl_symbol(source, index, sub) {
                                children.push(sym);
                            }
                        }
                    }
                }
            }
        }
        CompactSymbolKind::Struct => {
            collect_struct_fields(source, index, node, &mut children);
        }
        CompactSymbolKind::Enum => {
            let mut cursor = node.walk();
            for child in node.children(&mut cursor) {
                if child.kind() == "id" {
                    if let Ok(name) = child.utf8_text(source.as_bytes()) {
                        let range = index.node_range(source, child);
                        children.push(CompactSymbol {
                            name: name.to_owned(),
                            kind: CompactSymbolKind::EnumVariant,
                            exported: false,
                            pure: false,
                            sealed: false,
                            full_range: range,
                            selection_range: range,
                            signature: name.to_owned(),
                            params: Vec::new(),
                            return_type: None,
                            field_type: None,
                            doc_comment: None,
                            children: Vec::new(),
                        });
                    }
                }
            }
        }
        _ => {}
    }
    children
}

fn collect_struct_fields(
    source: &str,
    index: &LineIndex,
    node: Node<'_>,
    out: &mut Vec<CompactSymbol>,
) {
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        if child.kind() == "arg" {
            let Some(id_node) = child.child_by_field_name("id") else {
                continue;
            };
            let Ok(name) = id_node.utf8_text(source.as_bytes()) else {
                continue;
            };
            let ty = child
                .child_by_field_name("type")
                .and_then(|t| t.utf8_text(source.as_bytes()).ok())
                .map(normalize_ws);
            let full_range = index.node_range(source, child);
            let selection_range = index.node_range(source, id_node);
            let signature = ty
                .as_deref()
                .map_or_else(|| name.to_owned(), |t| format!("{name}: {t}"));
            out.push(CompactSymbol {
                name: name.to_owned(),
                kind: CompactSymbolKind::StructField,
                exported: false,
                pure: false,
                sealed: false,
                full_range,
                selection_range,
                signature,
                params: Vec::new(),
                return_type: None,
                field_type: ty,
                doc_comment: None,
                children: Vec::new(),
            });
        } else if child.is_named() {
            collect_struct_fields(source, index, child, out);
        }
    }
}

fn extract_params(source: &str, node: Node<'_>, param_kinds: &[&str]) -> Vec<ParamInfo> {
    let mut out = Vec::new();
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        if param_kinds.contains(&child.kind()) {
            let name = child
                .child_by_field_name("pattern")
                .or_else(|| child.child_by_field_name("id"))
                .and_then(|n| n.utf8_text(source.as_bytes()).ok())
                .map(normalize_ws);
            let ty = child
                .child_by_field_name("type")
                .and_then(|n| n.utf8_text(source.as_bytes()).ok())
                .map(normalize_ws);
            if let (Some(name), Some(ty)) = (name, ty) {
                out.push(ParamInfo { name, ty });
            }
        }
    }
    out
}

fn find_declaration_name(node: Node<'_>) -> Option<Node<'_>> {
    if let Some(named) = node
        .child_by_field_name("name")
        .or_else(|| node.child_by_field_name("id"))
    {
        return Some(named);
    }
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        if !child.is_named() {
            continue;
        }
        if matches!(
            child.kind(),
            "function_name"
                | "struct_name"
                | "enum_name"
                | "module_name"
                | "contract_name"
                | "type_name"
                | "id"
                | "identifier"
        ) {
            return Some(child);
        }
    }
    None
}

fn normalize_ws(raw: &str) -> String {
    raw.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn extract_signature_header(raw: &str) -> String {
    let header = raw.split('{').next().unwrap_or(raw).trim();
    header.lines().map(str::trim).collect::<Vec<_>>().join(" ")
}

fn extract_preceding_doc_comment(source: &str, start_line: u32) -> Option<String> {
    if start_line == 0 {
        return None;
    }
    let lines: Vec<&str> = source.lines().collect();
    let mut idx = usize::try_from(start_line).unwrap_or(0).min(lines.len());
    let mut collected = Vec::new();
    while idx > 0 {
        idx -= 1;
        let trimmed = lines[idx].trim();
        if let Some(rest) = trimmed.strip_prefix("//") {
            collected.push(rest.trim_start_matches('/').trim());
        } else if trimmed.starts_with('*') || trimmed.starts_with("/*") || trimmed.ends_with("*/") {
            let cleaned = trimmed
                .trim_start_matches("/**")
                .trim_start_matches("/*")
                .trim_end_matches("*/")
                .trim_start_matches('*')
                .trim();
            if !cleaned.is_empty() {
                collected.push(cleaned);
            }
        } else {
            break;
        }
    }
    if collected.is_empty() {
        return None;
    }
    collected.reverse();
    Some(collected.join("\n"))
}

/// Extract all `import ...` declarations (including optional `prefix Foo_`).
#[must_use]
pub fn extract_imports(source: &str, index: &LineIndex, tree: &Tree) -> Vec<CompactImport> {
    let mut out = Vec::new();
    collect_imports(source, index, tree.root_node(), &mut out);
    out
}

fn collect_imports(source: &str, index: &LineIndex, node: Node<'_>, out: &mut Vec<CompactImport>) {
    if node.kind() == "idecl" {
        let prefix = node
            .child_by_field_name("prefix")
            .and_then(|p| p.child_by_field_name("id"))
            .and_then(|id| id.utf8_text(source.as_bytes()).ok())
            .map(str::to_owned);

        if let Some(import_name) = node.child_by_field_name("id") {
            let mut cursor = import_name.walk();
            for child in import_name.children(&mut cursor) {
                if let Ok(text) = child.utf8_text(source.as_bytes()) {
                    let trimmed = text.trim();
                    if child.kind() == "file"
                        && trimmed.len() >= 2
                        && trimmed.starts_with('"')
                        && trimmed.ends_with('"')
                    {
                        out.push(CompactImport {
                            module_path: trimmed[1..trimmed.len() - 1].to_owned(),
                            is_file: true,
                            prefix: prefix.clone(),
                            range: index.node_range(source, child),
                        });
                    } else if child.kind() == "id" && !trimmed.is_empty() {
                        out.push(CompactImport {
                            module_path: trimmed.to_owned(),
                            is_file: false,
                            prefix: prefix.clone(),
                            range: index.node_range(source, child),
                        });
                    }
                }
            }
        }
    }
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        collect_imports(source, index, child, out);
    }
}

/// Compute LSP folding ranges from multi-line CST nodes.
#[must_use]
pub fn extract_folding_ranges(tree: &Tree) -> Vec<FoldingRange> {
    let mut out = Vec::new();
    collect_folds(tree.root_node(), &mut out);
    out
}

fn collect_folds(node: Node<'_>, out: &mut Vec<FoldingRange>) {
    let start_line = u32::try_from(node.start_position().row).unwrap_or(u32::MAX);
    let end_line = u32::try_from(node.end_position().row).unwrap_or(u32::MAX);
    if end_line > start_line {
        let k = node.kind();
        let fold_kind = if k.contains("comment") {
            Some(FoldingRangeKind::Comment)
        } else if k == "idecl" {
            Some(FoldingRangeKind::Imports)
        } else if matches!(
            k,
            "block" | "cdefn" | "enumdef" | "struct" | "mdefn" | "ecdecl" | "lconstructor"
        ) {
            Some(FoldingRangeKind::Region)
        } else {
            None
        };
        if let Some(kind) = fold_kind {
            out.push(FoldingRange {
                start_line,
                start_character: None,
                end_line,
                end_character: None,
                kind: Some(kind),
                collapsed_text: None,
            });
        }
    }
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        collect_folds(child, out);
    }
}

/// Collect all AST identifier occurrences (outside comments/strings) for
/// `documentHighlight`, `references`, and safe `rename`.
#[must_use]
pub fn collect_identifier_occurrences(
    source: &str,
    index: &LineIndex,
    tree: &Tree,
) -> Vec<IdentifierOccurrence> {
    let mut out = Vec::new();
    walk_identifiers(source, index, tree.root_node(), &mut out);
    out
}

fn walk_identifiers(
    source: &str,
    index: &LineIndex,
    node: Node<'_>,
    out: &mut Vec<IdentifierOccurrence>,
) {
    let k = node.kind();
    if matches!(
        k,
        "id" | "function_name"
            | "struct_name"
            | "enum_name"
            | "module_name"
            | "contract_name"
            | "type_name"
            | "tvar_name"
    ) {
        if let Ok(name) = node.utf8_text(source.as_bytes()) {
            let is_write = node.parent().is_some_and(|p| {
                matches!(
                    p.kind(),
                    "cdefn"
                        | "wdecl"
                        | "ldecl"
                        | "struct"
                        | "enumdef"
                        | "mdefn"
                        | "ecdecl"
                        | "ecdecl_circuit"
                        | "type_alias_declaration"
                        | "pattern"
                        | "arg"
                        | "assign_expr"
                )
            });
            out.push(IdentifierOccurrence {
                name: name.to_owned(),
                range: index.node_range(source, node),
                is_write,
            });
        }
        return;
    }
    if matches!(k, "comment" | "str" | "file") {
        return;
    }
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        walk_identifiers(source, index, child, out);
    }
}

/// Collect all `const` bindings in the document for type inference & inlay hints.
#[must_use]
pub fn collect_const_bindings(
    source: &str,
    index: &LineIndex,
    tree: &Tree,
) -> Vec<ConstBindingInfo> {
    let mut out = Vec::new();
    walk_const_bindings(source, index, tree.root_node(), &mut out);
    out
}

fn walk_const_bindings(
    source: &str,
    index: &LineIndex,
    node: Node<'_>,
    out: &mut Vec<ConstBindingInfo>,
) {
    if node.kind() == "const_binding" {
        if let (Some(pat), Some(val)) = (
            node.child_by_field_name("pattern"),
            node.child_by_field_name("value"),
        ) {
            if let (Ok(name), Ok(value_expr)) = (
                pat.utf8_text(source.as_bytes()),
                val.utf8_text(source.as_bytes()),
            ) {
                let trimmed = name.trim();
                if is_simple_ident(trimmed) {
                    let explicit_type = node
                        .child_by_field_name("type")
                        .and_then(|t| t.utf8_text(source.as_bytes()).ok())
                        .map(normalize_ws);
                    let scope_range = enclosing_block_range(source, index, node);
                    out.push(ConstBindingInfo {
                        name: trimmed.to_owned(),
                        name_range: index.node_range(source, pat),
                        explicit_type,
                        value_expr: normalize_ws(value_expr),
                        scope_range,
                    });
                }
            }
        }
    }
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        walk_const_bindings(source, index, child, out);
    }
}

fn enclosing_block_range(source: &str, index: &LineIndex, mut node: Node<'_>) -> Range {
    while let Some(parent) = node.parent() {
        if matches!(parent.kind(), "block" | "cdefn" | "lconstructor") {
            return index.node_range(source, parent);
        }
        node = parent;
    }
    index.full_range(source)
}

/// Collect all function and member call sites in the document (for parameter inlay hints).
#[must_use]
pub fn collect_call_sites(source: &str, index: &LineIndex, tree: &Tree) -> Vec<CallSite> {
    let mut out = Vec::new();
    walk_call_sites(source, index, tree.root_node(), &mut out);
    out
}

fn walk_call_sites(source: &str, index: &LineIndex, node: Node<'_>, out: &mut Vec<CallSite>) {
    match node.kind() {
        "function_call_term" => {
            if let Some(fun) = node.child_by_field_name("fun") {
                if let Ok(fun_text) = fun.utf8_text(source.as_bytes()) {
                    let callee = fun_text.split('<').next().unwrap_or(fun_text).trim();
                    if is_simple_ident(callee) {
                        let (arg_ranges, arg_texts) = extract_call_args(source, index, node);
                        out.push(CallSite {
                            callee: callee.to_owned(),
                            receiver: None,
                            arg_ranges,
                            arg_texts,
                            call_range: index.node_range(source, node),
                        });
                    }
                }
            }
        }
        "member_access_expr" => {
            let has_parens = node
                .utf8_text(source.as_bytes())
                .is_ok_and(|t| t.contains('('));
            if has_parens {
                if let (Some(base), Some(member)) = (
                    node.child_by_field_name("base"),
                    node.child_by_field_name("member"),
                ) {
                    if let (Ok(base_t), Ok(mem_t)) = (
                        base.utf8_text(source.as_bytes()),
                        member.utf8_text(source.as_bytes()),
                    ) {
                        let (arg_ranges, arg_texts) = extract_call_args(source, index, node);
                        out.push(CallSite {
                            callee: mem_t.trim().to_owned(),
                            receiver: Some(base_t.trim().to_owned()),
                            arg_ranges,
                            arg_texts,
                            call_range: index.node_range(source, node),
                        });
                    }
                }
            }
        }
        _ => {}
    }
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        walk_call_sites(source, index, child, out);
    }
}

fn extract_call_args(
    source: &str,
    index: &LineIndex,
    call_node: Node<'_>,
) -> (Vec<Range>, Vec<String>) {
    let mut ranges = Vec::new();
    let mut texts = Vec::new();
    let mut cursor = call_node.walk();
    for child in call_node.children(&mut cursor) {
        if child.kind() == "expr" {
            if let Ok(t) = child.utf8_text(source.as_bytes()) {
                ranges.push(index.node_range(source, child));
                texts.push(t.trim().to_owned());
            }
        }
    }
    (ranges, texts)
}

/// Detect the innermost call expression `callee(arg0, arg1, |)` around `position`
/// (works even on incomplete, mid-typing calls before the closing `)` exists!).
#[must_use]
pub fn active_call_at_position(
    source: &str,
    index: &LineIndex,
    position: Position,
) -> Option<ActiveCallContext> {
    let byte_pos = index.offset(source, position)?;
    let prefix = source.get(..byte_pos)?;
    let bytes = prefix.as_bytes();

    let mut depth = 0i32;
    let mut active_param = 0u32;
    let mut open_paren = None;
    let mut in_string = false;

    let mut i = bytes.len();
    while i > 0 {
        i -= 1;
        let b = bytes[i];
        if b == b'"' && (i == 0 || bytes[i - 1] != b'\\') {
            in_string = !in_string;
            continue;
        }
        if in_string {
            continue;
        }
        match b {
            b')' | b']' | b'}' => depth += 1,
            b'[' | b'{' => {
                if depth == 0 {
                    return None;
                }
                depth -= 1;
            }
            b'(' => {
                if depth == 0 {
                    open_paren = Some(i);
                    break;
                }
                depth -= 1;
            }
            b',' if depth == 0 => active_param = active_param.saturating_add(1),
            _ => {}
        }
    }

    let open = open_paren?;
    // Walk backwards from `open` skipping whitespace and optional `<...>` generic args.
    let mut end = open;
    while end > 0 && bytes[end - 1].is_ascii_whitespace() {
        end -= 1;
    }
    if end > 0 && bytes[end - 1] == b'>' {
        let mut gdepth = 0i32;
        while end > 0 {
            end -= 1;
            match bytes[end] {
                b'>' => gdepth += 1,
                b'<' => {
                    gdepth -= 1;
                    if gdepth == 0 {
                        break;
                    }
                }
                _ => {}
            }
        }
        while end > 0 && bytes[end - 1].is_ascii_whitespace() {
            end -= 1;
        }
    }

    let mut start = end;
    while start > 0 && is_ident_byte(bytes[start - 1]) {
        start -= 1;
    }
    if start == end {
        return None;
    }
    let callee = prefix[start..end].to_owned();
    if matches!(callee.as_str(), "if" | "for" | "return" | "while") {
        return None;
    }

    // Check for optional `receiver.callee(`
    let mut dot_pos = start;
    while dot_pos > 0 && bytes[dot_pos - 1].is_ascii_whitespace() {
        dot_pos -= 1;
    }
    let receiver = if dot_pos > 0 && bytes[dot_pos - 1] == b'.' {
        let mut recv_end = dot_pos - 1;
        while recv_end > 0 && bytes[recv_end - 1].is_ascii_whitespace() {
            recv_end -= 1;
        }
        let mut recv_start = recv_end;
        while recv_start > 0 && is_ident_byte(bytes[recv_start - 1]) {
            recv_start -= 1;
        }
        (recv_start < recv_end).then(|| prefix[recv_start..recv_end].to_owned())
    } else {
        None
    };

    Some(ActiveCallContext {
        callee,
        receiver,
        active_parameter: active_param,
    })
}

/// Detect `receiver.<partial>` right before `position` for smart dot-completion.
#[must_use]
pub fn member_access_at_position(
    source: &str,
    index: &LineIndex,
    position: Position,
) -> Option<MemberAccessContext> {
    let byte_pos = index.offset(source, position)?;
    let prefix = source.get(..byte_pos)?;
    let bytes = prefix.as_bytes();

    let mut mem_start = bytes.len();
    while mem_start > 0 && is_ident_byte(bytes[mem_start - 1]) {
        mem_start -= 1;
    }
    let partial_member = prefix[mem_start..].to_owned();

    let mut dot = mem_start;
    while dot > 0 && bytes[dot - 1].is_ascii_whitespace() {
        dot -= 1;
    }
    if dot == 0 || bytes[dot - 1] != b'.' {
        return None;
    }

    let mut recv_end = dot - 1;
    while recv_end > 0 && bytes[recv_end - 1].is_ascii_whitespace() {
        recv_end -= 1;
    }
    let mut recv_start = recv_end;
    while recv_start > 0 && is_ident_byte(bytes[recv_start - 1]) {
        recv_start -= 1;
    }
    if recv_start == recv_end {
        return None;
    }
    Some(MemberAccessContext {
        receiver: prefix[recv_start..recv_end].to_owned(),
        partial_member,
    })
}

/// Return the identifier token under UTF-16 `position` in `source` (and its range).
#[must_use]
pub fn word_range_at_position(
    source: &str,
    index: &LineIndex,
    position: Position,
) -> Option<(String, Range)> {
    let byte_pos = index.offset(source, position)?;
    let bytes = source.as_bytes();
    let mut start = byte_pos;
    while start > 0 && is_ident_byte(bytes[start - 1]) {
        start -= 1;
    }
    let mut end = byte_pos;
    while end < bytes.len() && is_ident_byte(bytes[end]) {
        end += 1;
    }
    if start == end {
        return None;
    }
    let word = source.get(start..end)?.to_owned();
    let range = Range::new(index.position(source, start), index.position(source, end));
    Some((word, range))
}

/// Return the identifier token under `position` in `source`.
#[must_use]
pub fn word_at_position(source: &str, index: &LineIndex, position: Position) -> Option<String> {
    word_range_at_position(source, index, position).map(|(w, _)| w)
}

/// If the cursor is inside an `import "..."` string literal, return the text
/// inside the quotes.
#[must_use]
pub fn import_string_at_position(
    source: &str,
    index: &LineIndex,
    position: Position,
) -> Option<String> {
    let byte_pos = index.offset(source, position)?;
    let line = source.lines().nth(position.line as usize)?;
    let trimmed = line.trim_start();
    if !trimmed.starts_with("import ") {
        return None;
    }
    let line_start = index.offset(source, Position::new(position.line, 0))?;
    let rel = byte_pos.saturating_sub(line_start).min(line.len());
    let open = line.find('"')?;
    if rel <= open {
        return None;
    }
    let rest = &line[open + 1..];
    let close = rest.find('"').map_or(line.len(), |i| open + 1 + i);
    if rel > close {
        return None;
    }
    Some(line[open + 1..close].to_owned())
}

/// Snap a 1-based `(line, char)` compiler error location to the exact CST token
/// or expression span at that offset (falling back to the token/line end).
#[must_use]
pub fn snap_compiler_range(
    source: &str,
    index: &LineIndex,
    tree: Option<&Tree>,
    line_1: u32,
    col_1: u32,
) -> Range {
    let byte_offset = index.offset_from_1based_char(source, line_1, col_1);
    if let Some(tree) = tree {
        if let Some(node) = tree
            .root_node()
            .descendant_for_byte_range(byte_offset, byte_offset)
        {
            if node.start_position().row == node.end_position().row
                && node.end_byte() > node.start_byte()
            {
                return index.node_range(source, node);
            }
        }
    }
    let start = index.position(source, byte_offset);
    let end_col = index
        .line_end_utf16(source, start.line)
        .max(start.character + 1);
    Range::new(start, Position::new(start.line, end_col))
}

/// Locate the most precise AST span inside `circuit_name` for a static privacy
/// audit rule (`MP001`/`MP002` → `disclose(...)` or `return`, `MP003` → `if (...)`,
/// `MP004` → `persistentCommit(...)`, `MP005` → witness call/circuit name).
#[must_use]
pub fn find_privacy_sink_range(
    source: &str,
    index: &LineIndex,
    tree: Option<&Tree>,
    symbols: &[CompactSymbol],
    circuit_name: &str,
    rule_id: &str,
    source_witness: &str,
) -> Range {
    if let Some(tree) = tree {
        if let Some(cdefn) = find_circuit_node(source, tree.root_node(), circuit_name) {
            if let Some(body) = cdefn.child_by_field_name("body") {
                let target = match rule_id {
                    "MP001" | "MP002" => find_node_matching(body, &|n| {
                        n.kind() == "disclose_term"
                            || (n.kind() == "return_stmt"
                                && n.utf8_text(source.as_bytes())
                                    .is_ok_and(|t| t.contains(source_witness)))
                    }),
                    "MP003" => find_node_matching(body, &|n| n.kind() == "if_stmt"),
                    "MP004" => find_node_matching(body, &|n| {
                        n.kind() == "function_call_term"
                            && n.utf8_text(source.as_bytes())
                                .is_ok_and(|t| t.starts_with("persistentCommit"))
                    }),
                    "MP005" => find_node_matching(body, &|n| {
                        n.kind() == "function_call_term"
                            && n.utf8_text(source.as_bytes())
                                .is_ok_and(|t| t.starts_with(source_witness))
                    }),
                    _ => None,
                };
                if let Some(hit) = target {
                    // For multi-line `if_stmt`, highlight the condition line cleanly.
                    let span_node = if hit.kind() == "if_stmt" {
                        hit.child_by_field_name("condition").unwrap_or(hit)
                    } else {
                        hit
                    };
                    return index.node_range(source, span_node);
                }
            }
        }
    }

    let flat = flatten_symbols(symbols);
    if let Some(sym) = flat
        .iter()
        .find(|s| s.kind == CompactSymbolKind::Circuit && s.name == circuit_name)
    {
        return sym.selection_range;
    }
    if let Some(sym) = flat
        .iter()
        .find(|s| s.kind == CompactSymbolKind::Witness && s.name == source_witness)
    {
        return sym.selection_range;
    }
    Range::new(Position::new(0, 0), Position::new(0, 1))
}

fn find_circuit_node<'a>(source: &str, node: Node<'a>, circuit_name: &str) -> Option<Node<'a>> {
    if node.kind() == "cdefn" {
        if let Some(id) = node.child_by_field_name("id") {
            if id.utf8_text(source.as_bytes()).ok() == Some(circuit_name) {
                return Some(node);
            }
        }
    }
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        if let Some(found) = find_circuit_node(source, child, circuit_name) {
            return Some(found);
        }
    }
    None
}

fn find_node_matching<'a>(node: Node<'a>, pred: &dyn Fn(Node<'a>) -> bool) -> Option<Node<'a>> {
    if pred(node) {
        return Some(node);
    }
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        if let Some(hit) = find_node_matching(child, pred) {
            return Some(hit);
        }
    }
    None
}

#[must_use]
pub fn is_ident_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

#[must_use]
pub fn is_simple_ident(s: &str) -> bool {
    let mut chars = s.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    (first.is_ascii_alphabetic() || first == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Built-in Compact language & standard library hover documentation.
#[must_use]
pub fn builtin_hover(word: &str) -> Option<&'static str> {
    match word {
        "disclose" => Some(
            "**`disclose(expr)`** — Explicitly mark a witness-derived expression as safe to reveal publicly on-chain.\n\n\
             *Privacy note:* Disclosing raw or linearly derived witness values triggers `MP001`/`MP002`. Hash with `persistentHash` or commit with `persistentCommit` + witness randomness first.",
        ),
        "persistentHash" => Some(
            "**`persistentHash<T>(value: T): Bytes<32>`** — Domain-stable cryptographic hash (SHA-256) safe to persist in ledger state.\n\n\
             Clears privacy taint in `moonproof audit`.",
        ),
        "persistentCommit" => Some(
            "**`persistentCommit<T>(value: T, rand: Bytes<32>): Bytes<32>`** — Hiding cryptographic commitment.\n\n\
             Always pass fresh private witness randomness for `rand`; constant/public openings trigger `MP004`.",
        ),
        "transientHash" => Some(
            "**`transientHash<T>(value: T): Field`** — Fast algebraic hash (Poseidon) for in-circuit commitments and Merkle trees.",
        ),
        "transientCommit" => Some(
            "**`transientCommit<T>(value: T, rand: Field): Field`** — Fast algebraic hiding commitment using private randomness `rand`.",
        ),
        "assert" => Some(
            "**`assert(cond: Boolean, message: Opaque<\"string\">)`** — Enforce an in-circuit constraint and revert with `message` if false.\n\n\
             Tracked individually (pass & revert counts) by `moonproof test --coverage`.",
        ),
        "ownPublicKey" => Some(
            "**`ownPublicKey(): ZswapCoinPublicKey`** — Returns the transaction caller's ZSwap coin public key.",
        ),
        "shieldedBurnAddress" => Some(
            "**`shieldedBurnAddress(): Either<ZswapCoinPublicKey, ContractAddress>`** — Canonical unspendable burn address (Compact 0.28+).",
        ),
        "blockTimeGt" | "blockTimeLt" | "blockTimeGte" | "blockTimeLte" => Some(
            "**Block timestamp comparison** — Compares the current Midnight block timestamp against a `Uint<64>` deadline in-circuit.",
        ),
        "pad" => Some(
            "**`pad(n: Uint, s: string): Bytes<n>`** — Zero-pads a UTF-8 string literal to a fixed `Bytes<n>` byte array (commonly used for domain separation tags).",
        ),
        "merkleTreePathRoot" => Some(
            "**`merkleTreePathRoot<N, T>(path: MerkleTreePath<N, T>): MerkleTreeDigest`** — Computes the root digest implied by a witness-supplied Merkle inclusion path.",
        ),
        "Counter" => Some(
            "**`Counter`** — Public ledger ADT supporting `.increment(n)`, `.decrement(n)`, `.read()`, and `.lessThan(n)`.",
        ),
        "Map" => Some(
            "**`Map<K, V>`** — Public ledger key-value map supporting `.insert(k, v)`, `.insertDefault(k)`, `.lookup(k)`, `.member(k)`, `.remove(k)`, `.isEmpty()`, and `.size()`.",
        ),
        "Set" => Some(
            "**`Set<T>`** — Public ledger set supporting `.insert(v)`, `.member(v)`, `.remove(v)`, `.isEmpty()`, and `.size()`.",
        ),
        "HistoricMerkleTree" => Some(
            "**`HistoricMerkleTree<DEPTH, T>`** — Append-only Merkle tree retaining historical roots (`checkRoot(merkleTreePathRoot(path))`) for asynchronous ZK membership proofs.",
        ),
        "MerkleTree" => Some(
            "**`MerkleTree<DEPTH, T>`** — Fixed-depth Merkle tree supporting `.insert(leaf)`, `.checkRoot(digest)`, and `.isFull()`.",
        ),
        "MerkleTreePath" => Some(
            "**`MerkleTreePath<DEPTH, T>`** — Witness-supplied Merkle inclusion proof verified against a `MerkleTree` or `HistoricMerkleTree` root.",
        ),
        "ZswapCoinPublicKey" => Some(
            "**`ZswapCoinPublicKey`** — 32-byte Midnight ZSwap coin public key (`{ bytes: Bytes<32> }`).",
        ),
        "ContractAddress" => Some(
            "**`ContractAddress`** — 32-byte on-chain Midnight contract address (`{ bytes: Bytes<32> }`).",
        ),
        "Either" => Some(
            "**`Either<A, B>`** — Tagged union `{ is_left: Boolean, left: A, right: B }`.",
        ),
        "Maybe" => Some(
            "**`Maybe<T>`** — Optional value `{ is_some: Boolean, value: T }`.",
        ),
        "Opaque" => Some(
            "**`Opaque<\"string\" | \"Uint8Array\">`** — Opaque off-chain value passed through circuits as a commitment hash.",
        ),
        _ => None,
    }
}

/// Built-in callable signatures for `signatureHelp` and call-site inlay hints.
#[must_use]
pub fn builtin_signature(
    name: &str,
) -> Option<(&'static str, &'static [(&'static str, &'static str)])> {
    match name {
        "disclose" => Some(("disclose(value: T): T", &[("value", "T")])),
        "persistentHash" => Some(("persistentHash<T>(value: T): Bytes<32>", &[("value", "T")])),
        "persistentCommit" => Some((
            "persistentCommit<T>(value: T, rand: Bytes<32>): Bytes<32>",
            &[("value", "T"), ("rand", "Bytes<32>")],
        )),
        "transientHash" => Some(("transientHash<T>(value: T): Field", &[("value", "T")])),
        "transientCommit" => Some((
            "transientCommit<T>(value: T, rand: Field): Field",
            &[("value", "T"), ("rand", "Field")],
        )),
        "assert" => Some((
            "assert(condition: Boolean, message: Opaque<\"string\">): []",
            &[("condition", "Boolean"), ("message", "Opaque<\"string\">")],
        )),
        "pad" => Some((
            "pad(length: Uint, text: string): Bytes<length>",
            &[("length", "Uint"), ("text", "string")],
        )),
        "merkleTreePathRoot" => Some((
            "merkleTreePathRoot<N, T>(path: MerkleTreePath<N, T>): MerkleTreeDigest",
            &[("path", "MerkleTreePath<N, T>")],
        )),
        "blockTimeGt" => Some((
            "blockTimeGt(time: Uint<64>): Boolean",
            &[("time", "Uint<64>")],
        )),
        "blockTimeLt" => Some((
            "blockTimeLt(time: Uint<64>): Boolean",
            &[("time", "Uint<64>")],
        )),
        "blockTimeGte" => Some((
            "blockTimeGte(time: Uint<64>): Boolean",
            &[("time", "Uint<64>")],
        )),
        "blockTimeLte" => Some((
            "blockTimeLte(time: Uint<64>): Boolean",
            &[("time", "Uint<64>")],
        )),
        _ => None,
    }
}

/// Compact keywords, stdlib types, and built-in functions offered in completion.
pub const COMPACT_KEYWORDS: &[&str] = &[
    "pragma",
    "language_version",
    "import",
    "export",
    "module",
    "contract",
    "circuit",
    "pure",
    "sealed",
    "witness",
    "ledger",
    "constructor",
    "struct",
    "enum",
    "type",
    "const",
    "return",
    "if",
    "else",
    "for",
    "assert",
    "disclose",
    "default",
    "pad",
    "as",
    "prefix",
    "CompactStandardLibrary",
    "Boolean",
    "Field",
    "Uint",
    "Bytes",
    "Vector",
    "Opaque",
    "Either",
    "Maybe",
    "Counter",
    "Map",
    "Set",
    "MerkleTree",
    "HistoricMerkleTree",
    "MerkleTreePath",
    "ZswapCoinPublicKey",
    "ContractAddress",
    "persistentHash",
    "persistentCommit",
    "transientHash",
    "transientCommit",
    "ownPublicKey",
    "shieldedBurnAddress",
    "blockTimeGt",
    "blockTimeLt",
    "merkleTreePathRoot",
];

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"pragma language_version >= 0.28;

import CompactStandardLibrary;
import "openzeppelin/access/Ownable" prefix Ownable_;

export enum Status {
  INACTIVE,
  ACTIVE
}

export struct Entry {
  owner: Bytes<32>,
  score: Uint<64>
}

contract TrustRegistry {
  circuit isRevoked(rootHash: Bytes<32>): Boolean;
}

export ledger count: Counter;
witness secretKey(): Bytes<32>;

constructor() {}

// Increments the counter by one.
export circuit increment(step: Uint<16>, label: Bytes<32>): Uint<16> {
  const h = persistentHash<Bytes<32>>(label);
  count.increment(step);
  return step;
}
"#;

    #[test]
    fn extracts_hierarchical_symbols_params_imports_and_calls() {
        let index = LineIndex::new(SAMPLE);
        let tree = parse_compact(SAMPLE).expect("tree-sitter-compact parses sample");
        assert!(
            !tree.root_node().has_error(),
            "{}",
            tree.root_node().to_sexp()
        );

        let symbols = extract_symbols(SAMPLE, &index, &tree);

        let status = symbols.iter().find(|s| s.name == "Status").unwrap();
        assert_eq!(status.children.len(), 2);
        assert_eq!(status.children[0].name, "INACTIVE");
        assert_eq!(status.children[1].name, "ACTIVE");

        let entry = symbols.iter().find(|s| s.name == "Entry").unwrap();
        assert_eq!(entry.children.len(), 2);
        assert_eq!(entry.children[0].name, "owner");
        assert_eq!(entry.children[0].field_type.as_deref(), Some("Bytes<32>"));

        let trust = symbols.iter().find(|s| s.name == "TrustRegistry").unwrap();
        assert_eq!(trust.children.len(), 1);
        assert_eq!(trust.children[0].name, "isRevoked");

        let inc = symbols.iter().find(|s| s.name == "increment").unwrap();
        assert!(inc.exported);
        assert_eq!(inc.params.len(), 2);
        assert_eq!(inc.params[0].name, "step");
        assert_eq!(inc.params[0].ty, "Uint<16>");
        assert_eq!(inc.return_type.as_deref(), Some("Uint<16>"));
        assert_eq!(
            inc.doc_comment.as_deref(),
            Some("Increments the counter by one.")
        );

        let imports = extract_imports(SAMPLE, &index, &tree);
        assert_eq!(imports.len(), 2);
        let oz = imports.iter().find(|i| i.is_file).unwrap();
        assert_eq!(oz.module_path, "openzeppelin/access/Ownable");
        assert_eq!(oz.prefix.as_deref(), Some("Ownable_"));

        let consts = collect_const_bindings(SAMPLE, &index, &tree);
        assert_eq!(consts.len(), 1);
        assert_eq!(consts[0].name, "h");

        let calls = collect_call_sites(SAMPLE, &index, &tree);
        assert!(calls.iter().any(|c| c.callee == "persistentHash"));
        assert!(calls
            .iter()
            .any(|c| c.receiver.as_deref() == Some("count") && c.callee == "increment"));
    }

    #[test]
    fn active_call_and_member_access_work_mid_typing() {
        let code = "  registerIssuer(pk, ";
        let idx = LineIndex::new(code);
        let ctx = active_call_at_position(code, &idx, Position::new(0, 21)).unwrap();
        assert_eq!(ctx.callee, "registerIssuer");
        assert_eq!(ctx.active_parameter, 1);

        let dot = "  issuerStatuses.ins";
        let idx2 = LineIndex::new(dot);
        let mem = member_access_at_position(dot, &idx2, Position::new(0, 20)).unwrap();
        assert_eq!(mem.receiver, "issuerStatuses");
        assert_eq!(mem.partial_member, "ins");
    }

    #[test]
    fn zed_tree_sitter_queries_compile_cleanly() {
        let queries_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../editors/zed/languages/compact");
        if !queries_dir.is_dir() {
            return;
        }
        let language: tree_sitter::Language = tree_sitter_compact::LANGUAGE.into();
        for name in [
            "highlights.scm",
            "brackets.scm",
            "indents.scm",
            "outline.scm",
            "runnables.scm",
            "textobjects.scm",
        ] {
            let path = queries_dir.join(name);
            let src = std::fs::read_to_string(&path)
                .unwrap_or_else(|e| panic!("failed to read {}: {e}", path.display()));
            tree_sitter::Query::new(&language, &src)
                .unwrap_or_else(|e| panic!("invalid tree-sitter query {}: {e}", path.display()));
        }
        let tasks_path = queries_dir.join("tasks.json");
        let tasks_src = std::fs::read_to_string(&tasks_path)
            .unwrap_or_else(|e| panic!("failed to read {}: {e}", tasks_path.display()));
        let tasks: serde_json::Value = serde_json::from_str(&tasks_src)
            .unwrap_or_else(|e| panic!("invalid JSON in {}: {e}", tasks_path.display()));
        assert!(tasks.as_array().is_some_and(|arr| !arr.is_empty()));
    }
}
