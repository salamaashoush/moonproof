#!/usr/bin/env bash
# Build a NAPI package's browser backend with wasm-pack:
#   scripts/wasm-build.sh <package dir> <wasm-pack build args...>
#
# blst (BLS12-381, which the ledger's proving stack links) is C, built by
# cc-rs. macOS's system `ar` cannot archive WebAssembly objects: it leaves
# an empty libblst.a and the link fails on missing blst_* symbols. The
# archiver rustup's llvm-tools ships matches rustc's LLVM and reads them.
set -euo pipefail

package=$1
shift
cd "$package"

host=$(rustc -vV | sed -n 's/^host: //p')
AR_wasm32_unknown_unknown="$(rustc --print sysroot)/lib/rustlib/$host/bin/llvm-ar"
if [[ ! -x "$AR_wasm32_unknown_unknown" ]]; then
    echo "llvm-ar is missing: rustup component add llvm-tools" >&2
    exit 1
fi
export AR_wasm32_unknown_unknown
export RUSTFLAGS="${RUSTFLAGS:-} --cfg getrandom_backend=\"wasm_js\""

# Use `--release` (which inherits opt-level = "z" + fat LTO in Cargo.toml)
# so wasm-pack reads `[package.metadata.wasm-pack.profile.release]` for
# wasm-opt flags (`--enable-bulk-memory`, `--enable-bulk-memory-opt`, etc.).
# Custom `--profile <name>` skips Cargo.toml wasm-opt metadata in wasm-pack.
wasm-pack build --release "$@" . -- --no-default-features --features backend-wasm
# wasm-pack ignores everything it writes; the package publishes it.
rm -f wasm/.gitignore
