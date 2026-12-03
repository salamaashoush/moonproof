---
title: Compact Package Manager
description: Manage Compact library dependencies from git, HTTPS npm tarballs, or local paths without Node.js, locked by canonical SHA-256 checksums in moonproof.lock.
---

# Compact Package Manager (`moonproof pkg`)

Moonproof includes a native, **Node-free Compact package manager** that replaces manual `contracts/lib/` copy-pasting and `node_modules/` trees with deterministic, SHA-256-verified dependencies wired straight into `compactc --compact-path`.

## Adding dependencies

Add libraries via `moonproof pkg add` or edit `[dependencies]` in `moonproof.toml` directly.

### Git repository

Supports `rev`, `tag`, `branch`, and optional `subdir`:

```bash title="Shell"
moonproof pkg add openzeppelin \
  --git https://github.com/OpenZeppelin/compact-contracts \
  --rev d6c2e0f00783845eb9ca07d1ae9cebc4bf9623f6 \
  --subdir contracts/src
```

### npm registry package (pure HTTPS + gzip + tar)

Fetches unscoped or scoped (`@scope/name`) tarballs directly over HTTPS with zero Node.js or npm binary dependency. Pass `--registry <url>` to target a private or mirror registry:

```bash title="Shell"
moonproof pkg add openzeppelin \
  --npm @openzeppelin/compact-contracts \
  --version 0.4.0 \
  --subdir contracts/src

# Target a private or custom npm registry
moonproof pkg add acme_utils \
  --npm @acme/compact-utils \
  --version 1.2.0 \
  --registry https://npm.pkg.github.com
```

### Local workspace path

```bash title="Shell"
moonproof pkg add shared-lib --path ../shared-compact-lib
```

Each `pkg add` writes the entry into `moonproof.toml`, materializes the files under `.moonproof/deps/<name>/`, checks every file's `pragma language_version` against your pinned `compactc`, and updates `moonproof.lock`:

```toml title="moonproof.toml"
[dependencies]
openzeppelin = { git = "https://github.com/OpenZeppelin/compact-contracts", rev = "d6c2e0f00783845eb9ca07d1ae9cebc4bf9623f6", subdir = "contracts/src" }
acme_utils = { npm = "@acme/compact-utils", version = "1.2.0", registry = "https://npm.pkg.github.com" }
```

```toml title="moonproof.lock"
schema_version = 1

[packages.openzeppelin]
source = "git+https://github.com/OpenZeppelin/compact-contracts"
resolved_rev = "d6c2e0f00783845eb9ca07d1ae9cebc4bf9623f6"
subdir = "contracts/src"
sha256 = "dbbf821fcab398e20e957ad08caa707f53684e772399fe40aa4b8dc0d6344a9a"
compact_files = 20
pragma_version = ">= 0.21.0"
```

## Importing packages in `.compact` contracts

Import modules directly by package name; nested relative imports inside upstream libraries (such as `../utils/Utils`) resolve automatically:

```ts title="contracts/trust_registry.compact"
pragma language_version >= 0.28;

import CompactStandardLibrary;
import "openzeppelin/access/Ownable" prefix Ownable_;
import "openzeppelin/security/Pausable" prefix Pausable_;
import "openzeppelin/security/Initializable" prefix Initializable_;
```

`moonproof build`, `moonproof lsp`, `moonproof fixup`, and `moonproof mcp` automatically pass `--compact-path <project>/.moonproof/deps` to `compactc` and track dependency mtimes so contract builds invalidate cleanly when a library changes.

## Day-to-day commands

| Command | Description |
| --- | --- |
| `moonproof pkg install` | Resolve and materialize all `[dependencies]`, prune stale entries in `.moonproof/deps/`, and update `moonproof.lock`. |
| `moonproof pkg install --locked` | CI and offline mode: fail if resolution differs from `moonproof.lock` or fails SHA-256 verification; restores directly from the local content-addressed cache when offline. |
| `moonproof pkg verify` | Verify materialized `.moonproof/deps/` matches `moonproof.lock` (detects tampering or missing files). |
| `moonproof pkg list` | List declared and locked dependencies with revisions, `.compact` file counts, and pragma floors. |
| `moonproof pkg path` | Print the resolved `COMPACT_PATH` value for external scripts or editors. |
| `moonproof pkg remove <name>` | Remove a dependency from `moonproof.toml`, `moonproof.lock`, and `.moonproof/deps/`. |

## Caching, security & integrity guarantees

- **Offline content-addressed cache:** Materialized package trees are cached under `<cache_dir>/moonproof/pkg/<sha256>`, allowing `moonproof pkg install --locked` to restore exact locked trees completely offline once populated.
- **Canonical tree SHA-256:** Every relative file path and byte inside a materialized package is hashed deterministically into `moonproof.lock`.
- **Automatic stale pruning:** Running `moonproof pkg install` removes orphaned directories under `.moonproof/deps/` that are no longer declared in `moonproof.toml`.
- **Tarball path-traversal, symlink, and hardlink protection:** Path traversal (`../`), symlink, and hardlink entries inside npm tarballs are rejected prior to extraction.
- **Pragma compatibility checks:** Flags any dependency whose `pragma language_version` conflicts with your active `compactc` release.
- **Repository hygiene:** Commit `moonproof.lock` to version control and keep `.moonproof/` gitignored.
