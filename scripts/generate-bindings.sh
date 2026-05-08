#!/usr/bin/env bash
# Regenerate every UniFFI host-language binding for moonproof-sdk-ffi.
#
# Reads:   crates/sdk-ffi/src/*.rs    (proc-macro annotations are the
#                                          source of truth — there is no .udl)
# Writes:  bindings/<lang>/moonproof.{py,kt,swift,rb,go,cs}
#          bindings/<lang>/libmoonproof_sdk_ffi.{so,dylib,dll}  (copied next to
#                                                            the module)
#
# UniFFI library-mode bindgen reads the cdylib's embedded metadata. The
# crate's lib name is `moonproof_sdk_ffi` so the bindgens emit
# `moonproof_sdk_ffi.{py,kt,...}` by default; we rename the output to
# `moonproof` for the host-side surface so consumers `import moonproof`
# (Python), `import uniffi.moonproof.*` (Kotlin), `import moonproof`
# (Swift), `moonproof "moonproof"` (Go), `using uniffi.moonproof`
# (C#) — the same shape regardless of declaration mode.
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

echo "==> Building moonproof-sdk-ffi cdylib (profile: $PROFILE)"
cargo build -p moonproof-sdk-ffi "${CARGO_FLAGS[@]}"

echo "==> Building uniffi-bindgen companion binary"
cargo build -p moonproof-sdk-ffi --bin uniffi-bindgen "${CARGO_FLAGS[@]}"

case "$(uname -s)" in
  Linux*)  CDYLIB="libmoonproof_sdk_ffi.so" ;;
  Darwin*) CDYLIB="libmoonproof_sdk_ffi.dylib" ;;
  MINGW*|MSYS*|CYGWIN*) CDYLIB="moonproof_sdk_ffi.dll" ;;
  *) echo "unsupported host: $(uname -s)" >&2; exit 1 ;;
esac

CDYLIB_PATH="$REPO_ROOT/target/$PROFILE/$CDYLIB"
BINDGEN_BIN="$REPO_ROOT/target/$PROFILE/uniffi-bindgen"

# UniFFI library-mode bindgen names the host-language module after the
# Rust cdylib's lib name (`moonproof_sdk_ffi` here). We expose the
# host-side surface as plain `moonproof` so consumers don't have to
# remember the FFI crate's internal name. Per-language file extensions
# differ but the rename pattern is the same.
rename_to_moonproof() {
  local out="$1"
  local ext="$2"
  if [[ -f "$out/moonproof_sdk_ffi.$ext" ]]; then
    mv -f "$out/moonproof_sdk_ffi.$ext" "$out/moonproof.$ext"
  fi
}

generate_first_party() {
  local lang="$1"
  local out="$REPO_ROOT/bindings/$lang"
  mkdir -p "$out"
  echo "==> [$lang] generating bindings via first-party uniffi-bindgen"
  "$BINDGEN_BIN" generate --library "$CDYLIB_PATH" --language "$lang" --out-dir "$out"
  cp "$CDYLIB_PATH" "$out/$CDYLIB"

  # Rename the bindgen output from `moonproof_sdk_ffi.<ext>` to
  # `moonproof.<ext>` so existing tests / docs that say `import
  # moonproof` keep working unchanged after the proc-macro switch.
  case "$lang" in
    python) rename_to_moonproof "$out" py ;;
    kotlin) rename_to_moonproof "$out" kt
            # Kotlin emits inside uniffi/<crate>/<crate>.kt; rename
            # both the dir and the file.
            if [[ -d "$out/uniffi/moonproof_sdk_ffi" ]]; then
              rm -rf "$out/uniffi/moonproof"
              mv "$out/uniffi/moonproof_sdk_ffi" "$out/uniffi/moonproof"
              if [[ -f "$out/uniffi/moonproof/moonproof_sdk_ffi.kt" ]]; then
                mv "$out/uniffi/moonproof/moonproof_sdk_ffi.kt" "$out/uniffi/moonproof/moonproof.kt"
                # Also rewrite the package line and any inline
                # fully-qualified references (`uniffi.moonproof_sdk_ffi.X`)
                # the bindgen emits for sealed-class subclass
                # constructors — Kotlin resolves those by FQN at compile
                # time, not via the file's `package` declaration.
                sed -i 's/uniffi\.moonproof_sdk_ffi/uniffi.moonproof/g' "$out/uniffi/moonproof/moonproof.kt"
              fi
            fi
            ;;
    swift)
            rename_to_moonproof "$out" swift
            # Swift: also rename the `*FFI.h` and `*FFI.modulemap`
            # alongside, since the generated `moonproof.swift` does
            # `import moonproofFFI` regardless of source crate.
            if [[ -f "$out/moonproof_sdk_ffiFFI.h" ]]; then
              mv "$out/moonproof_sdk_ffiFFI.h" "$out/moonproofFFI.h"
            fi
            if [[ -f "$out/moonproof_sdk_ffiFFI.modulemap" ]]; then
              mv "$out/moonproof_sdk_ffiFFI.modulemap" "$out/moonproofFFI.modulemap"
              sed -i 's/moonproof_sdk_ffiFFI\.h/moonproofFFI.h/' "$out/moonproofFFI.modulemap"
            fi
            # Patch any leftover references in the Swift module to the
            # renamed import name.
            if [[ -f "$out/moonproof.swift" ]]; then
              sed -i 's/moonproof_sdk_ffiFFI/moonproofFFI/g' "$out/moonproof.swift"
            fi
            ;;
  esac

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
  case "$bindgen" in
    uniffi-bindgen-go)
      "$bindgen" --library "$CDYLIB_PATH" --out-dir "$out"
      # uniffi-bindgen-go emits a per-crate subpackage
      # (`moonproof_sdk_ffi/moonproof_sdk_ffi.{go,h}`) keyed off the cdylib
      # lib name. Same as Kotlin/Swift, we rename to `moonproof` so
      # consumers `import "moonproof/moonproof"` regardless of the
      # internal Rust crate name. The generated `.go` references
      # `moonproof.h` and declares package `moonproof_sdk_ffi`; both get
      # rewritten to `moonproof` here.
      if [[ -d "$out/moonproof_sdk_ffi" ]]; then
        rm -rf "$out/moonproof"
        mv "$out/moonproof_sdk_ffi" "$out/moonproof"
        if [[ -f "$out/moonproof/moonproof_sdk_ffi.go" ]]; then
          mv "$out/moonproof/moonproof_sdk_ffi.go" "$out/moonproof/moonproof.go"
          sed -i 's/^package moonproof_sdk_ffi$/package moonproof/' "$out/moonproof/moonproof.go"
          sed -i 's|moonproof_sdk_ffi\.h|moonproof.h|g' "$out/moonproof/moonproof.go"
        fi
        if [[ -f "$out/moonproof/moonproof_sdk_ffi.h" ]]; then
          mv "$out/moonproof/moonproof_sdk_ffi.h" "$out/moonproof/moonproof.h"
        fi
      fi
      ;;
    uniffi-bindgen-cs)
      "$bindgen" --library "$CDYLIB_PATH" --out-dir "$out"
      ;;
    *)
      echo "no driver wired for $bindgen" >&2; exit 1 ;;
  esac
  cp "$CDYLIB_PATH" "$out/$CDYLIB"
}

# First-party (Mozilla-maintained) UniFFI bindgens — produced by the
# `uniffi-bindgen` companion binary inside `crates/sdk-ffi`.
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
