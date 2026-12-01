# RFC 0017 — Canonical Compact Formatting (`moonproof fmt`), Migration (`moonproof fixup`) & Compiler-Backed LSP (`moonproof lsp`)

- **Status:** Implemented
- **Date:** 2026-11-30
- **Owner:** Moonproof core

## 1. Motivation

Midnight Compact developers currently lack integrated formatting, migration, and editor intelligence inside `moonproof`:

1. Official upstream Compact toolchains (`~/.compact/versions/<ver>/<triple>/`) already ship native `format-compact` and `fixup-compact` binaries alongside `compactc --skip-zk --vscode`, yet developers have to locate versioned binary paths manually and pass `--compact-path` by hand.
2. Users running the `runtime-ir` fork toolchain (e.g. `0.36.1-runtime-ir.1`) only have `compactc.bin` + `zkir-v3` inside the fork directory; `format-compact` and `fixup-compact` live in the sibling upstream `0.36.1` directory.
3. Editors (VS Code, Cursor, Neovim, Zed) need a single zero-config Language Server (`moonproof lsp`) that combines accurate Tree-sitter parsing (`tree-sitter-compact`), real compiler type/disclosure diagnostics (`compactc --skip-zk --vscode`), **live inline `MP001`–`MP005` privacy audit diagnostics**, native `format-compact` formatting, package-aware import completions, and `.moonproof-profile` circuit cost annotations.

## 2. Verified Upstream & Toolchain Facts

Direct inspection of `~/.compact/versions/` (`0.36.1` and `0.36.1-runtime-ir.1`):

- **`format-compact`**:
  - Signature: `format-compact [--line-length <n>] [--vscode] <source-pathname> [ <target-pathname> ]`
  - Omitting `<target-pathname>` writes formatted Compact source to **stdout** (enabling non-destructive `--check`, `--diff`, and LSP `textDocument/formatting`).
  - Default line length: `100`.
- **`fixup-compact`**:
  - Signature: `fixup-compact [--update-Uint-ranges] [--compact-path <search list>] [--line-length <n>] [--vscode] <source-pathname> [ <target-pathname> ]`
  - Migrates Compact source syntax for newer language versions and formats it; omitting `<target-pathname>` writes migrated source to **stdout**.
- **`compactc --skip-zk --vscode`**:
  - Emits single-line diagnostics on stderr:
    - `Exception: <file> line <L> char <C>: <message>`
    - `Warning: <file> line <L> char <C>: <message>`
  - Skips proving key generation (`--skip-zk`) while still running full parsing, type-checking, disclosure checking, and emitting `runtime-ir.cbor` / `contract/index.js` into a scratch output directory.
- **Rust ecosystem crates**:
  - `tree-sitter-compact = "0.3"` + `tree-sitter = "0.25"` (concrete syntax tree for Compact).
  - `tower-lsp-server = "0.23"` (actively maintained async LSP server over stdio with `ls-types`).

## 3. Architecture

### 3.1 `crates/compactc-runner` — Single Source of Truth for Toolchain Binaries

Extend `moonproof-compactc-runner` with zero duplication:

1. **Tool resolution (`resolve_format_compact()`, `resolve_fixup_compact()`)**:
   - Resolution order:
     1. `$PATH` (`format-compact` / `fixup-compact`)
     2. Active toolchain version (`~/.compact/active-version`)
     3. Matching upstream base version when active version has a fork suffix (e.g. `0.36.1-runtime-ir.1` → `0.36.1`)
     4. Most recent installed version under `~/.compact/versions/` containing the binary
2. **Formatting & Migration runners**:
   - `format_source(source: &Path, options: &FormatOptions) -> Result<String>` (runs `format-compact`, returns formatted stdout; parses `--vscode` errors cleanly).
   - `format_text(text: &str, options: &FormatOptions) -> Result<String>` (writes to a temp `.compact` file for unsaved LSP buffers).
   - `fixup_source(source: &Path, options: &FixupOptions) -> Result<String>` (forwards `--update-Uint-ranges`, `--line-length`, and `--compact-path` via `build_compact_path`).
3. **Compiler diagnostic runner & parser**:
   - `CompilerDiagnostic { file, line, column, severity, message }`
   - `parse_vscode_diagnostics(output: &str) -> Vec<CompilerDiagnostic>` (handles `Exception:` / `Warning:` single-line `--vscode` format and fallback generic errors).
   - `check_source_with_options(source: &Path, out_dir: &Path, options: &CompileOptions) -> Result<CheckOutput>` running `compactc --skip-zk --vscode` with `--compact-path`.

### 3.2 CLI Commands (`crates/cli`)

- **`moonproof fmt [PATHS...]`**:
  - Discovers `.compact` files from explicit `PATHS...`, or `[contracts.*]` + `contracts/**/*.compact` when omitted.
  - Flags: `--check` (exit non-zero if any file differs; CI mode), `--diff` (unified diff preview), `--line-length <N>` (default `100`), `--stdin` (read from stdin, write formatted output to stdout).
  - Never rewrites unchanged files (preserves mtimes so `compactc` incremental caching stays hot).
  - Supports global `--json` with `{ files_checked, files_changed, files: [...] }`.
- **`moonproof fixup [PATHS...]`**:
  - Automatically injects `--compact-path <project>/.moonproof/deps` from `moonproof.toml` / `moonproof pkg`.
  - Flags: `--check` (preview only, exit non-zero if changes needed), `--diff` (unified diff preview), `--update-uint-ranges` (forwards `--update-Uint-ranges`), `--line-length <N>`.
  - Supports global `--json`.
