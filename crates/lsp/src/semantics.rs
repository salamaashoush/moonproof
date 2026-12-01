//! Semantic tokens (`textDocument/semanticTokens/full`), inlay hints
//! (`textDocument/inlayHint`), local type inference, and smart dot-member
//! completion for Compact ADTs, structs, enums, and cross-contract interfaces.

use std::collections::HashMap;

use tower_lsp_server::ls_types::{
    CompletionItem, CompletionItemKind, InlayHint, InlayHintKind, InlayHintLabel, InsertTextFormat,
    Range, SemanticToken, SemanticTokenModifier, SemanticTokenType, SemanticTokensLegend,
};
use tree_sitter::{Node, Tree};

use crate::line_index::LineIndex;
use crate::syntax::{
    builtin_signature, flatten_symbols, CallSite, CompactSymbol, CompactSymbolKind,
    ConstBindingInfo, ParamInfo,
};
use crate::workspace::ImportedSymbol;

/// Canonical semantic token types advertised in `initialize`.
pub const TOKEN_TYPES: &[SemanticTokenType] = &[
    SemanticTokenType::NAMESPACE,      // 0: module / import prefix
    SemanticTokenType::TYPE,           // 1: primitive/builtin types
    SemanticTokenType::CLASS,          // 2: external contract
    SemanticTokenType::ENUM,           // 3: enum
    SemanticTokenType::INTERFACE,      // 4: witness
    SemanticTokenType::STRUCT,         // 5: struct
    SemanticTokenType::TYPE_PARAMETER, // 6: generic / type alias
    SemanticTokenType::PARAMETER,      // 7: circuit/witness parameter
    SemanticTokenType::VARIABLE,       // 8: ledger field / local const
    SemanticTokenType::PROPERTY,       // 9: struct field / member
    SemanticTokenType::ENUM_MEMBER,    // 10: enum variant
    SemanticTokenType::FUNCTION,       // 11: circuit / builtin function
    SemanticTokenType::METHOD,         // 12: member method call
    SemanticTokenType::KEYWORD,        // 13: keyword
    SemanticTokenType::COMMENT,        // 14: comment
    SemanticTokenType::STRING,         // 15: string / file literal
    SemanticTokenType::NUMBER,         // 16: numeric literal
];

/// Canonical semantic token modifiers advertised in `initialize`.
pub const TOKEN_MODIFIERS: &[SemanticTokenModifier] = &[
    SemanticTokenModifier::DECLARATION,     // bit 0
    SemanticTokenModifier::READONLY,        // bit 1
    SemanticTokenModifier::DEFAULT_LIBRARY, // bit 2
];

const MOD_DECLARATION: u32 = 1 << 0;
const MOD_READONLY: u32 = 1 << 1;
const MOD_DEFAULT_LIBRARY: u32 = 1 << 2;

#[must_use]
pub fn semantic_tokens_legend() -> SemanticTokensLegend {
    SemanticTokensLegend {
        token_types: TOKEN_TYPES.to_vec(),
        token_modifiers: TOKEN_MODIFIERS.to_vec(),
    }
}

struct RawToken {
    line: u32,
    start: u32,
    len: u32,
    token_type: u32,
    modifiers: u32,
}

/// Compute delta-encoded LSP semantic tokens across the entire document.
#[must_use]
pub fn compute_semantic_tokens(
    source: &str,
    index: &LineIndex,
    tree: &Tree,
    symbols: &[CompactSymbol],
    imported: &[ImportedSymbol],
) -> Vec<SemanticToken> {
    compute_semantic_tokens_in_range(source, index, tree, symbols, imported, None)
}

