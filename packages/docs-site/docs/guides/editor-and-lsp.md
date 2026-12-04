---
title: Editor Setup, Formatting & LSP
description: Format and migrate Compact contracts, connect the compiler-backed moonproof lsp server to VS Code, Cursor, Zed, Neovim, or Helix, and launch the browser playground.
---

# Editor Setup, Formatting & LSP

Moonproof bundles compiler-backed IDE intelligence (`moonproof lsp`), canonical formatting (`moonproof fmt`), and syntax migration (`moonproof fixup`) in one native binary with zero Node.js required. For zero-install prototyping, see the [Browser Web Playground IDE](/guides/playground).

## Formatting & Migration (`moonproof fmt` / `moonproof fixup`)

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

`moonproof lsp` serves Language Server Protocol requests over stdio, combining incremental `tree-sitter-compact` parsing with debounced `compactc --skip-zk --vscode` compilation and live `MP001`–`MP005` privacy auditing.

### Full LSP Capabilities

| Capability | Protocol Method / Option | What It Provides |
| --- | --- | --- |
| **Incremental sync & warm cache** | `textDocumentSync` (`INCREMENTAL`) | Persistent Tree-sitter CST updated in place (`Tree::edit`) backed by an mtime-keyed `WorkspaceCache` (`moonproof.toml`, `.moonproof-profile`, `.moonproof/deps/`). |
| **Compiler & privacy diagnostics** | `textDocument/publishDiagnostics` | 200ms debounced `compactc --skip-zk --vscode` checks with `COMPACT_PATH` wired to `.moonproof/deps/`, content-hash deduplication, immediate `kill_on_drop` cancellation while typing, and inline `MP001`–`MP005` privacy diagnostics with `related_information` links back to the `witness` declaration. |
| **Hover with circuit profile** | `hoverProvider` | Displays symbol signatures, doc comments, builtin docs, and cached `.moonproof-profile` cost (`k`, `rows / 2^k`, utilization %, and `near k-cliff!` warning) on exported circuits. |
| **Go to Definition** | `definitionProvider` | Jumps to local declarations, cross-file prefixed imports (`Ownable_initialize`), and `import "..."` target files. |
| **Go to Implementation** | `implementationProvider` | Resolves prefixed imports and jumps from external contract calls (such as `trustRegistry.isRevoked`) directly to matching `export circuit` definitions across the workspace. |
| **Find References** | `referencesProvider` | Workspace-wide reference search across disk files and unsaved open buffers. |
| **Document Highlights** | `documentHighlightProvider` | Highlights all identifier occurrences in the active buffer, distinguishing `READ` and `WRITE` sites. |
| **Document Symbols** | `documentSymbolProvider` | Nested outline of circuits, constructors, witnesses, ledger fields, structs, enums, modules, contracts, and type aliases. |
| **Workspace Symbols** | `workspaceSymbolProvider` | Workspace-wide symbol search across project contracts (`workspace/symbol`). |
| **Folding Ranges** | `foldingRangeProvider` | Syntax-aware folding for circuit bodies, structs, enums, and modules. |
| **Document Formatting** | `documentFormattingProvider` | Canonical formatting powered by `format-compact`. |
| **Smart Completions** | `completionProvider` | Triggers on `"`, `/`, `.`, and `_`. Offers `moonproof pkg` import paths, dot-completions on ledger ADTs (`Counter`, `Map`, `Set`, `HistoricMerkleTree`, `MerkleTree`), `Either`, `Maybe`, `ZswapCoinPublicKey`, `ContractAddress`, user structs, enums, and external contracts, auto-import edits, keywords, and 8 Compact snippets. |
| **Signature Help** | `signatureHelpProvider` | Triggers on `(` and `,` with active parameter highlighting for local/imported circuits, witnesses, builtins, ADT methods, and external contract calls. |
| **Inlay Hints** | `inlayHintProvider` | Shows inferred `: Type` hints on unannotated `const` bindings and parameter-name hints on multi-argument calls. |
| **Semantic Tokens (Full & Range)** | `semanticTokensProvider` | 17 semantic token types and 3 modifiers across the whole document (`semanticTokens/full`) or visible viewport (`semanticTokens/range`). |
| **Quick-Fix Code Actions** | `codeActionProvider` | Wraps undisclosed witnesses in `disclose(persistentHash(...))` or `disclose(...)`, appends `[audit] allow` entries directly into `moonproof.toml`, and inserts missing `pragma language_version >= 0.28;` or `import CompactStandardLibrary;` boilerplate. |
| **Cross-File Rename** | `renameProvider` (`prepareProvider`) | Validates identifiers against Compact keywords and performs AST-safe workspace-wide renames across open and saved files. |
| **Call Hierarchy** | `callHierarchyProvider` | `prepareCallHierarchy`, `incomingCalls`, and `outgoingCalls` across circuits, constructors, and witnesses workspace-wide. |
| **Circuit Cost CodeLens** | `codeLensProvider` | Displays cached `k`, `rows / 2^k`, utilization %, and `!` cliff alerts from `.moonproof-profile` above exported circuits, invoking `moonproof.profile`. |
| **Dynamic File Watchers** | `workspace/didChangeWatchedFiles` | Dynamically registers watchers for `**/moonproof.toml`, `**/moonproof.lock`, `**/.moonproof-profile`, and `**/*.compact` when supported by the client to invalidate caches and re-check open documents. |

