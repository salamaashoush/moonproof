//! Tree-sitter-backed Compact syntax analysis: symbol table extraction,
//! folding ranges, cursor-word/import detection, and Compact stdlib hover docs.

use tower_lsp_server::ls_types::{
    FoldingRange, FoldingRangeKind, Position, Range, SymbolKind,
};
use tree_sitter::{Node, Parser, Tree};

/// One top-level or nested declaration extracted from a Compact CST.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompactSymbol {
    pub name: String,
    pub kind: CompactSymbolKind,
    pub exported: bool,
    pub full_range: Range,
    pub selection_range: Range,
    pub signature: String,
    pub doc_comment: Option<String>,
}

/// Compact declaration categories mapped onto LSP `SymbolKind`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompactSymbolKind {
    Circuit,
    Witness,
    Ledger,
    Struct,
    Enum,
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
            Self::Enum => SymbolKind::ENUM,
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
            Self::Enum => "enum",
            Self::Module => "module",
            Self::Contract => "contract",
            Self::Constructor => "constructor",
        }
    }
}

/// One `import "..."` declaration extracted from the CST.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompactImport {
    /// Raw module specifier without quotes (e.g. `"openzeppelin/access/Ownable"`).
    pub module_path: String,
    pub range: Range,
}

/// Parse a Compact source buffer with `tree-sitter-compact`.
#[must_use]
pub fn parse_compact(source: &str) -> Option<Tree> {
    let mut parser = Parser::new();
    let lang = tree_sitter_compact::LANGUAGE.into();
    parser.set_language(&lang).ok()?;
    parser.parse(source, None)
}

/// Extract declarations (`circuit`, `witness`, `ledger`, `struct`, `enum`,
/// `module`, `contract`, `constructor`) from a Compact CST.
#[must_use]
pub fn extract_symbols(source: &str, tree: &Tree) -> Vec<CompactSymbol> {
    let mut out = Vec::new();
    collect_symbols(source, tree.root_node(), &mut out);
    out
}

fn collect_symbols(source: &str, node: Node<'_>, out: &mut Vec<CompactSymbol>) {
    let kind_str = node.kind();
    if let Some(sym_kind) = classify_decl_node(kind_str) {
        if let Some(sym) = build_symbol(source, node, sym_kind) {
            out.push(sym);
        }
    }
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        collect_symbols(source, child, out);
    }
}

fn classify_decl_node(kind: &str) -> Option<CompactSymbolKind> {
    // Exact named node kinds from `tree-sitter-compact` (Compact grammar).
    match kind {
        "cdefn" => Some(CompactSymbolKind::Circuit),
        "wdecl" => Some(CompactSymbolKind::Witness),
        "ldecl" => Some(CompactSymbolKind::Ledger),
        "struct" => Some(CompactSymbolKind::Struct),
        "enumdef" => Some(CompactSymbolKind::Enum),
        "mdefn" | "module_def" => Some(CompactSymbolKind::Module),
        "ecdecl" | "contract_decl" => Some(CompactSymbolKind::Contract),
        "lconstructor" => Some(CompactSymbolKind::Constructor),
        _ => None,
    }
}

fn build_symbol(source: &str, node: Node<'_>, kind: CompactSymbolKind) -> Option<CompactSymbol> {
    let full_range = node_range(node);
    let raw_text = node.utf8_text(source.as_bytes()).ok()?;
    let exported = node.child_by_field_name("export").is_some()
        || raw_text.trim_start().starts_with("export ");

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
        (text, node_range(ident))
    };

    let signature = extract_signature_header(raw_text);
    let doc_comment = extract_preceding_doc_comment(source, full_range.start.line);

    Some(CompactSymbol {
        name,
        kind,
        exported,
        full_range,
        selection_range,
        signature,
        doc_comment,
    })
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
        let k = child.kind();
        if matches!(
            k,
            "function_name"
                | "struct_name"
                | "enum_name"
                | "module_name"
                | "contract_name"
                | "id"
                | "identifier"
        ) {
            return Some(child);
        }
    }
    None
}