/// Compute delta-encoded LSP semantic tokens filtered to an optional viewport
/// `range` (powers `textDocument/semanticTokens/range` for large contracts).
#[must_use]
pub fn compute_semantic_tokens_in_range(
    source: &str,
    index: &LineIndex,
    tree: &Tree,
    symbols: &[CompactSymbol],
    imported: &[ImportedSymbol],
    filter_range: Option<Range>,
) -> Vec<SemanticToken> {
    let mut sym_kinds: HashMap<&str, (u32, u32)> = HashMap::new();
    for sym in flatten_symbols(symbols) {
        let (tt, mods) = match sym.kind {
            CompactSymbolKind::Circuit | CompactSymbolKind::Constructor => (11, 0),
            CompactSymbolKind::Witness => (4, 0),
            CompactSymbolKind::Ledger => (8, MOD_READONLY),
            CompactSymbolKind::Struct => (5, 0),
            CompactSymbolKind::StructField => (9, 0),
            CompactSymbolKind::Enum => (3, 0),
            CompactSymbolKind::EnumVariant => (10, MOD_READONLY),
            CompactSymbolKind::TypeAlias => (6, 0),
            CompactSymbolKind::Module => (0, 0),
            CompactSymbolKind::Contract => (2, 0),
        };
        sym_kinds.insert(sym.name.as_str(), (tt, mods));
        for p in &sym.params {
            sym_kinds.entry(p.name.as_str()).or_insert((7, 0));
        }
    }
    for imp in imported {
        let tt = match imp.kind {
            CompactSymbolKind::Witness => 4,
            CompactSymbolKind::Ledger => 8,
            CompactSymbolKind::Struct => 5,
            CompactSymbolKind::Enum => 3,
            CompactSymbolKind::Module => 0,
            CompactSymbolKind::Contract => 2,
            CompactSymbolKind::Circuit
            | CompactSymbolKind::Constructor
            | CompactSymbolKind::StructField
            | CompactSymbolKind::EnumVariant
            | CompactSymbolKind::TypeAlias => 11,
        };
        sym_kinds.insert(imp.qualified_name.as_str(), (tt, 0));
    }

    let mut raw = Vec::new();
    collect_semantic_nodes(source, index, tree.root_node(), &sym_kinds, &mut raw);

    if let Some(r) = filter_range {
        raw.retain(|t| t.line >= r.start.line && t.line <= r.end.line);
    }

    raw.sort_by_key(|t| (t.line, t.start));
    raw.dedup_by_key(|t| (t.line, t.start));

    let mut encoded = Vec::with_capacity(raw.len());
    let mut prev_line = 0u32;
    let mut prev_start = 0u32;
    for tok in raw {
        if tok.len == 0 {
            continue;
        }
        let delta_line = tok.line.saturating_sub(prev_line);
        let delta_start = if delta_line == 0 {
            tok.start.saturating_sub(prev_start)
        } else {
            tok.start
        };
        encoded.push(SemanticToken {
            delta_line,
            delta_start,
            length: tok.len,
            token_type: tok.token_type,
            token_modifiers_bitset: tok.modifiers,
        });
        prev_line = tok.line;
        prev_start = tok.start;
    }
    encoded
}

fn collect_semantic_nodes(
    source: &str,
    index: &LineIndex,
    node: Node<'_>,
    sym_kinds: &HashMap<&str, (u32, u32)>,
    out: &mut Vec<RawToken>,
) {
    let k = node.kind();
    if let Some((tt, mods)) = classify_semantic_node(source, node, sym_kinds) {
        let range = index.node_range(source, node);
        if range.start.line == range.end.line {
            let len = range.end.character.saturating_sub(range.start.character);
            if len > 0 {
                out.push(RawToken {
                    line: range.start.line,
                    start: range.start.character,
                    len,
                    token_type: tt,
                    modifiers: mods,
                });
            }
        }
        // Leaf or classified token — don't double-emit children for comments/strings/idents.
        if !matches!(k, "tref") {
            return;
        }
    }
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        collect_semantic_nodes(source, index, child, sym_kinds, out);
    }
}

