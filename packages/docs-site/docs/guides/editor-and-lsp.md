---
title: Editor Setup, Formatting & LSP
description: Format and migrate Compact contracts, connect the compiler-backed moonproof lsp server to VS Code, Cursor, Zed, Neovim, or Helix, and prototype in the browser playground.
---

# Editor Setup, Formatting & LSP

Moonproof bundles compiler-backed IDE intelligence (`moonproof lsp`), canonical formatting (`moonproof fmt`), and syntax migration (`moonproof fixup`) in the same native binary with zero Node.js required. For zero-install prototyping, the same toolchain also compiles to WebAssembly in the Moonproof Browser Playground.

## Formatting & migration (`moonproof fmt` / `moonproof fixup`)

`moonproof fmt` and `moonproof fixup` invoke the native `format-compact` and `fixup-compact` binaries from your installed Compact toolchain (falling back automatically from a `MoonIr` fork install to the matching upstream base version):

```bash title="Shell"
# Format all project `.compact` files in place (preserves mtimes for unchanged files)
moonproof fmt

# CI formatting check with unified diff preview
moonproof fmt --check --diff
moonproof fmt --check --json

# Format stdin -> stdout (for editor format-on-save hooks)
moonproof fmt --stdin < contracts/counter.compact

# Migrate Compact syntax for newer compiler versions (auto-wires COMPACT_PATH)
moonproof fixup --check --diff
moonproof fixup --update-uint-ranges
```

## Language Server (`moonproof lsp`)

`moonproof lsp` serves Language Server Protocol diagnostics and navigation over stdio, combining `tree-sitter-compact` syntax analysis with real `compactc --skip-zk --vscode` compilation and live `MP001`–`MP005` privacy auditing:

| Capability | What it provides |
| --- | --- |
| **Incremental engine & warm cache** | `TextDocumentSyncKind::INCREMENTAL` with persistent Tree-sitter CST (`Tree::edit`) and an mtime-keyed `WorkspaceCache` (`moonproof.toml`, `.moonproof-profile`, `.moonproof/deps/`) invalidated via `didChangeWatchedFiles` for sub-millisecond hover, completion, and navigation. |
| **Cancellable compiler diagnostics** | Debounced `compactc --skip-zk --vscode` checks with `COMPACT_PATH` wired to `.moonproof/deps/`, content-hash deduplication, and immediate child-process cancellation (`kill_on_drop`) while typing. |
| **Live inline privacy auditing** | Runs static `MP001`–`MP005` auditing after compilation and pins diagnostics onto `disclose(...)`, `if (...)`, and `persistentCommit(...)` sinks with related-location links back to the `witness` declaration. |
| **Cross-file navigation & Go to Implementation** | Resolves `import "openzeppelin/access/Ownable" prefix Ownable_;` cross-file, jumps from external contract calls (`trustRegistry.isRevoked`) directly to `export circuit isRevoked` (`textDocument/implementation`), and powers workspace-wide Find References and AST-safe Cross-File Rename across unsaved buffers. |
| **Call hierarchy** | `prepareCallHierarchy`, `incomingCalls`, and `outgoingCalls` across circuits, constructors, and private witnesses workspace-wide. |
| **Type-aware completions, auto-imports & snippets** | Dot-completions on ledger ADTs (`Counter`, `Map`, `Set`, `HistoricMerkleTree`, `MerkleTree`), `Either`, `Maybe`, `struct` fields, `enum` variants, and external `contract` interfaces, plus auto-import edits inserting `import "<pkg>" prefix <Mod>_;` and snippets (`ecirc`, `wit`, `led`, `str`, `enm`). |
| **Inlay hints & semantic tokens** | Inferred `: Type` hints on `const` bindings, parameter-name hints on multi-argument calls, and full-document plus viewport (`semanticTokens/range`) semantic highlighting. |
| **Quick-fix code actions** | Wrap witness disclosures in `persistentHash(...)` or `disclose(...)`, add `[audit] allow` entries directly into `moonproof.toml`, or insert missing `pragma` and `CompactStandardLibrary` imports. |
| **Circuit cost CodeLens & hover** | Shows cached `k`, `rows / 2^k`, utilization %, and `!` cliff alerts from `.moonproof-profile` above every exported circuit, wired directly to `moonproof profile`. |

## Connecting your editor

### VS Code & Cursor

Moonproof ships a dedicated VS Code / Cursor extension in `editors/vscode/` with a Compact TextMate grammar, language configuration, file watchers (`moonproof.toml`, `moonproof.lock`, `.moonproof-profile`, `**/*.compact`), clickable CodeLens actions, and Command Palette commands (`Moonproof: Profile Circuits`, `Run Contract Tests`, `Run Privacy Audit`, `Check Contracts`, `Format Compact Files`, `Restart Compact Language Server`).

Build and install locally:

```bash title="Shell"
cd editors/vscode
bun install
bun run build
bun run package
code --install-extension moonproof-compact-0.1.0.vsix
```

Set `moonproof.path` in VS Code settings if `moonproof` is outside your default `PATH`.

### Zed

Moonproof ships a native Zed extension in `editors/zed/` (`wasm32-wasip2` plus a pinned `tree-sitter-compact` grammar with highlights, brackets, indents, outline, textobjects, gutter runnables, and dynamic watched-file registration).

Install directly in Zed:
1. Open the Command Palette (`Cmd+Shift+P` / `Ctrl+Shift+P`) and select **`zed: install dev extension`**.
2. Point it at the `editors/zed` directory.

Optional format-on-save and binary overrides in `~/.config/zed/settings.json`:

```json title="~/.config/zed/settings.json"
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

### Neovim (`vim.lsp.config`)

```lua title="init.lua"
vim.lsp.config('moonproof', {
  cmd = { 'moonproof', 'lsp' },
  filetypes = { 'compact' },
  root_markers = { 'moonproof.toml', '.git' },
})
vim.lsp.enable('moonproof')
```

### Helix

```toml title="~/.config/helix/languages.toml"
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

## Moonproof Browser Playground (`playground-wasm`)

For zero-install prototyping, interactive docs, or sharing reproducible contract examples, `crates/playground-wasm` compiles the core Moonproof toolchain into a browser Web Worker (`Playground` and `LanguageServer` WASM classes):

- **In-browser Ledger 9 simulation:** Loads `contract.mpir` or lifts stock `contract/index.js` directly in the browser with BIP-39 dev accounts, snapshots, time travel, and `-vvv` execution traces.
- **Browser LSP & privacy auditing:** Runs the `LanguageServer` JSON-RPC 2.0 server alongside both static (`MP001`–`MP005`) and dynamic runtime privacy checks.
- **Live 5D profiling, coverage & codegen:** Inspects Halo2 `k`/row budgets, collects deep IR branch and `assert` coverage, and previews typed bindings across all 9 target languages without leaving the browser tab.