fn extract_signature_header(raw: &str) -> String {
    let header = raw.split('{').next().unwrap_or(raw).trim();
    header
        .lines()
        .map(str::trim)
        .collect::<Vec<_>>()
        .join(" ")
}

fn extract_preceding_doc_comment(source: &str, start_line: u32) -> Option<String> {
    if start_line == 0 {
        return None;
    }
    let lines: Vec<&str> = source.lines().collect();
    let mut idx = (start_line as usize).min(lines.len());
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

/// Extract quoted `import "..."` paths from the CST.
#[must_use]
pub fn extract_imports(source: &str, tree: &Tree) -> Vec<CompactImport> {
    let mut out = Vec::new();
    collect_imports(source, tree.root_node(), &mut out);
    out
}

fn collect_imports(source: &str, node: Node<'_>, out: &mut Vec<CompactImport>) {
    if node.kind() == "file" {
        if let Ok(text) = node.utf8_text(source.as_bytes()) {
            let trimmed = text.trim();
            if trimmed.len() >= 2 && trimmed.starts_with('"') && trimmed.ends_with('"') {
                out.push(CompactImport {
                    module_path: trimmed[1..trimmed.len() - 1].to_owned(),
                    range: node_range(node),
                });
            }
        }
    }
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        collect_imports(source, child, out);
    }
}

/// Compute LSP folding ranges from multi-line CST block, declaration, and comment nodes.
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

/// Return the identifier token under `position` in `source`.
#[must_use]
pub fn word_at_position(source: &str, position: Position) -> Option<String> {
    let line = source.lines().nth(position.line as usize)?;
    let bytes = line.as_bytes();
    let col = (position.character as usize).min(bytes.len());
    let is_ident = |b: u8| b.is_ascii_alphanumeric() || b == b'_';

    let mut start = col;
    while start > 0 && is_ident(bytes[start - 1]) {
        start -= 1;
    }
    let mut end = col;
    while end < bytes.len() && is_ident(bytes[end]) {
        end += 1;
    }
    if start == end {
        return None;
    }
    Some(line[start..end].to_owned())
}

/// If the cursor is inside an `import "..."` string literal, return the prefix
/// typed so far inside the quotes.
#[must_use]
pub fn import_string_at_position(source: &str, position: Position) -> Option<String> {
    let line = source.lines().nth(position.line as usize)?;
    let trimmed = line.trim_start();
    if !trimmed.starts_with("import ") {
        return None;
    }
    let col = (position.character as usize).min(line.len());
    let open = line.find('"')?;
    if col <= open {
        return None;
    }
    let rest = &line[open + 1..];
    let close = rest.find('"').map_or(line.len(), |i| open + 1 + i);
    if col > close {
        return None;
    }
    Some(line[open + 1..close].to_owned())
}