fn classify_semantic_node(
    source: &str,
    node: Node<'_>,
    sym_kinds: &HashMap<&str, (u32, u32)>,
) -> Option<(u32, u32)> {
    let k = node.kind();
    let parent_kind = node.parent().map(|p| p.kind());
    match k {
        "comment" => return Some((14, 0)),
        "str" | "file" => return Some((15, 0)),
        "nat" => return Some((16, 0)),
        "export" | "pure" | "sealed" => return Some((13, 0)),
        "function_name" => {
            let tt = if parent_kind == Some("wdecl") { 4 } else { 11 };
            return Some((tt, MOD_DECLARATION));
        }
        "struct_name" => return Some((5, MOD_DECLARATION)),
        "enum_name" => return Some((3, MOD_DECLARATION)),
        "module_name" => return Some((0, MOD_DECLARATION)),
        "contract_name" => return Some((2, MOD_DECLARATION)),
        "type_name" | "tvar_name" => return Some((6, MOD_DECLARATION)),
        "id" => {
            let text = node.utf8_text(source.as_bytes()).ok()?;
            if parent_kind == Some("prefix") || parent_kind == Some("import_name") {
                return Some((0, 0));
            }
            if parent_kind == Some("ldecl") {
                return Some((8, MOD_DECLARATION | MOD_READONLY));
            }
            if parent_kind == Some("enumdef") {
                return Some((10, MOD_DECLARATION | MOD_READONLY));
            }
            if parent_kind == Some("member_access_expr")
                && node.parent().and_then(|p| p.child_by_field_name("member")) == Some(node)
            {
                return Some((12, 0));
            }
            if is_builtin_type(text) {
                return Some((1, MOD_DEFAULT_LIBRARY));
            }
            if is_builtin_fn(text) {
                return Some((11, MOD_DEFAULT_LIBRARY));
            }
            if let Some(&(tt, mods)) = sym_kinds.get(text) {
                return Some((tt, mods));
            }
            if parent_kind == Some("pattern") {
                return Some((7, MOD_DECLARATION));
            }
            if parent_kind == Some("tref") {
                return Some((1, 0));
            }
            return Some((8, 0));
        }
        _ => {}
    }
    None
}

fn is_builtin_type(s: &str) -> bool {
    matches!(
        s,
        "Boolean"
            | "Field"
            | "Uint"
            | "Bytes"
            | "Vector"
            | "Opaque"
            | "Either"
            | "Maybe"
            | "Counter"
            | "Map"
            | "Set"
            | "MerkleTree"
            | "HistoricMerkleTree"
            | "MerkleTreePath"
            | "MerkleTreeDigest"
            | "ZswapCoinPublicKey"
            | "ContractAddress"
    )
}

fn is_builtin_fn(s: &str) -> bool {
    matches!(
        s,
        "disclose"
            | "persistentHash"
            | "persistentCommit"
            | "transientHash"
            | "transientCommit"
            | "ownPublicKey"
            | "shieldedBurnAddress"
            | "merkleTreePathRoot"
            | "blockTimeGt"
            | "blockTimeLt"
            | "blockTimeGte"
            | "blockTimeLte"
            | "pad"
            | "assert"
            | "default"
    )
}

/// Compute rust-analyzer-style inlay hints (parameter names at call sites +
/// inferred types on unannotated `const` bindings) within `visible_range`.
#[must_use]
pub fn compute_inlay_hints(
    visible_range: Range,
    symbols: &[CompactSymbol],
    imported: &[ImportedSymbol],
    consts: &[ConstBindingInfo],
    calls: &[CallSite],
) -> Vec<InlayHint> {
    let mut hints = Vec::new();
    let flat = flatten_symbols(symbols);

    // 1. Inferred type hints on `const x = expr;`
    for binding in consts {
        if binding.explicit_type.is_some() {
            continue;
        }
        if !range_intersects(binding.name_range, visible_range) {
            continue;
        }
        if let Some(inferred) = infer_expr_type(&binding.value_expr, &flat, imported, consts) {
            hints.push(InlayHint {
                position: binding.name_range.end,
                label: InlayHintLabel::String(format!(": {inferred}")),
                kind: Some(InlayHintKind::TYPE),
                text_edits: None,
                tooltip: None,
                padding_left: Some(false),
                padding_right: Some(false),
                data: None,
            });
        }
    }

    // 2. Parameter name hints at call sites (skip trivial 1-arg calls or identical names).
    for call in calls {
        if !range_intersects(call.call_range, visible_range) {
            continue;
        }
        if call.arg_ranges.len() < 2 {
            continue;
        }
        let params = resolve_callable_params(
            call.receiver.as_deref(),
            &call.callee,
            &flat,
            imported,
            consts,
        );
        for (i, arg_range) in call.arg_ranges.iter().enumerate() {
            let Some(param) = params.get(i) else {
                break;
            };
            let arg_text = call.arg_texts.get(i).map_or("", String::as_str);
            // Match rust-analyzer: skip redundant hint when argument already matches param name.
            if arg_text == param.name || arg_text.ends_with(&format!(".{}", param.name)) {
                continue;
            }
            hints.push(InlayHint {
                position: arg_range.start,
                label: InlayHintLabel::String(format!("{}:", param.name)),
                kind: Some(InlayHintKind::PARAMETER),
                text_edits: None,
                tooltip: None,
                padding_left: Some(false),
                padding_right: Some(true),
                data: None,
            });
        }
    }

    hints
}

