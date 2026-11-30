# Compact Package Manager (`moonproof pkg`)

Moonproof includes a built-in, **Node-free Compact package manager** that replaces manual `contracts/lib/` copy-pasting and heavy `node_modules/` trees with deterministic, SHA-256-verified dependencies wired straight into `compactc --compact-path`.

## Adding dependencies

Declare libraries via `moonproof pkg add` (or directly under `[dependencies]` in `moonproof.toml`):

### Git repository (with optional `subdir`, `tag`, `branch`, or `rev`)

```bash
moonproof pkg add openzeppelin \
  --git https://github.com/OpenZeppelin/compact-contracts \
  --rev d6c2e0f00783845eb9ca07d1ae9cebc4bf9623f6 \
  --subdir contracts/src
```

### npm registry package (pure HTTPS + gzip + tar — zero Node.js!)

```bash
moonproof pkg add openzeppelin \
  --npm @openzeppelin/compact-contracts \
  --version 0.4.0 \
  --subdir contracts/src
```

### Local workspace path

```bash
moonproof pkg add shared-lib --path ../shared-compact-lib
```

This writes the entry to `moonproof.toml`, materializes the package into `.moonproof/deps/<name>/`, checks every file's `pragma language_version` against your active `compactc`, and writes a deterministic `moonproof.lock`:

```toml
# moonproof.toml
[dependencies]
openzeppelin = { git = "https://github.com/OpenZeppelin/compact-contracts", rev = "d6c2e0f00783845eb9ca07d1ae9cebc4bf9623f6", subdir = "contracts/src" }
```

```toml
# moonproof.lock (commit this file!)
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

Once installed, import modules directly by package name — nested relative imports inside the upstream package (such as `../utils/Utils`) work seamlessly:

```ts title="contracts/trust_registry.compact"
pragma language_version >= 0.28;

import CompactStandardLibrary;
import "openzeppelin/access/Ownable" prefix Ownable_;
import "openzeppelin/security/Pausable" prefix Pausable_;
import "openzeppelin/security/Initializable" prefix Initializable_;
```

`moonproof build` automatically passes `--compact-path <project>/.moonproof/deps` to `compactc` and tracks dependency file mtimes so contract rebuilds invalidate cleanly when a dependency updates.

## Day-to-day commands

| Command | Description |
| --- | --- |
| `moonproof pkg install` | Resolve and materialize all `[dependencies]`, updating `moonproof.lock`. |
| `moonproof pkg install --locked` | CI mode: refuse to resolve anything that differs from `moonproof.lock` or fails SHA-256 verification. |
| `moonproof pkg verify` | Verify materialized `.moonproof/deps/` matches `moonproof.lock` (detects tampering or missing files). |
| `moonproof pkg list` | List declared and locked dependencies with revisions, `.compact` file counts, and pragma floors. |
| `moonproof pkg path` | Print the resolved `COMPACT_PATH` value for external tooling or editor integrations. |
| `moonproof pkg remove <name>` | Remove a package from `moonproof.toml`, `moonproof.lock`, and `.moonproof/deps/`. |

## Security & integrity guarantees

- **Canonical tree SHA-256:** Every file path and byte inside the materialized package is hashed deterministically into `moonproof.lock`.
- **Tarball traversal & symlink protection:** Path traversal (`../`) and symlink entries inside npm tarballs are rejected before extraction.
- **Pragma compatibility checks:** Warns immediately if a dependency declares a `pragma language_version` incompatible with your active `compactc`.
- **`.gitignore` convention:** Commit `moonproof.lock`; keep `.moonproof/` ignored.