/// Convert a Tree-sitter `Node` span into an LSP `Range`.
#[must_use]
pub fn node_range(node: Node<'_>) -> Range {
    let s = node.start_position();
    let e = node.end_position();
    Range::new(
        Position::new(
            u32::try_from(s.row).unwrap_or(u32::MAX),
            u32::try_from(s.column).unwrap_or(u32::MAX),
        ),
        Position::new(
            u32::try_from(e.row).unwrap_or(u32::MAX),
            u32::try_from(e.column).unwrap_or(u32::MAX),
        ),
    )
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
        "Counter" => Some(
            "**`Counter`** — Public ledger ADT supporting `.increment(n)`, `.decrement(n)`, `.read()`, and `.lessThan(n)`.",
        ),
        "Map" => Some(
            "**`Map<K, V>`** — Public ledger key-value map supporting `.insert(k, v)`, `.lookup(k)`, `.member(k)`, `.remove(k)`, `.isEmpty()`, and `.size()`.",
        ),
        "Set" => Some(
            "**`Set<T>`** — Public ledger set supporting `.insert(v)`, `.member(v)`, `.remove(v)`, `.isEmpty()`, and `.size()`.",
        ),
        "HistoricMerkleTree" => Some(
            "**`HistoricMerkleTree<DEPTH, T>`** — Append-only Merkle tree retaining historical roots (`checkRoot(merkleTreePathRoot(path))`) for asynchronous ZK membership proofs.",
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
    "witness",
    "ledger",
    "constructor",
    "struct",
    "enum",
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

export ledger count: Counter;
witness secretKey(): Bytes<32>;

constructor() {}

// Increments the counter by one.
export circuit increment(step: Uint<16>): [] {
  count.increment(step);
}
"#;

    #[test]
    fn parses_and_extracts_symbols_imports_and_folds() {
        let tree = parse_compact(SAMPLE).expect("tree-sitter-compact parses sample");
        assert!(
            !tree.root_node().has_error(),
            "unexpected syntax errors in sample CST: {}",
            tree.root_node().to_sexp()
        );

        let symbols = extract_symbols(SAMPLE, &tree);
        let names: Vec<(&str, CompactSymbolKind)> =
            symbols.iter().map(|s| (s.name.as_str(), s.kind)).collect();
        assert!(
            names.iter().any(|(n, k)| *n == "increment" && *k == CompactSymbolKind::Circuit),
            "missing circuit increment in {names:?} (sexp: {})",
            tree.root_node().to_sexp()
        );
        assert!(
            names.iter().any(|(n, k)| *n == "secretKey" && *k == CompactSymbolKind::Witness),
            "missing witness secretKey in {names:?}"
        );
        assert!(
            names.iter().any(|(n, k)| *n == "count" && *k == CompactSymbolKind::Ledger),
            "missing ledger count in {names:?}"
        );
        assert!(
            names.iter().any(|(n, k)| *n == "Status" && *k == CompactSymbolKind::Enum),
            "missing enum Status in {names:?}"
        );
        assert!(
            names.iter().any(|(n, k)| *n == "Entry" && *k == CompactSymbolKind::Struct),
            "missing struct Entry in {names:?}"
        );

        let inc = symbols.iter().find(|s| s.name == "increment").unwrap();
        assert!(inc.exported);
        assert_eq!(
            inc.doc_comment.as_deref(),
            Some("Increments the counter by one.")
        );

        let imports = extract_imports(SAMPLE, &tree);
        assert_eq!(imports.len(), 1);
        assert_eq!(imports[0].module_path, "openzeppelin/access/Ownable");

        let folds = extract_folding_ranges(&tree);
        assert_ne!(folds.len(), 0);
    }

    #[test]
    fn parses_real_module_and_contract_declarations() {
        let src = "\
pragma language_version >= 0.28;
module Helper {
  import CompactStandardLibrary;
  export pure circuit ok(): Boolean { return true; }
}
contract TrustRegistry {
  circuit isRevoked(h: Bytes<32>): Boolean;
}
";
        let tree = parse_compact(src).unwrap();
        let symbols = extract_symbols(src, &tree);
        assert!(
            symbols
                .iter()
                .any(|s| s.name == "Helper" && s.kind == CompactSymbolKind::Module),
            "missing module Helper in {symbols:?} (sexp: {})",
            tree.root_node().to_sexp()
        );
        assert!(
            symbols
                .iter()
                .any(|s| s.name == "TrustRegistry" && s.kind == CompactSymbolKind::Contract),
            "missing contract TrustRegistry in {symbols:?} (sexp: {})",
            tree.root_node().to_sexp()
        );
    }

    #[test]
    fn word_and_import_helpers_find_tokens_at_cursor() {
        assert_eq!(
            word_at_position("  const x = persistentHash(a);", Position::new(0, 15)),
            Some("persistentHash".into())
        );
        assert_eq!(
            import_string_at_position(
                "import \"openzeppelin/access/Ownable\" prefix Ownable_;",
                Position::new(0, 14)
            ),
            Some("openzeppelin/access/Ownable".into())
        );
        assert_eq!(
            import_string_at_position("export circuit foo(): [] {}", Position::new(0, 5)),
            None
        );
    }
}