/// Infer the Compact type of an expression (used for `const` type inlay hints
/// and dot-member completion on local variables).
#[must_use]
pub fn infer_expr_type(
    expr: &str,
    symbols: &[&CompactSymbol],
    imported: &[ImportedSymbol],
    consts: &[ConstBindingInfo],
) -> Option<String> {
    let trimmed = expr.trim();
    if trimmed == "true" || trimmed == "false" || trimmed.starts_with('!') {
        return Some("Boolean".to_owned());
    }
    if let Some(inner) = strip_call(trimmed, "disclose") {
        return infer_expr_type(inner, symbols, imported, consts);
    }
    if trimmed.starts_with("persistentHash") || trimmed.starts_with("persistentCommit") {
        return Some("Bytes<32>".to_owned());
    }
    if trimmed.starts_with("transientHash") || trimmed.starts_with("transientCommit") {
        return Some("Field".to_owned());
    }
    if trimmed.starts_with("ownPublicKey(") {
        return Some("ZswapCoinPublicKey".to_owned());
    }
    if trimmed.starts_with("shieldedBurnAddress(") {
        return Some("Either<ZswapCoinPublicKey, ContractAddress>".to_owned());
    }
    if trimmed.starts_with("merkleTreePathRoot") {
        return Some("MerkleTreeDigest".to_owned());
    }
    if let Some(inner) = strip_call(trimmed, "pad") {
        if let Some(len_str) = inner.split(',').next().map(str::trim) {
            if len_str.chars().all(|c| c.is_ascii_digit()) && !len_str.is_empty() {
                return Some(format!("Bytes<{len_str}>"));
            }
        }
    }
    if let Some((_, rhs)) = trimmed.rsplit_once(" as ") {
        let ty = rhs.trim().trim_end_matches(';');
        if !ty.is_empty() {
            return Some(ty.to_owned());
        }
    }

    // Method call on a ledger/contract receiver: `recv.method(...)`
    if let Some((recv, rest)) = trimmed.split_once('.') {
        let recv = recv.trim();
        let method = rest.split('(').next().unwrap_or(rest).trim();
        if let Some(recv_ty) = resolve_value_type(recv, symbols, consts) {
            if let Some(ret) = infer_member_return_type(&recv_ty, method, symbols) {
                return Some(ret);
            }
        }
    }

    // Direct call to a local or imported circuit/witness: `foo(...)`
    if let Some(open) = trimmed.find('(') {
        let callee = trimmed[..open].split('<').next().unwrap_or("").trim();
        if let Some(sym) = symbols.iter().find(|s| s.name == callee) {
            if let Some(ret) = &sym.return_type {
                return Some(ret.clone());
            }
        }
        if let Some(imp) = imported.iter().find(|i| i.qualified_name == callee) {
            if let Some(ret) = &imp.return_type {
                return Some(ret.clone());
            }
        }
    }

    // Direct reference to another symbol (ledger/param/const).
    resolve_value_type(trimmed, symbols, consts)
}

fn strip_call<'a>(expr: &'a str, fn_name: &str) -> Option<&'a str> {
    let rest = expr.strip_prefix(fn_name)?.trim_start();
    let rest = if let Some(after_lt) = rest.strip_prefix('<') {
        let close = after_lt.find('>')?;
        after_lt[close + 1..].trim_start()
    } else {
        rest
    };
    let inner = rest.strip_prefix('(')?.strip_suffix(')')?;
    Some(inner.trim())
}

