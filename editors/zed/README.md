# Moonproof Compact Extension for Zed

First-class Zed editor extension for Midnight `.compact` smart contracts powered by `tree-sitter-compact` and `moonproof lsp`.

## Features

- **Native Tree-sitter grammar & queries** (`highlights.scm`, `brackets.scm`, `indents.scm`, `outline.scm`, `textobjects.scm`) for Midnight Compact
- **Gutter ▶ Run buttons & Zed Tasks** (`runnables.scm` + `tasks.json`) on every `export circuit` and contract header to run `moonproof profile`, `moonproof test`, `moonproof audit`, `moonproof check`, and `moonproof fmt`
- **Syntax-colored Completion & Symbol Picker labels** (`label_for_completion` / `label_for_symbol`)
- **Compiler-backed `moonproof lsp`** over stdio (with automatic dynamic `workspace/didChangeWatchedFiles` registration for `moonproof.toml`, `moonproof.lock`, `.moonproof-profile`, and `**/*.compact`):
  - Incremental Tree-sitter sync & mtime-keyed `WorkspaceCache`
  - Live `compactc --skip-zk --vscode` diagnostics with immediate cancellation on rapid typing
  - Live `MP001`–`MP005` privacy audit diagnostics with Quick Fixes (`Wrap in disclose(...)`, `Allow in moonproof.toml`)
  - Cross-file Go to Definition, Go to Implementation, Find References, Rename, and Call Hierarchy
  - Auto-import completions for `moonproof pkg` dependencies, dot-completions, snippets, inlay hints, signature help, semantic tokens, and `.moonproof-profile` circuit cost CodeLens
  - Formatting via `moonproof fmt`

## Installing in Zed (Dev Extension)

1. Ensure `moonproof` is installed on your `PATH` (or configure `lsp.moonproof-lsp.binary.path` below).
2. Open Zed → Command Palette (`Cmd+Shift+P` / `Ctrl+Shift+P`) → **`zed: install dev extension`**.
3. Select the `editors/zed` directory from this repository.

Zed compiles `editors/zed` to `wasm32-wasip2` and fetches the pinned `compact` Tree-sitter grammar automatically.

## Optional Zed Settings (`~/.config/zed/settings.json`)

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

## Verifying the WASM Build Locally

```bash
cd editors/zed
rustup target add wasm32-wasip2
cargo build --release --target wasm32-wasip2
```
