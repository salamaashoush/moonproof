#!/usr/bin/env bash
# Regenerate every UniFFI host-language binding for moonproof-ffi.
#
# Reads:   crates/ffi/src/*.rs    (proc-macro annotations are the
#                                  source of truth — there is no .udl)
# Writes:  bindings/<lang>/moonproof.{py,kt,swift,rb,go,cs}
#          bindings/<lang>/libmoonproof_ffi.{so,dylib,dll}  (copied next to
#                                                            the module)
#
# UniFFI library-mode bindgen reads the cdylib's embedded metadata. The
# crate declares `uniffi::setup_scaffolding!("moonproof")`, so every
# bindgen natively emits a `moonproof` module — `import moonproof`
# (Python), `import uniffi.moonproof.*` (Kotlin), `import moonproof`
# (Swift), `import "moonproof/moonproof"` (Go), `using uniffi.moonproof`
# (C#). No post-generation renames needed.
#
# Idempotent — safe to run repeatedly. Skip languages whose bindgen
# isn't installed yet ("skip: uniffi-bindgen-go not on PATH"); the rest
# still regenerate.

set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
PROFILE="${PROFILE:-debug}"
CARGO_FLAGS=()
if [[ "$PROFILE" == "release" ]]; then
  CARGO_FLAGS+=(--release)
fi

cd "$REPO_ROOT"

echo "==> Building moonproof-ffi cdylib (profile: $PROFILE)"
cargo build -p moonproof-ffi "${CARGO_FLAGS[@]}"

echo "==> Building uniffi-bindgen companion binary"
cargo build -p moonproof-ffi --bin uniffi-bindgen "${CARGO_FLAGS[@]}"

case "$(uname -s)" in
  Linux*)  CDYLIB="libmoonproof_ffi.so" ;;
  Darwin*) CDYLIB="libmoonproof_ffi.dylib" ;;
  MINGW*|MSYS*|CYGWIN*) CDYLIB="moonproof_ffi.dll" ;;
  *) echo "unsupported host: $(uname -s)" >&2; exit 1 ;;
esac

CDYLIB_PATH="$REPO_ROOT/target/$PROFILE/$CDYLIB"
BINDGEN_BIN="$REPO_ROOT/target/$PROFILE/uniffi-bindgen"

generate_first_party() {
  local lang="$1"
  local out="$REPO_ROOT/bindings/$lang"
  mkdir -p "$out"
  echo "==> [$lang] generating bindings via first-party uniffi-bindgen"
  "$BINDGEN_BIN" generate --library "$CDYLIB_PATH" --language "$lang" --out-dir "$out"
  cp "$CDYLIB_PATH" "$out/$CDYLIB"

  # Python wheel package layout. setuptools picks up the module + cdylib
  # via `pyproject.toml`'s package-data config.
  if [[ "$lang" == "python" ]]; then
    local pkg="$out/moonproof"
    mkdir -p "$pkg"
    cp "$out/moonproof.py" "$pkg/_native.py"
    cp "$CDYLIB_PATH" "$pkg/$CDYLIB"
    cat > "$pkg/__init__.py" <<'EOF'
"""Moonproof Python bindings — proxy module that re-exports every public
symbol from the UniFFI-generated `_native` submodule. The submodule is
generated on every `scripts/generate-bindings.sh` run; do not hand-edit.
"""
from ._native import *  # noqa: F401,F403
EOF
  fi
}

generate_third_party() {
  local lang="$1"
  local bindgen="$2"
  local out="$REPO_ROOT/bindings/$lang"

  if ! command -v "$bindgen" >/dev/null 2>&1; then
    echo "==> [$lang] skip: $bindgen not on PATH (run \`mise run setup-bindgens\`)"
    return 0
  fi

  mkdir -p "$out"
  echo "==> [$lang] generating bindings via $bindgen"
  "$bindgen" --library "$CDYLIB_PATH" --out-dir "$out"
  cp "$CDYLIB_PATH" "$out/$CDYLIB"
}

# First-party (Mozilla-maintained) UniFFI bindgens — produced by the
# `uniffi-bindgen` companion binary inside `crates/ffi`.
#
# Ruby is intentionally NOT in this list. UniFFI 0.31's Ruby bindgen
# fails on `callback interface SigningProvider` with "no support for
# coercing callback interfaces yet" — an acknowledged upstream gap.
# We can re-enable Ruby once upstream adds callback-interface support
# OR if we ever ship a UDL slice without callbacks. Reference:
#   https://github.com/mozilla/uniffi-rs/issues/3010
for lang in python kotlin swift; do
  generate_first_party "$lang"
done

# Third-party (NordSecurity-maintained) bindgens — installed via
# `mise run setup-bindgens` (cargo install --git ...).
generate_third_party go uniffi-bindgen-go
generate_third_party dotnet uniffi-bindgen-cs

echo
echo "==> Done. Generated bindings:"
ls -1 "$REPO_ROOT/bindings/"