/// Resolve the type of a variable/ledger/parameter/enum/contract identifier.
#[must_use]
pub fn resolve_value_type(
    name: &str,
    symbols: &[&CompactSymbol],
    consts: &[ConstBindingInfo],
) -> Option<String> {
    if let Some(sym) = symbols.iter().find(|s| s.name == name) {
        match sym.kind {
            CompactSymbolKind::Ledger | CompactSymbolKind::TypeAlias => {
                return sym.field_type.clone();
            }
            CompactSymbolKind::Enum | CompactSymbolKind::Struct | CompactSymbolKind::Contract => {
                return Some(sym.name.clone());
            }
            _ => {}
        }
    }
    for sym in symbols {
        if let Some(p) = sym.params.iter().find(|p| p.name == name) {
            return Some(p.ty.clone());
        }
    }
    if let Some(c) = consts.iter().find(|c| c.name == name) {
        if let Some(ty) = &c.explicit_type {
            return Some(ty.clone());
        }
    }
    None
}

fn infer_member_return_type(
    receiver_ty: &str,
    member: &str,
    symbols: &[&CompactSymbol],
) -> Option<String> {
    let base = receiver_ty.split('<').next().unwrap_or(receiver_ty).trim();
    match (base, member) {
        ("Counter", "read") | ("Map" | "Set", "size") => Some("Uint<64>".to_owned()),
        ("Counter", "lessThan")
        | ("Map" | "Set", "member" | "isEmpty")
        | ("MerkleTree" | "HistoricMerkleTree", "checkRoot" | "isFull") => {
            Some("Boolean".to_owned())
        }
        ("Map", "lookup") => extract_second_generic_arg(receiver_ty).map(str::to_owned),
        ("HistoricMerkleTree", "root") => Some("MerkleTreeDigest".to_owned()),
        ("ZswapCoinPublicKey" | "ContractAddress", "bytes") => Some("Bytes<32>".to_owned()),
        ("Either", "is_left") | ("Maybe", "is_some") => Some("Boolean".to_owned()),
        _ => {
            // Check user-declared external `contract` interface methods or `struct` fields.
            let parent = symbols.iter().find(|s| s.name == base)?;
            let child = parent.children.iter().find(|c| c.name == member)?;
            child
                .return_type
                .clone()
                .or_else(|| child.field_type.clone())
        }
    }
}

fn extract_second_generic_arg(ty: &str) -> Option<&str> {
    let inner = ty.split_once('<')?.1.strip_suffix('>')?;
    let mut depth = 0i32;
    for (idx, ch) in inner.char_indices() {
        match ch {
            '<' => depth += 1,
            '>' => depth -= 1,
            ',' if depth == 0 => return Some(inner[idx + 1..].trim()),
            _ => {}
        }
    }
    None
}

/// Resolve parameter metadata for a function/circuit/witness/ADT method call
/// (powers both `signatureHelp` and call-site `inlayHint`).
#[must_use]
pub fn resolve_callable_params(
    receiver: Option<&str>,
    callee: &str,
    symbols: &[&CompactSymbol],
    imported: &[ImportedSymbol],
    consts: &[ConstBindingInfo],
) -> Vec<ParamInfo> {
    if let Some(recv) = receiver {
        if let Some(recv_ty) = resolve_value_type(recv, symbols, consts) {
            let base = recv_ty.split('<').next().unwrap_or(&recv_ty).trim();
            if let Some(contract) = symbols
                .iter()
                .find(|s| s.kind == CompactSymbolKind::Contract && s.name == base)
            {
                if let Some(method) = contract.children.iter().find(|c| c.name == callee) {
                    return method.params.clone();
                }
            }
            if let Some(adt_params) = adt_method_params(base, callee) {
                return adt_params
                    .iter()
                    .map(|(n, t)| ParamInfo {
                        name: (*n).to_owned(),
                        ty: (*t).to_owned(),
                    })
                    .collect();
            }
        }
        return Vec::new();
    }

    if let Some(sym) = symbols.iter().find(|s| {
        matches!(
            s.kind,
            CompactSymbolKind::Circuit | CompactSymbolKind::Witness
        ) && s.name == callee
    }) {
        return sym.params.clone();
    }

    if let Some(imp) = imported.iter().find(|i| i.qualified_name == callee) {
        return imp.params.clone();
    }

    if let Some((_, params)) = builtin_signature(callee) {
        return params
            .iter()
            .map(|(n, t)| ParamInfo {
                name: (*n).to_owned(),
                ty: (*t).to_owned(),
            })
            .collect();
    }

    Vec::new()
}