- **`moonproof lsp`**:
  - Starts the stdio Language Server (`moonproof_lsp::serve_stdio().await`), routing all tracing diagnostics strictly to `stderr` so `stdout` carries pure JSON-RPC framing.

### 3.3 Dedicated `crates/lsp` (`moonproof-lsp`)

A standalone toolchain crate (strictly outside runtime/WASM dependency graphs, `#![forbid(unsafe_code)]`) implementing `tower_lsp_server::LanguageServer`:

| Capability | Backing implementation |
| --- | --- |
| **Diagnostics (Compiler)** | Debounced (~250ms) background task running `compactc --skip-zk --vscode` with project `COMPACT_PATH` against a scratch copy preserving sibling relative imports. |
| **Diagnostics (Live Privacy Audit)** | When compiler check succeeds and produces `runtime-ir.cbor` or `contract/index.js`, loads `RuntimeIr` and runs `moonproof_contracts::audit::audit_ir` (honoring `[audit] allow`), mapping each `MP001`–`MP005` finding directly onto the matching `circuit` or `witness` line from the Tree-sitter CST. |
| **Document Symbols** | `tree-sitter-compact` CST walk extracting `circuit`, `witness`, `ledger`, `struct`, `enum`, `module`, `contract`, and `constructor` declarations with accurate ranges. |
| **Formatting** | `textDocument/formatting` powered by `format-compact` (honoring editor `tabSize` / default line length). |
| **Go-to-Definition** | In-file symbol resolution from CST declarations (`circuit`, `witness`, `ledger`, `struct`, `enum`, `contract`) + `import "..."` path resolution into relative files and `.moonproof/deps/`. |
| **Hover** | Declaration signature + doc-comment preview for local symbols, plus built-in Compact stdlib reference (`disclose`, `persistentHash`, `persistentCommit`, `Counter`, `Map`, `Set`, `HistoricMerkleTree`, `MerkleTreePath`, `ZswapCoinPublicKey`, `ContractAddress`, `Either`, `Maybe`, `Opaque`, `Bytes`, `Uint`, `Field`) and cached `.moonproof-profile` `k`/rows/utilization stats when hovering an exported circuit! |
| **Completions** | Context-aware completions: local CST symbols, Compact keywords/builtins/ADTs, and installed `[dependencies]` module paths inside `import "..."` strings. |
| **Folding Ranges** | CST block nodes (`circuit`, `module`, `struct`, `enum`, `contract`, `constructor`, multi-line comments). |
| **CodeLens** | Inline circuit metadata lenses on exported circuits showing cached `.moonproof-profile` `k` / rows / utilization (and `!` cliff warning) when `.moonproof-profile` exists in the project root. |
| **Incremental Sync & Warm Cache** | `TextDocumentSyncKind::INCREMENTAL` updating a persistent `tree_sitter::Tree` via `Tree::edit`, paired with an mtime-keyed `WorkspaceCache` invalidated on `workspace/didChangeWatchedFiles` and cancellation-safe `tokio::process::Command::kill_on_drop(true)` compiler runs with content-hash deduplication. |
| **Cross-File Intelligence** | `textDocument/implementation` resolving external contract calls to workspace `export circuit` definitions, workspace-wide `textDocument/references` and AST-safe cross-file `textDocument/rename` honoring unsaved buffers, `callHierarchy` (`prepare` / `incomingCalls` / `outgoingCalls`), `semanticTokens/range`, auto-import completion edits, and Compact snippet completions. |
| **VS Code / Cursor Extension** | Turnkey TypeScript client under `editors/vscode/` with TextMate grammar, language config, file watchers, status bar, and clickable `moonproof.*` commands. |
| **Zed Extension** | Native `wasm32-wasip2` Zed extension under `editors/zed/` using `zed_extension_api`, pinned `tree-sitter-compact` grammar, verified `highlights.scm` / `brackets.scm` / `indents.scm` / `outline.scm` queries, and `LspSettings`-aware `moonproof lsp` launcher. |

## 4. Non-Goals & Boundaries

- Zero runtime/WASM impact: `crates/lsp` is strictly a toolchain crate and never depended upon by `crates/runtime`, `crates/runtime-ir`, `packages/runtime`, or `packages/node`.
- Zero `unsafe_code` (`unsafe_code = "forbid"`).
- No toy regex formatter: all formatting and migration delegate directly to official `format-compact` and `fixup-compact`.

## 5. Verification Plan

1. Unit tests in `crates/compactc-runner`: binary resolution fallback (`fork` → upstream base), `--vscode` diagnostic parser (`Exception:`, `Warning:`, multi-line), real `format_text` / `fixup_source` round-trip when toolchain is installed.
2. Unit & integration tests in `crates/lsp`: `tree-sitter-compact` CST symbol extraction, hover, completions, import path resolution, `.moonproof-profile` circuit lens lookup, live compiler + `MP001`–`MP005` diagnostic mapping, and full JSON-RPC stdio initialize → didOpen → documentSymbol → formatting → shutdown round-trip.
3. CLI tests in `crates/cli`: clap parsing for `fmt`, `fixup`, `lsp`, plus real end-to-end smoke test against `../OwlID` (`moonproof fmt --check`, `moonproof fixup --check`).
4. Full `cargo clippy --all-targets -- -D warnings`, all 3 `cargo xtask` boundary gates, and docs-site regeneration (`bun run docs:generate && bun run docs:check && bun run docs:build`).
