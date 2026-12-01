# Editor Setup, Formatting & LSP

Moonproof ships first-class IDE intelligence (`moonproof lsp`), canonical formatting (`moonproof fmt`), and language migration (`moonproof fixup`) in the same single binary — zero Node.js required.

## Formatting & Migration (`moonproof fmt` / `moonproof fixup`)

`moonproof fmt` and `moonproof fixup` delegate directly to the native `format-compact` and `fixup-compact` binaries shipped in your installed Compact toolchain (automatically falling back from a `runtime-ir` fork install to the matching upstream base version):

```bash
# Format all project `.compact` files in place (preserves mtimes for unchanged files)
moonproof fmt

# CI formatting gate with unified diff preview
moonproof fmt --check --diff
moonproof fmt --check --json

# Format stdin -> stdout (ideal for editor format-on-save hooks)
moonproof fmt --stdin < contracts/counter.compact

# Migrate Compact syntax for newer compiler versions (auto-wires COMPACT_PATH from moonproof pkg)
moonproof fixup --check --diff
moonproof fixup --update-uint-ranges
```

## Language Server (`moonproof lsp`)

`moonproof lsp` is a compiler-backed Language Server Protocol (LSP) server over stdio combining `tree-sitter-compact` syntax analysis with real `compactc --skip-zk --vscode` diagnostics and live `MP001`–`MP005` privacy auditing:

| Feature | What it provides |
| --- | --- |
| **Incremental engine & warm cache** | `TextDocumentSyncKind::INCREMENTAL` with persistent Tree-sitter CST (`Tree::edit`) and an mtime-keyed `WorkspaceCache` (`moonproof.toml`, `.moonproof-profile`, `.moonproof/deps/`) invalidated via `didChangeWatchedFiles` for sub-millisecond hover, completion, and navigation. |
| **Real compiler diagnostics (cancellable)** | Debounced `compactc --skip-zk --vscode` checks with `COMPACT_PATH` wired to `.moonproof/deps/`, content-hash deduplication, and immediate OS child-process cancellation (`kill_on_drop`) on rapid typing. |
| **Live inline privacy auditing** | Runs `moonproof audit` (`MP001`–`MP005`) after compilation and pins squiggles directly onto `disclose(...)`, `if (...)`, and `persistentCommit(...)` sinks with related-location links back to the `witness` declaration. |
| **Cross-file intelligence & Go to Implementation** | Resolves `import "openzeppelin/access/Ownable" prefix Ownable_;` cross-file, jumps from external contract calls (`trustRegistry.isRevoked`) straight to `export circuit isRevoked` (`textDocument/implementation`), and powers workspace-wide Find References & AST-safe Cross-File Rename (respecting unsaved buffers). |
| **Call Hierarchy** | `prepareCallHierarchy`, `incomingCalls`, and `outgoingCalls` across circuits, constructors, and private witnesses across the entire workspace. |
| **Smart completions, Auto-imports & Snippets** | Type-aware dot-completions on ledger ADTs (`Counter`, `Map`, `Set`, `HistoricMerkleTree`, `MerkleTree`), `Either`, `Maybe`, user `struct` fields, `enum` variants, and external `contract` interfaces — plus auto-import edits inserting `import "<pkg>" prefix <Mod>_;` and Compact snippets (`ecirc`, `wit`, `led`, `str`, `enm`). |
| **Inlay hints & Semantic tokens (full + range)** | Inferred `: Type` hints on `const` bindings, parameter-name hints on multi-argument calls, and both full-document and viewport (`semanticTokens/range`) semantic highlighting. |
| **Quick-fix code actions** | Wrap witness disclosure errors in `persistentHash(...)` or `disclose(...)`, add `[audit] allow` entries straight into `moonproof.toml`, or insert missing `pragma` / `CompactStandardLibrary`. |
| **Circuit cost CodeLens & Hover** | Displays cached `k`, `rows / 2^k`, utilization %, and `!` cliff warnings from `.moonproof-profile` inline above every exported circuit, wired directly to `moonproof profile`. |

## Connecting your editor

### VS Code & Cursor (First-Class Extension)

Moonproof ships a dedicated TypeScript VS Code / Cursor extension in `editors/vscode/` with a Compact TextMate grammar, language configuration, file watchers (`moonproof.toml`, `moonproof.lock`, `.moonproof-profile`, `**/*.compact`), clickable CodeLens actions, and Command Palette commands (`Moonproof: Profile Circuits`, `Run Contract Tests`, `Run Privacy Audit`, `Check Contracts`, `Format Compact Files`, `Restart Compact Language Server`).

Build or install it locally:

```bash
cd editors/vscode
bun install
bun run build
bun run package
code --install-extension moonproof-compact-0.1.0.vsix
```

Configure `moonproof.path` in VS Code settings if the `moonproof` binary is not on your default `PATH`.

### Neovim (`nvim-lspconfig` / native `vim.lsp.config`)

```lua
vim.lsp.config('moonproof', {
  cmd = { 'moonproof', 'lsp' },
  filetypes = { 'compact' },
  root_markers = { 'moonproof.toml', '.git' },
})
vim.lsp.enable('moonproof')
```

### Helix (`~/.config/helix/languages.toml`)

```toml
[language-server.moonproof-lsp]
command = "moonproof"
args = ["lsp"]

[[language]]
name = "compact"
scope = "source.compact"
file-types = ["compact"]
roots = ["moonproof.toml", ".git"]
language-servers = ["moonproof-lsp"]
formatter = { command = "moonproof", args = ["fmt", "--stdin"] }
```

### Zed (First-Class Extension)

Moonproof ships a native Zed extension in `editors/zed/` (`wasm32-wasip2` + pinned `tree-sitter-compact` grammar with `highlights.scm`, `brackets.scm`, `indents.scm`, `outline.scm`, `textobjects.scm`, gutter ▶ `runnables.scm` + `tasks.json`, syntax-highlighted completion/symbol labels, and dynamic watched-file registration).

Install it directly in Zed:

1. Open Command Palette (`Cmd+Shift+P` / `Ctrl+Shift+P`) → **`zed: install dev extension`**.
2. Select the `editors/zed` directory.

Optional overrides in `~/.config/zed/settings.json` (format-on-save + custom binary path):

```json
{
  "lsp": {
    "moonproof-lsp": {
      "binary": {
        "path": "moonproof",
        "arguments": ["lsp"]
      }
    }
  },
  "languages": {
    "Compact": {
      "format_on_save": "on",
      "formatter": "language_server"
    }
  }
}
```