fn adt_method_params(adt: &str, method: &str) -> Option<&'static [(&'static str, &'static str)]> {
    match (adt, method) {
        ("Counter", "increment" | "decrement") => Some(&[("amount", "Uint<16>")]),
        ("Counter", "lessThan") => Some(&[("threshold", "Uint<64>")]),
        ("Map", "insert") => Some(&[("key", "K"), ("value", "V")]),
        ("Map", "insertDefault" | "lookup" | "member" | "remove") => Some(&[("key", "K")]),
        ("Set", "insert" | "member" | "remove") => Some(&[("elem", "T")]),
        ("MerkleTree" | "HistoricMerkleTree", "insert") => Some(&[("leaf", "T")]),
        ("MerkleTree" | "HistoricMerkleTree", "checkRoot") => Some(&[("root", "MerkleTreeDigest")]),
        _ => None,
    }
}

/// Produce smart dot-completion items for `receiver.<partial>` based on Compact
/// ledger ADTs, stdlib structs, user structs, user enums, and contract interfaces.
#[must_use]
pub fn member_completions(
    receiver: &str,
    symbols: &[&CompactSymbol],
    consts: &[ConstBindingInfo],
) -> Vec<CompletionItem> {
    let Some(recv_ty) = resolve_value_type(receiver, symbols, consts) else {
        return Vec::new();
    };
    let base = recv_ty.split('<').next().unwrap_or(&recv_ty).trim();

    // 1. User-defined Enum variants (`IssuerStatus.ACTIVE`)
    if let Some(enum_sym) = symbols
        .iter()
        .find(|s| s.kind == CompactSymbolKind::Enum && s.name == base)
    {
        return enum_sym
            .children
            .iter()
            .map(|v| CompletionItem {
                label: v.name.clone(),
                kind: Some(CompletionItemKind::ENUM_MEMBER),
                detail: Some(format!("{}.{}", enum_sym.name, v.name)),
                ..CompletionItem::default()
            })
            .collect();
    }

    // 2. User-defined Struct fields
    if let Some(struct_sym) = symbols
        .iter()
        .find(|s| s.kind == CompactSymbolKind::Struct && s.name == base)
    {
        return struct_sym
            .children
            .iter()
            .map(|f| CompletionItem {
                label: f.name.clone(),
                kind: Some(CompletionItemKind::FIELD),
                detail: f.field_type.clone(),
                ..CompletionItem::default()
            })
            .collect();
    }

    // 3. External `contract` interface circuits (`trustRegistry.isRevoked(...)`)
    if let Some(contract_sym) = symbols
        .iter()
        .find(|s| s.kind == CompactSymbolKind::Contract && s.name == base)
    {
        return contract_sym
            .children
            .iter()
            .map(|m| CompletionItem {
                label: m.name.clone(),
                kind: Some(CompletionItemKind::METHOD),
                detail: Some(m.signature.clone()),
                ..CompletionItem::default()
            })
            .collect();
    }

    // 4. Built-in Compact ledger ADTs & stdlib types
    builtin_type_members(base)
        .iter()
        .map(|(label, kind, detail)| CompletionItem {
            label: (*label).to_owned(),
            kind: Some(*kind),
            detail: Some((*detail).to_owned()),
            ..CompletionItem::default()
        })
        .collect()
}

