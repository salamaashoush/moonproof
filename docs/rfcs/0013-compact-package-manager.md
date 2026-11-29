# RFC 0013: Non-Node Compact Package Manager (`moonproof pkg`)

| Field | Value |
|---|---|
| Status | Implemented |
| Created | 2026-11-30 |
| Related | `crates/config`, `crates/compactc-runner`, `crates/cli/src/pkg.rs`, `crates/cli/src/commands/pkg.rs` |

---

## 1. Motivation & Empirical Research

Today, reusing third-party Compact contract libraries (such as `@openzeppelin/compact-contracts`: `Ownable`, `Pausable`, `Initializable`, `FungibleToken`) forces developers into one of two broken workflows:
1. Installing Node/`npm` and hardcoding fragile paths like `import "./node_modules/@openzeppelin/compact-contracts/access/Ownable" prefix Ownable_;` — breaking non-Node projects (Rust, Go, Swift, Python, Kotlin, C#, Ruby, Dart).
2. Manually copy-pasting upstream `.compact` files into `contracts/lib/` (as OwlID had to do for `Ownable.compact`, `Pausable.compact`, `Initializable.compact`), losing version pinning, integrity verification, and upgrades.

### Verified Upstream Compiler Behavior (`compactc 0.36.1`)
Running `compactc.bin --help` and empirically compiling OpenZeppelin's `Ownable.compact` (which itself performs nested relative imports `import "../security/Initializable"` and `import "../utils/Utils"`) with `--trace-search --compact-path <deps>` confirmed:
1. `compactc` natively supports `--compact-path <search list>` (colon-separated on Unix, semicolon-separated on Windows) and the `COMPACT_PATH` environment variable.
2. For any non-absolute import, `compactc` searches **first relative to the directory of the importing file**, then left-to-right across `--compact-path`.
3. Materializing packages under `<project>/.moonproof/deps/<pkg-name>/` and passing `--compact-path <project>/.moonproof/deps` lets contracts write clean, Node-free imports:
   ```compact
   import "openzeppelin/access/Ownable" prefix Ownable_;
   import "openzeppelin/security/Pausable" prefix Pausable_;
   ```
   while internal relative imports inside `Ownable.compact` (`../security/Initializable`, `../utils/Utils`) resolve automatically relative to `Ownable.compact`'s materialized directory — **zero source rewriting, zero Node, zero `node_modules`**.
4. Upstream repositories like `OpenZeppelin/compact-contracts` store Compact sources under a subdirectory (`contracts/src/`), so package entries must support an explicit `subdir` field.
5. `compactc --language-version` reports the active compiler's Compact language version (e.g. `0.28.0`), enabling pre-compile `pragma language_version` compatibility checks across installed dependencies.

---

## 2. Design

### 2.1 Manifest Schema (`moonproof.toml`)

Add `[dependencies]` (`BTreeMap<String, DependencySpec>`) to `moonproof_config::schema::Config`:

```toml
[dependencies]
# Local path dependency (monorepos, workspace libs, offline CI)
shared = { path = "../shared-compact" }

# Git dependency (pinned to exact commit SHA in moonproof.lock)
openzeppelin = { git = "https://github.com/OpenZeppelin/compact-contracts", tag = "v0.0.1-alpha.1", subdir = "contracts/src" }

# npm tarball dependency (fetched natively over HTTPS + gzip + tar — NO Node required)
oz-npm = { npm = "@openzeppelin/compact-contracts", version = "0.0.1-alpha.1", subdir = "dist" }
```

Validation rules:
- Package name must be non-empty, safe as a relative path under `.moonproof/deps/` (alphanumeric, `-`, `_`, `.`, or scoped `@scope/name`; never `..`, leading `/`, `\`, or NUL).
- Exactly one source (`path`, `git`, or `npm`) must be specified per dependency.
- `subdir`, if provided, must be a safe relative path (never `..` or absolute).

### 2.2 Deterministic Lockfile (`moonproof.lock`) & Tree Integrity

`moonproof.lock` (committed alongside `moonproof.toml`) pins every resolved dependency:

```toml
schema_version = 1

[packages.openzeppelin]
source = "git+https://github.com/OpenZeppelin/compact-contracts"
resolved_rev = "4f8e..."
subdir = "contracts/src"
sha256 = "e3b0c442..."
compact_files = 14
min_language_version = "0.28.0"
```

- **Canonical content SHA-256**: Computed deterministically over all files in the materialized package tree sorted lexicographically by relative POSIX path: for each file, feed `rel_path + "\0" + len_be_u64 + file_bytes` into SHA-256.
- **Materialized directory**: `<project>/.moonproof/deps/<name>/`.
- **Global cache**: `$XDG_CACHE_HOME/moonproof/pkg/<sha256>/` (or platform cache dir) avoids redundant network fetches across projects.
- **Tarball safety**: npm tarball extraction strictly rejects absolute paths, `..` traversal components, symlinks/hardlinks escaping destination, and strips npm's leading `package/` prefix before applying `subdir`.
- **`pragma language_version` check**: Scans `.compact` files in each materialized package for `pragma language_version <constraint>;` (`>=`, `<=`, `>`, `<`, `==`, `^`, or bare `X.Y[.Z]`) and checks compatibility against `compactc --language-version`.

### 2.3 Compiler Runner Integration (`crates/compactc-runner`)

Keep `crates/compactc-runner` free of HTTP/tarball dependencies (since `crates/codegen-build` uses it inside user `build.rs` scripts):
- Add `CompileOptions { compact_paths: Vec<PathBuf>, skip_zk: bool }` and `ensure_runtime_ir_with_options(out_dir, source, mode, &opts)`.
- Forward `--compact-path <joined>` (joining `compact_paths` plus any existing `COMPACT_PATH` env var with `std::env::join_paths`).
- Upgrade staleness detection (`up_to_date`) to check the maximum modification time across `source` AND all `.compact` files inside `compact_paths` (so upgrading a dependency in `.moonproof/deps/` automatically triggers recompilation!).
- Expose `query_language_version() -> Result<Option<String>>`.
- Wire `<project>/.moonproof/deps` automatically into `crates/cli/src/commands/compactc.rs::ensure_outputs` so `moonproof build`, `moonproof codegen`, and `moonproof deploy --build` pick up installed packages automatically.

### 2.4 CLI Surface (`moonproof pkg`)

```bash
moonproof pkg add openzeppelin --git https://github.com/OpenZeppelin/compact-contracts --tag v0.0.1-alpha.1 --subdir contracts/src
moonproof pkg add my-lib --path ../shared-compact
moonproof pkg add oz-npm --npm @openzeppelin/compact-contracts --version 0.0.1-alpha.1
moonproof pkg install            # resolve & materialize all [dependencies], write moonproof.lock
moonproof pkg install --locked   # fail if moonproof.lock is missing, out of date, or sha256 mismatches
moonproof pkg remove openzeppelin
moonproof pkg list [--json]
moonproof pkg verify             # offline SHA-256 verification of .moonproof/deps vs moonproof.lock
moonproof pkg path               # print resolved COMPACT_PATH for scripts / editors / format-compact
```

---

## 3. Verification Plan
1. Unit tests in `crates/config`: `[dependencies]` TOML round-trip, layer merging, and unknown-field rejection.
2. Unit tests in `crates/cli/src/pkg.rs`:
   - Deterministic tree SHA-256 hashing & tamper detection (`verify` fails when a single byte in `.moonproof/deps/` is modified).
   - Path-traversal rejection on malicious package names, `subdir`, and tar archive entries.
   - `pragma language_version` constraint parsing & comparison against `0.28.0`.
   - Local `path` dependency install + lockfile write + `--locked` verification + `remove`.
   - Local bare `git` repository install (`git = "file://..."`, `tag` / `rev`) pinning exact commit SHA in `moonproof.lock`.
   - Real gzipped npm tarball extraction (stripping `package/` + applying `subdir`).
3. **Real `compactc` end-to-end integration test**:
   - Materialize OpenZeppelin `Ownable` + `Pausable` + `Initializable` + `Utils` (from a local test fixture package) via `moonproof pkg install`, then compile a real `.compact` contract importing `"openzeppelin/access/Ownable"` and `"openzeppelin/security/Pausable"` through `moonproof_compactc_runner::ensure_runtime_ir_with_options` with `--compact-path <project>/.moonproof/deps`, verifying real `compactc` compilation + lifting into `runtime-ir.cbor`!
4. Run `cargo clippy --all-targets -- -D warnings` + `check-ledger-boundary`, `check-runtime-boundary`, `check-debug-secrets`.
