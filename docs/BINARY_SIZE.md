# Binary size — `@moonproof/runtime` napi + wasm

Measurements are for `packages/runtime` (the wasm-friendly contract
runtime bindings every codegen-emitted `Contract<W>` consumes). Baseline
is the cargo-default `[profile.release]` (no LTO, no strip, no panic
abort).

## Current sizes

| Build | Raw | Stripped | gzip -9 | brotli (CDN-typical) |
|---|---|---|---|---|
| Baseline napi (`.so`) | 11 MB | 8.3 MB | 3.2 MB | ~2.5 MB |
| Baseline wasm (`.wasm`, no wasm-opt) | 6.4 MB | n/a | 1.4 MB | ~1.0 MB |
| **Optimized napi** | **2.8 MB** | (auto) | **1.1 MB** | ~900 KB |
| **Optimized wasm** (`-Oz`) | **1.7 MB** | (auto) | **532 KB** | ~410 KB |

74 % reduction for the napi `.so` and 73 % for the raw wasm; 84 % for
the wasm gzip-stream sent over the wire.

## Layered optimizations

### 1. Workspace `[profile.release]`

Lives in `Cargo.toml` at the workspace root:

```toml
[profile.release]
lto = "fat"           # LTO across crates → cross-crate inlining + DCE
codegen-units = 1     # single codegen unit → tighter DCE, no parallel
opt-level = "z"       # size-optimized; "s" trades a bit for speed
strip = "symbols"     # post-link strip (debug symbols + unwind info)
panic = "abort"       # drop unwinding tables (verified safe — no
                      # `catch_unwind` used as control flow in workspace)
debug = false
incremental = false
```

For latency-sensitive runs (proof generation benches, daemon hot loops)
use the parallel `[profile.release-fast]`:

```toml
[profile.release-fast]
inherits = "release"
opt-level = 3         # speed-optimized
lto = "thin"          # cheaper LTO; minor size regression
codegen-units = 16    # parallel compile
panic = "unwind"      # restore catch_unwind in case a future crate uses it
```

Build with `cargo build --profile release-fast` when speed matters more.

### 2. `wasm-opt -Oz` (binaryen)

Configured per-package in `packages/runtime/Cargo.toml` so every
`bun run build:wasm` runs through wasm-opt automatically (wasm-pack
ships a bundled binaryen):

```toml
[package.metadata.wasm-pack.profile.release]
wasm-opt = [
    '-Oz',
    '--enable-bulk-memory',
    '--enable-mutable-globals',
    '--enable-nontrapping-float-to-int',
    '--enable-sign-ext',
    '--enable-reference-types',
]
```

`-Oz` runs binaryen's full size-shrinking pipeline (function merging,
inlining, dead-export removal, encoding compaction). Feature flags are
required because modern Rust emits the corresponding wasm ops by
default; without them wasm-opt rejects the input as invalid.

`-Oz` vs `-O`: `-O` prioritizes runtime speed (~5 % faster) but emits
~10–20 % larger wasm. Default for `@moonproof/runtime` is `-Oz` since
the runtime sits behind an async boundary and wire-size dominates.

### 3. Distribution-side (downstream of these defaults)

- **napi**: per-platform `.node` shipped via `optionalDependencies` —
  every install pulls just one platform's binary, not all five.
  Combined with the per-package profile, a fresh install fetches
  ~1.1 MB gzipped per platform.
- **wasm**: the bundler ecosystem (esbuild, vite, rollup, webpack)
  serves `.wasm` from a CDN that adds brotli at the edge —
  reach 410 KB for the 1.7 MB binary.

### 4. Optional further wins (not enabled by default)

#### `panic-immediate-abort` (nightly-only)

```bash
cargo +nightly build -Z build-std=std,panic_abort \
  -Z build-std-features=panic_immediate_abort \
  --target wasm32-unknown-unknown --release \
  -p moonproof-runtime-bindings --no-default-features \
  --features backend-wasm
```

Drops panic message strings entirely. Saves ~5–15 % on top of `-Oz`.
Requires nightly toolchain in CI; gate behind a separate `release-tiny`
job rather than the default release pipeline.

#### Audit midnight feature flags

```bash
cargo tree -p moonproof-runtime-bindings \
  --target wasm32-unknown-unknown --features backend-wasm
```

Major contributors to current size:

- `midnight-onchain-runtime`  — VM op interpreter (≈ 35 % of code)
- `midnight-base-crypto`      — BLS scalar + hash + signing (≈ 25 %)
- `midnight-ledger`           — `LedgerParameters` types + structures (≈ 15 %)
- `midnight-transient-crypto` — proof verification primitives (≈ 10 %)
- `midnight-storage`          — InMemoryDB (≈ 5 %)
- everything else             — wasm-bindgen + napi + glue (≈ 10 %)

If the runtime ever feature-gates per-storage-backend or
per-curve-flavor, opting out of the unused ones in
`packages/runtime/Cargo.toml` would shrink another 200–500 KB on wasm.
Currently every midnight feature is on by default, so no easy wins
here without upstream changes.

## Reproducing the measurements

```bash
# napi (.so):
cargo build --release -p moonproof-runtime-bindings
ls -lh target/release/libmoonproof_runtime_bindings.so
gzip -9 -c target/release/libmoonproof_runtime_bindings.so | wc -c

# raw wasm (no wasm-opt):
RUSTFLAGS='--cfg getrandom_backend="wasm_js"' \
  cargo build --release -p moonproof-runtime-bindings \
  --target wasm32-unknown-unknown \
  --no-default-features --features backend-wasm
ls -lh target/wasm32-unknown-unknown/release/moonproof_runtime_bindings.wasm

# fully optimized wasm (-Oz):
cd packages/runtime
RUSTFLAGS='--cfg getrandom_backend="wasm_js"' \
  wasm-pack build --release --target bundler --out-dir wasm . \
  -- --no-default-features --features backend-wasm
ls -lh wasm/moonproof_runtime_bindings_bg.wasm
gzip -9 -c wasm/moonproof_runtime_bindings_bg.wasm | wc -c
```

## When sizes regress

If a future PR pushes the wasm above ~3 MB raw / 700 KB gzip, run:

```bash
cargo install cargo-bloat
cargo bloat --release -p moonproof-runtime-bindings \
  --target wasm32-unknown-unknown -n 30 \
  --no-default-features --features backend-wasm
```

`cargo-bloat` ranks functions by size in the final binary. Top 30 will
show whose code is responsible for the regression — usually a new
midnight crate version pulled in extra serde/transcripts/proof code.