fn builtin_type_members(base: &str) -> &'static [(&'static str, CompletionItemKind, &'static str)] {
    match base {
        "Counter" => &[
            (
                "increment",
                CompletionItemKind::METHOD,
                "increment(amount: Uint<16>): []",
            ),
            (
                "decrement",
                CompletionItemKind::METHOD,
                "decrement(amount: Uint<16>): []",
            ),
            ("read", CompletionItemKind::METHOD, "read(): Uint<64>"),
            (
                "lessThan",
                CompletionItemKind::METHOD,
                "lessThan(threshold: Uint<64>): Boolean",
            ),
        ],
        "Map" => &[
            (
                "insert",
                CompletionItemKind::METHOD,
                "insert(key: K, value: V): []",
            ),
            (
                "insertDefault",
                CompletionItemKind::METHOD,
                "insertDefault(key: K): []",
            ),
            ("lookup", CompletionItemKind::METHOD, "lookup(key: K): V"),
            (
                "member",
                CompletionItemKind::METHOD,
                "member(key: K): Boolean",
            ),
            ("remove", CompletionItemKind::METHOD, "remove(key: K): []"),
            ("isEmpty", CompletionItemKind::METHOD, "isEmpty(): Boolean"),
            ("size", CompletionItemKind::METHOD, "size(): Uint<64>"),
        ],
        "Set" => &[
            ("insert", CompletionItemKind::METHOD, "insert(elem: T): []"),
            (
                "member",
                CompletionItemKind::METHOD,
                "member(elem: T): Boolean",
            ),
            ("remove", CompletionItemKind::METHOD, "remove(elem: T): []"),
            ("isEmpty", CompletionItemKind::METHOD, "isEmpty(): Boolean"),
            ("size", CompletionItemKind::METHOD, "size(): Uint<64>"),
        ],
        "HistoricMerkleTree" => &[
            ("insert", CompletionItemKind::METHOD, "insert(leaf: T): []"),
            (
                "checkRoot",
                CompletionItemKind::METHOD,
                "checkRoot(root: MerkleTreeDigest): Boolean",
            ),
            ("isFull", CompletionItemKind::METHOD, "isFull(): Boolean"),
            (
                "root",
                CompletionItemKind::METHOD,
                "root(): MerkleTreeDigest",
            ),
        ],
        "MerkleTree" => &[
            ("insert", CompletionItemKind::METHOD, "insert(leaf: T): []"),
            (
                "checkRoot",
                CompletionItemKind::METHOD,
                "checkRoot(root: MerkleTreeDigest): Boolean",
            ),
            ("isFull", CompletionItemKind::METHOD, "isFull(): Boolean"),
        ],
        "Either" => &[
            ("is_left", CompletionItemKind::FIELD, "Boolean"),
            ("left", CompletionItemKind::FIELD, "A"),
            ("right", CompletionItemKind::FIELD, "B"),
        ],
        "Maybe" => &[
            ("is_some", CompletionItemKind::FIELD, "Boolean"),
            ("value", CompletionItemKind::FIELD, "T"),
        ],
        "ZswapCoinPublicKey" | "ContractAddress" => {
            &[("bytes", CompletionItemKind::FIELD, "Bytes<32>")]
        }
        _ => &[],
    }
}

/// Ergonomic Compact snippet completions (circuits, ledgers, witnesses, asserts, structs, enums).
#[must_use]
pub fn compact_snippet_completions() -> Vec<CompletionItem> {
    const SNIPPETS: &[(&str, &str, &str)] = &[
        (
            "export circuit",
            "export circuit ${1:name}(${2:arg: Bytes<32>}): ${3:[]} {\n  $0\n}",
            "Exported provable Compact circuit",
        ),
        (
            "circuit",
            "circuit ${1:helper}(${2:arg: Bytes<32>}): ${3:Bytes<32>} {\n  $0\n}",
            "Internal Compact helper circuit",
        ),
        (
            "export ledger",
            "export ledger ${1:field}: ${2:Counter};",
            "Exported public ledger state declaration",
        ),
        (
            "witness",
            "witness ${1:secret}(): ${2:Bytes<32>};",
            "Private off-chain witness declaration",
        ),
        (
            "assert",
            "assert(${1:condition}, \"${2:reason}\");",
            "In-circuit constraint assertion",
        ),
        (
            "export struct",
            "export struct ${1:Name} {\n  ${2:field}: ${3:Bytes<32>}\n}",
            "Exported Compact struct",
        ),
        (
            "export enum",
            "export enum ${1:Status} {\n  ${2:INACTIVE},\n  ${3:ACTIVE}\n}",
            "Exported Compact enum",
        ),
        (
            "contract",
            "contract ${1:Callee} {\n  circuit ${2:method}(${3:arg: Bytes<32>}): ${4:Boolean};\n}",
            "External cross-contract interface declaration",
        ),
    ];

    SNIPPETS
        .iter()
        .map(|(label, snippet, detail)| CompletionItem {
            label: (*label).to_owned(),
            kind: Some(CompletionItemKind::SNIPPET),
            detail: Some((*detail).to_owned()),
            insert_text: Some((*snippet).to_owned()),
            insert_text_format: Some(InsertTextFormat::SNIPPET),
            ..CompletionItem::default()
        })
        .collect()
}