### Built-in Completion Snippets

`moonproof lsp` ships 8 Compact snippet completions:

| Trigger | Expands To |
| --- | --- |
| `export circuit` | Exported provable circuit declaration |
| `circuit` | Internal helper circuit declaration |
| `export ledger` | Exported public ledger state declaration |
| `witness` | Private off-chain witness declaration |
| `assert` | In-circuit constraint assertion with message |
| `export struct` | Exported Compact struct definition |
| `export enum` | Exported Compact enum definition |
| `contract` | External cross-contract interface declaration |

## Connecting Your Editor

### VS Code & Cursor

The dedicated extension in `editors/vscode/` provides a Compact TextMate grammar, language configuration, file watchers (`**/{moonproof.toml,moonproof.lock,.moonproof-profile,*.compact}`), clickable circuit profile CodeLens actions, a status bar indicator (click to restart the language server), a reusable `"Moonproof"` integrated terminal for CLI tasks, and a `"Moonproof Compact LSP"` output channel.

#### Command Palette Commands

| Command Title | Command ID | Action |
| --- | --- | --- |
| **Moonproof: Profile Circuits (k & Row Utilization)** | `moonproof.profile` | Runs `moonproof profile` in the `"Moonproof"` terminal |
| **Moonproof: Run Contract Tests** | `moonproof.test` | Runs `moonproof test` |
| **Moonproof: Run Privacy Audit** | `moonproof.audit` | Runs `moonproof audit` |
| **Moonproof: Check Contracts** | `moonproof.check` | Runs `moonproof check` |
| **Moonproof: Format Compact Files** | `moonproof.fmt` | Runs `moonproof fmt` |
| **Moonproof: Restart Compact Language Server** | `moonproof.restartServer` | Restarts `moonproof lsp` cleanly |

#### Extension Settings

| Setting | Default | Description |
| --- | --- | --- |
| `moonproof.path` | `"moonproof"` | Path to the `moonproof` CLI binary (restarts the LSP automatically when changed). |
| `moonproof.trace.server` | `"off"` | Traces JSON-RPC communication between VS Code and `moonproof lsp` (`"off"`, `"messages"`, or `"verbose"`). |

#### Install or Build Locally

Download the latest prebuilt `moonproof-compact-v0.2.1.vsix` from [GitHub Releases](https://github.com/salamaashoush/moonproof/releases) and install it directly, or package it from source:

```bash title="Shell"
# Install a downloaded release VSIX:
code --install-extension moonproof-compact-v0.2.1.vsix

# Or build and package from a local checkout:
cd editors/vscode
bun install
bun run build
bun run package
code --install-extension moonproof-compact-v0.2.1.vsix
```

### Zed

The native Zed extension in `editors/zed/` compiles to `wasm32-wasip2` and pins the `compact-tree-sitter` grammar with query files for `highlights`, `brackets`, `indents`, `outline`, `textobjects`, and `runnables`.

- **Syntax-highlighted completion & outline labels:** `editors/zed/src/lib.rs` renders styled completion details and prefixed outline symbols (`circuit`, `ledger`, `struct`, `enum`, `contract`, `module`, `type`).
- **Gutter runnables & 5 preconfigured tasks:** `editors/zed/languages/compact/tasks.json` wires five tasks directly to gutter play buttons on exported circuits (`compact-circuit`) and the file `pragma` (`compact-contract`):

| Zed Task | Command | Gutter Tag(s) |
| --- | --- | --- |
| **Moonproof: Profile Circuits (k & Row Utilization)** | `moonproof profile` | `compact-circuit`, `compact-contract` |
| **Moonproof: Run Contract Tests** | `moonproof test` | `compact-circuit`, `compact-contract` |
| **Moonproof: Run Privacy Audit** | `moonproof audit` | `compact-circuit`, `compact-contract` |
| **Moonproof: Check Contracts** | `moonproof check` | `compact-contract` |
| **Moonproof: Format Compact File** | `moonproof fmt $ZED_FILE` | `compact-contract` |

#### Install in Zed

1. Open the Command Palette (`Cmd+Shift+P` / `Ctrl+Shift+P`) and select **`zed: install dev extension`**.
2. Point it at the `editors/zed` directory.

Optional binary overrides (`path`, `arguments`, `env`) and format-on-save in `~/.config/zed/settings.json`:

```json title="~/.config/zed/settings.json"
{
  "lsp": {
    "moonproof-lsp": {
      "binary": {
        "path": "moonproof",
        "arguments": ["lsp"],
        "env": {
          "RUST_LOG": "info"
        }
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

## Browser Playground IDE

For zero-install prototyping, live React dApp previews, in-browser Ledger 9 simulation, and shareable workspaces, Moonproof compiles its simulator, auditor, ZKIR profiler, and Compact LSP to WebAssembly in the [Browser Web Playground IDE](/guides/playground).
