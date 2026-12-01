# Moonproof Compact Extension for VS Code & Cursor

First-class IDE support for Midnight `.compact` smart contracts powered by `moonproof lsp` and `moonproof fmt`.

## Features

- **Incremental Tree-sitter parsing & sub-millisecond cached queries** (`TextDocumentSyncKind::INCREMENTAL` + mtime-keyed `WorkspaceCache`)
- **Live compiler diagnostics (`compactc --skip-zk`)** with instant OS process cancellation on rapid typing
- **Static ZK privacy audit (`MP001` / `MP002`)** pinned to exact `disclose(...)` spans with witness back-links and one-click Quick Fixes (`Wrap in disclose(...)`, `Allow in moonproof.toml`)
- **Semantic token highlighting** (both full-document and viewport range) + TextMate fallback grammar
- **Cross-file intelligence**:
  - Go to Definition (`import "..."`, prefixed package calls like `Ownable_initialize`)
  - Go to Implementation (jump from `externalContract.circuitName` across workspace contracts)
  - Workspace-wide Find References & AST-safe Cross-File Rename
  - Call Hierarchy (Incoming & Outgoing calls for circuits, witnesses, and constructors)
  - Auto-import completions for installed `moonproof pkg` modules + Compact snippets
- **Inlay parameter & const type hints**, Signature Help, Document Highlights, Hierarchical Outline, Folding Ranges
- **ZK Circuit Profile CodeLens** (`k=10 · 492/1024 rows (48.0%)`) wired directly to `moonproof profile`
- **Format on Save** via `moonproof fmt`

## Prerequisites

Install the `moonproof` CLI so `moonproof` is available on your `PATH` (or configure `moonproof.path` in VS Code settings).

## Local Development & Packaging

```bash
cd editors/vscode
bun install
bun run check   # TypeScript type-check
bun run build   # Bundle dist/extension.js with esbuild
```

Press **F5** in VS Code with `editors/vscode` open to launch an Extension Development Host, or package a `.vsix`:

```bash
bun run package
code --install-extension moonproof-compact-0.1.0.vsix
```
