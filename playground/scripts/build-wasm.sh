#!/usr/bin/env bash
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
cd "$REPO_ROOT"

host=$(rustc -vV | sed -n 's/^host: //p')
AR_wasm32_unknown_unknown="$(rustc --print sysroot)/lib/rustlib/$host/bin/llvm-ar"
if [[ ! -x "$AR_wasm32_unknown_unknown" ]]; then
  echo "llvm-ar is missing: rustup component add llvm-tools" >&2
  exit 1
fi

export AR_wasm32_unknown_unknown
export RUSTFLAGS="${RUSTFLAGS:-} --cfg getrandom_backend=\"wasm_js\""

wasm-pack build crates/playground-wasm \
  --target web \
  --release \
  --out-dir ../../playground/src/wasm-pkg

rm -f playground/src/wasm-pkg/.gitignore
ls -lh playground/src/wasm-pkg/moonproof_playground_wasm_bg.wasm
