set shell := ["bash", "-cu"]

default: ready

# Pre-merge gate: formatting, clippy (-D warnings), unit tests, ledger boundary,
# runtime/toolchain boundary + WASM gzip budget, and secret-redaction checks.
ready:
    cargo fmt --all --check
    cargo clippy --workspace --all-targets -- -D warnings
    cargo test --workspace --lib
    cargo xtask check-ledger-boundary
    cargo xtask check-runtime-boundary
    cargo xtask check-debug-secrets

# Auto-format and apply safe clippy fixes.
fix:
    cargo fmt --all
    cargo clippy --workspace --all-targets --fix --allow-dirty

# Run workspace library tests.
test *args:
    cargo test --workspace --lib {{args}}

# Build @moonproof/runtime WASM bundle under [profile.wasm] + wasm-opt -Oz.
wasm:
    bash scripts/wasm-build.sh packages/runtime --target bundler --out-dir wasm

# Enforce runtime/toolchain dep boundary + WASM gzip size budget + NAPI/WASM parity.
runtime-check:
    cargo xtask check-runtime-boundary
    cd packages/runtime && bun test

# Run 3-way differential conformance (Upstream compact-runtime JS == Fork IR == Lifted IR).
conformance:
    MOONPROOF_REQUIRE_CONFORMANCE=1 cargo test -p moonproof-compact-lift --test upstream_conformance -- --nocapture

# Build profile-guided optimized production binaries (requires rustup llvm-tools).
pgo:
    bash scripts/pgo-build.sh
