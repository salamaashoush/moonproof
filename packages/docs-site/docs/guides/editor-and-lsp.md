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
| **Real compiler diagnostics** | Debounced `compactc --skip-zk --vscode` type, syntax, and disclosure checks with `COMPACT_PATH` wired to `.moonproof/deps/`, snapped to exact CST tokens. |
| **Live inline privacy auditing** | Runs `moonproof audit` (`MP001`–`MP005`) after compilation and pins squiggles directly onto `disclose(...)`, `if (...)`, and `persistentCommit(...)` sinks with related-location links back to the `witness` declaration. |
| **Prefixed-import intelligence** | Resolves `import "openzeppelin/access/Ownable" prefix Ownable_;` cross-file — hover, go-to-definition, signature help, and completions work directly on `Ownable_assertOnlyOwner`, `Pausable_assertNotPaused`, etc. |
| **Smart dot-completion** | Type-aware member completions on ledger ADTs (`Counter`, `Map`, `Set`, `HistoricMerkleTree`, `MerkleTree`), `Either`, `Maybe`, user `struct` fields, `enum` variants, and external `contract` interfaces. |
| **Inlay hints & Semantic tokens** | Inferred `: Type` hints on `const` bindings, parameter-name hints on multi-argument calls, and full semantic syntax highlighting. |
| **Quick-fix code actions** | Wrap witness disclosure errors in `persistentHash(...)` or `disclose(...)`, add `[audit] allow` entries straight into `moonproof.toml`, or insert missing `pragma` / `CompactStandardLibrary`. |
| **Circuit cost CodeLens & Hover** | Displays cached `k`, `rows / 2^k`, utilization %, and `!` cliff warnings from `.moonproof-profile` inline above every exported circuit. |
| **Navigation & Refactoring** | Hierarchical document outline, workspace symbol search (`Cmd+T`), folding ranges, document highlights, find all references, and AST-safe symbol rename. |

## Connecting your editor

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

### Zed (`~/.config/zed/settings.json`)

```json
{
  "lsp": {
    "moonproof-lsp": {
      "binary": {
        "path": "moonproof",
        "arguments": ["lsp"]
      }
    }
  }
}
```

### VS Code / Cursor (Generic LSP Client)

Configure any generic stdio LSP client extension (such as `vscode-generic-lsp` or a custom extension) to spawn `moonproof lsp` for `*.compact` files with workspace root `moonproof.toml`.
