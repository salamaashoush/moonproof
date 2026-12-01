# Contributing to Moonproof

Thank you for your interest in contributing to Moonproof! Whether you are fixing a bug, adding a Compact language check, improving documentation, or refining a language binding, contributions are welcome.

## Prerequisites

- **Rust** (latest stable toolchain — workspace uses Rust 2021 / 2024 editions)
- **Bun** (`>= 1.2`) for TypeScript packages (`packages/sdk`, `packages/midnight-js-provider`, `packages/docs-site`, `editors/vscode`)
- **`compactc`** (optional for most Rust unit tests; install and pin via `moonproof toolchain install`)
- **Docker** (optional — only required for `moonproof dev` and `#[ignore]` live devnet integration tests)

## Getting Started

```bash
git clone https://github.com/salamaashoush/moonproof.git
cd moonproof

# Check the workspace compiles
cargo check --workspace

# Run unit tests
cargo test --workspace --lib
```

## Architecture Invariants

CI enforces three structural invariants via `cargo xtask`. Run them locally before opening a PR:

```bash
cargo xtask check-ledger-boundary   # Only crates/ledger may depend on midnight-* crates
cargo xtask check-runtime-boundary  # Runtime crates must stay free of toolchain/CLI deps & within WASM budget
cargo xtask check-debug-secrets     # Secret<T> types must never leak via #[derive(Debug)]
```

Additional guidelines:

- **No `unsafe`:** Workspace lints enforce `unsafe_code = "forbid"` across Rust crates (FFI/NAPI boundaries are the only exceptions).
- **Clippy clean:** `cargo clippy --workspace --all-targets -- -D warnings` must pass.
- **Formatting:** Run `cargo fmt --all` before committing.
- **Docs site:** If you add or change CLI commands, config keys, proof-server routes, or privacy rules, run:
  ```bash
  bun run docs:generate
  bun run docs:check
  bun run docs:build
  ```
- **No planning IDs in code:** Describe what the code does — do not reference internal RFC, phase, or roadmap numbers in source comments.
- See [docs/RULES.md](docs/RULES.md) and [CLAUDE.md](CLAUDE.md) for deeper architectural details.

## Submitting a Pull Request

1. Fork the repository and create a branch from `main`.
2. Keep PRs focused and include tests for new behavior or bug fixes.
3. Verify formatting, clippy, tests, and the three `cargo xtask` checks pass.
4. Fill out the PR template describing the change and how it was tested.

## Licensing

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion in Moonproof, as defined in the Apache-2.0 license, shall be dual-licensed under the [MIT License](LICENSE-MIT) and the [Apache License, Version 2.0](LICENSE-APACHE), without any additional terms or conditions.