fn range_intersects(a: Range, b: Range) -> bool {
    let a_before_b = a.end.line < b.start.line
        || (a.end.line == b.start.line && a.end.character < b.start.character);
    let b_before_a = b.end.line < a.start.line
        || (b.end.line == a.start.line && b.end.character < a.start.character);
    !a_before_b && !b_before_a
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::syntax::{
        collect_call_sites, collect_const_bindings, extract_symbols, parse_compact,
    };

    #[test]
    fn semantic_tokens_inlay_hints_and_dot_completions_work_on_real_compact() {
        let src = "\
pragma language_version >= 0.28;
import CompactStandardLibrary;
export enum IssuerStatus { INACTIVE, ACTIVE }
contract TrustRegistry {
  circuit isRevoked(rootHash: Bytes<32>): Boolean;
}
export ledger trustRegistry: TrustRegistry;
export ledger issuerStatuses: Map<Bytes<32>, IssuerStatus>;
circuit helper(a: Bytes<32>, b: Uint<16>): Bytes<32> {
  return persistentHash<Bytes<32>>(a);
}
export circuit register(pk: Bytes<32>, level: Uint<16>): [] {
  const keyHash = helper(pk, level);
  const status = issuerStatuses.lookup(keyHash);
}
";
        let index = LineIndex::new(src);
        let tree = parse_compact(src).unwrap();
        let symbols = extract_symbols(src, &index, &tree);
        let consts = collect_const_bindings(src, &index, &tree);
        let calls = collect_call_sites(src, &index, &tree);
        let flat = flatten_symbols(&symbols);

        // 1. Semantic tokens emitted cleanly
        let tokens = compute_semantic_tokens(src, &index, &tree, &symbols, &[]);
        assert_ne!(tokens.len(), 0);

        // 2. Inlay hints: `const keyHash: Bytes<32>`, `const status: IssuerStatus`, and `a: pk, b: level`
        let hints = compute_inlay_hints(index.full_range(src), &symbols, &[], &consts, &calls);
        let labels: Vec<String> = hints
            .iter()
            .map(|h| match &h.label {
                InlayHintLabel::String(s) => s.clone(),
                InlayHintLabel::LabelParts(_) => String::new(),
            })
            .collect();
        assert!(labels.iter().any(|l| l == ": Bytes<32>"), "{labels:?}");
        assert!(labels.iter().any(|l| l == ": IssuerStatus"), "{labels:?}");
        assert!(labels.iter().any(|l| l == "a:"), "{labels:?}");
        assert!(labels.iter().any(|l| l == "b:"), "{labels:?}");

        // 3. Dot completions on Map, Enum, and external Contract
        let map_items = member_completions("issuerStatuses", &flat, &consts);
        assert!(map_items.iter().any(|i| i.label == "insert"));
        assert!(map_items.iter().any(|i| i.label == "lookup"));

        let enum_items = member_completions("IssuerStatus", &flat, &consts);
        assert!(enum_items.iter().any(|i| i.label == "ACTIVE"));

        let contract_items = member_completions("trustRegistry", &flat, &consts);
        assert!(contract_items.iter().any(|i| i.label == "isRevoked"));
    }
}
