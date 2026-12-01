#!/usr/bin/env bash
# Generate the moonproof-ffi host-language packages under
# bindings/ffi/<lang>/: the UniFFI module for each language plus the
# cdylib it loads, laid out the way the language's package manager
# expects.
#
# The output is gitignored. Users install the published packages; this
# script exists for developing against an unreleased checkout and for
# the release workflow (.github/workflows/publish-ffi.yml), which builds
# every platform's cdylib, runs this once with one --lib per platform,
# and packages the result for each registry.
#
# Usage:
#   scripts/generate-ffi-packages.sh                    # host platform
#   scripts/generate-ffi-packages.sh --target <triple>  # another platform
#   scripts/generate-ffi-packages.sh --lib <triple>=<cdylib> [--lib ...]
#   scripts/generate-ffi-packages.sh --build-only --target <triple>
#
# Options:
#   --target <triple>   Build the cdylib for <triple> (default: the host).
#                       A Linux target other than the host is built with
#                       cargo-zigbuild (`cargo install cargo-zigbuild`,
#                       zig on PATH, `rustup target add <triple>`).
#   --glibc <version>   Link a Linux cdylib against this glibc with
#                       cargo-zigbuild. Release builds use
#                       ffi_release_glibc from scripts/ffi-platforms.sh.
#   --lib <t>=<path>    Use a prebuilt cdylib for target <t> instead of
#                       building one. Repeatable; the first one is the
#                       primary (see below).
#   --build-only        Build the cdylib, print its path, generate nothing.
#   --profile <name>    Cargo profile for the cdylib (default: release).
#   --strict            Fail instead of skipping when uniffi-bindgen-go or
#                       uniffi-bindgen-cs is missing (`mise run
#                       setup-bindgens` installs both).
#
# Kotlin, C# and Go packages carry every staged platform's cdylib and
# pick one at load or link time. Python, Ruby and the local SwiftPM
# package carry exactly one, the primary; the release workflow builds
# their per-platform wheels and gems by swapping it.
#
# Supported targets are listed in scripts/ffi-platforms.sh.

set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
FFI_DIR="$REPO_ROOT/bindings/ffi"
# shellcheck source=scripts/ffi-platforms.sh
source "$REPO_ROOT/scripts/ffi-platforms.sh"

die() { echo "generate-ffi-packages: $*" >&2; exit 1; }

TARGET=""
GLIBC=""
PROFILE="${MOONPROOF_FFI_PROFILE:-release}"
BUILD_ONLY=0
STRICT=0
LIB_TARGETS=()
LIB_PATHS=()

while [[ $# -gt 0 ]]; do
  case "$1" in
    --target) TARGET="${2:?--target needs a triple}"; shift 2 ;;
    --glibc) GLIBC="${2:?--glibc needs a version}"; shift 2 ;;
    --profile) PROFILE="${2:?--profile needs a name}"; shift 2 ;;
    --lib)
      spec="${2:?--lib needs <triple>=<path>}"
      [[ "$spec" == *=* ]] || die "--lib expects <triple>=<path>, got '$spec'"
      LIB_TARGETS+=("${spec%%=*}")
      LIB_PATHS+=("$(cd "$(dirname "${spec#*=}")" && pwd)/$(basename "${spec#*=}")")
      shift 2 ;;
    --build-only) BUILD_ONLY=1; shift ;;
    --strict) STRICT=1; shift ;;
    -h|--help) sed -n '2,/^$/s/^# \{0,1\}//p' "$0"; exit 0 ;;
    *) die "unknown argument '$1' (see --help)" ;;
  esac
done

if [[ ${#LIB_TARGETS[@]} -gt 0 && ( -n "$TARGET" || -n "$GLIBC" || $BUILD_ONLY -eq 1 ) ]]; then
  die "--lib cannot be combined with --target, --glibc or --build-only"
fi

cd "$REPO_ROOT"

HOST="$(rustc -vV | sed -n 's/^host: //p')"
case "$PROFILE" in
  dev) PROFILE_DIR="debug" ;;
  *) PROFILE_DIR="$PROFILE" ;;
esac

# Prints the built cdylib's path on stdout; cargo's progress goes to stderr.
build_cdylib() {
  local target="$1" lib zig=0 cargo_target="$1"
  lib="$(ffi_platform lib "$target")"
  if [[ "$target" == *-linux-gnu ]]; then
    if [[ -n "$GLIBC" ]]; then
      cargo_target="$target.$GLIBC"
      zig=1
    elif [[ "$target" != "$HOST" ]]; then
      zig=1
    fi
  elif [[ -n "$GLIBC" ]]; then
    die "--glibc applies to Linux targets only, not $target"
  fi

  echo "==> Building moonproof-ffi cdylib ($cargo_target, profile $PROFILE)" >&2
  local path="$REPO_ROOT/target/$target/$PROFILE_DIR/$lib"
  if [[ $zig -eq 1 ]]; then
    # zig's linker turns any strip request, including the --strip-debug
    # that strip = "debuginfo" becomes, into a full strip. That deletes
    # the symbol table UniFFI's library mode reads the interface
    # metadata from. Link unstripped, then drop the debug info and local
    # symbols with the toolchain's own objcopy.
    local profile_var sysroot
    profile_var="CARGO_PROFILE_$(echo "$PROFILE" | tr '[:lower:]-' '[:upper:]_')_STRIP"
    env "$profile_var=none" \
      cargo zigbuild -p moonproof-ffi --lib --profile "$PROFILE" --target "$cargo_target" >&2
    sysroot="$(rustc --print sysroot)"
    [[ -f "$path" ]] || die "cargo finished but $path is missing"
    DYLD_LIBRARY_PATH="$sysroot/lib" LD_LIBRARY_PATH="$sysroot/lib" \
      "$sysroot/lib/rustlib/$HOST/bin/rust-objcopy" --strip-debug --discard-all "$path"
  else
    cargo build -p moonproof-ffi --lib --profile "$PROFILE" --target "$target" >&2
  fi

  [[ -f "$path" ]] || die "cargo finished but $path is missing"
  echo "$path"
}

if [[ ${#LIB_TARGETS[@]} -eq 0 ]]; then
  target="${TARGET:-$HOST}"
  ffi_platform lib "$target" >/dev/null || exit 1
  path="$(build_cdylib "$target")"
  if [[ $BUILD_ONLY -eq 1 ]]; then
    echo "$path"
    exit 0
  fi
  LIB_TARGETS=("$target")
  LIB_PATHS=("$path")
fi

for i in "${!LIB_TARGETS[@]}"; do
  ffi_platform lib "${LIB_TARGETS[$i]}" >/dev/null || exit 1
  [[ -f "${LIB_PATHS[$i]}" ]] || die "missing cdylib for ${LIB_TARGETS[$i]}: ${LIB_PATHS[$i]}"
done
PRIMARY_TARGET="${LIB_TARGETS[0]}"
PRIMARY_LIB="${LIB_PATHS[0]}"
PRIMARY_NAME="$(ffi_platform lib "$PRIMARY_TARGET")"

# Runs on the host whatever the targets are: library mode reads the
# metadata out of any object format.
echo "==> Building the uniffi-bindgen helper"
cargo build -p moonproof-ffi --bin uniffi-bindgen
BINDGEN="$REPO_ROOT/target/debug/uniffi-bindgen"
[[ -x "$BINDGEN" ]] || BINDGEN="$BINDGEN.exe"

# `sed -i` takes its backup suffix differently on GNU and BSD sed; an
# attached suffix is the form both accept.
sed_in_place() {
  sed -i.orig "$1" "$2"
  rm -f "$2.orig"
}

# Third-party bindgens are optional locally and required in --strict.
have_bindgen() {
  local name="$1" lang="$2"
  if command -v "$name" >/dev/null 2>&1; then
    return 0
  fi
  if [[ $STRICT -eq 1 ]]; then
    die "$name is not on PATH (run \`mise run setup-bindgens\`)"
  fi
  echo "==> [$lang] skipped: $name is not on PATH (run \`mise run setup-bindgens\`)"
  return 1
}

gen_python() {
  local pkg="$FFI_DIR/python/moonproof"
  echo "==> [python] $PRIMARY_TARGET"
  mkdir -p "$pkg"
  rm -f "$pkg/_native.py" "$pkg"/libmoonproof_ffi.* "$pkg/moonproof_ffi.dll"
  local tmp; tmp=$(mktemp -d)
  "$BINDGEN" generate --library --language python --out-dir "$tmp" "$PRIMARY_LIB"
  mv "$tmp/moonproof.py" "$pkg/_native.py"
  rm -rf "$tmp"
  cp "$PRIMARY_LIB" "$pkg/$PRIMARY_NAME"
}

# The generated module asks JNA for the bare library name; the patched
# findLibraryName hands JNA the path NativeLibraryLoader extracted from
# the JAR resources instead.
gen_kotlin() {
  local out="$FFI_DIR/kotlin"
  local kt_dst="$out/src/main/kotlin/uniffi/moonproof"
  local res="$out/src/main/resources"
  echo "==> [kotlin] ${LIB_TARGETS[*]}"
  rm -rf "$kt_dst" "$res"
  mkdir -p "$kt_dst"
  local tmp; tmp=$(mktemp -d)
  "$BINDGEN" generate --library --language kotlin --out-dir "$tmp" "$PRIMARY_LIB"
  mv "$tmp/uniffi/moonproof/moonproof.kt" "$kt_dst/moonproof.kt"
  rm -rf "$tmp"
  sed_in_place 's|    return "moonproof_ffi"|    return com.moonproof.runtimeffi.NativeLibraryLoader.extractAndReturnPath(componentName)|' \
    "$kt_dst/moonproof.kt"
  grep -q 'NativeLibraryLoader.extractAndReturnPath' "$kt_dst/moonproof.kt" \
    || die "[kotlin] findLibraryName patch did not apply; the generated loader changed shape"
  local i dir
  for i in "${!LIB_TARGETS[@]}"; do
    dir="$res/$(ffi_platform kotlin "${LIB_TARGETS[$i]}")"
    mkdir -p "$dir"
    cp "${LIB_PATHS[$i]}" "$dir/"
  done
}

# Local SwiftPM package: the C target carries the header, modulemap and
# cdylib. Releases ship an xcframework from a separate package instead
# (bindings/ffi/swift/release/).
gen_swift() {
  local out="$FFI_DIR/swift"
  local swift_dst="$out/Sources/Moonproof"
  local c_dst="$out/Sources/moonproofFFI"
  echo "==> [swift] $PRIMARY_TARGET"
  rm -rf "$c_dst"
  rm -f "$swift_dst/Moonproof.swift"
  mkdir -p "$swift_dst" "$c_dst/include" "$c_dst/lib"
  local tmp; tmp=$(mktemp -d)
  "$BINDGEN" generate --library --language swift --out-dir "$tmp" "$PRIMARY_LIB"
  mv "$tmp/moonproof.swift" "$swift_dst/Moonproof.swift"
  mv "$tmp/moonproofFFI.h" "$c_dst/include/moonproofFFI.h"
  mv "$tmp/moonproofFFI.modulemap" "$c_dst/include/module.modulemap"
  rm -rf "$tmp"
  cp "$PRIMARY_LIB" "$c_dst/lib/$PRIMARY_NAME"
}

# The module root is the Go package. The hand-written cgo_<os>_<arch>.go
# files point the linker at lib/<os>-<arch>/.
gen_go() {
  have_bindgen uniffi-bindgen-go go || return 0
  local out="$FFI_DIR/go"
  echo "==> [go] ${LIB_TARGETS[*]}"
  rm -rf "${out:?}/lib" "$out/moonproof.go" "$out/moonproof.h"
  local tmp; tmp=$(mktemp -d)
  uniffi-bindgen-go --library "$PRIMARY_LIB" --out-dir "$tmp" >/dev/null
  mv "$tmp/moonproof/moonproof.go" "$out/moonproof.go"
  mv "$tmp/moonproof/moonproof.h" "$out/moonproof.h"
  rm -rf "$tmp"
  local i dir
  for i in "${!LIB_TARGETS[@]}"; do
    dir="$out/lib/$(ffi_platform go "${LIB_TARGETS[$i]}")"
    mkdir -p "$dir"
    cp "${LIB_PATHS[$i]}" "$dir/"
  done
}

# The generated module loads the library by bare name from the system
# search path; point it at the copy inside the gem instead, named for
# whichever platform the gem was built for.
gen_ruby() {
  local out="$FFI_DIR/ruby"
  local lib_dst="$out/lib/moonproof"
  echo "==> [ruby] $PRIMARY_TARGET"
  mkdir -p "$lib_dst"
  rm -f "$lib_dst/native.rb" "$lib_dst"/libmoonproof_ffi.* "$lib_dst/moonproof_ffi.dll"
  local tmp; tmp=$(mktemp -d)
  "$BINDGEN" generate --library --language ruby --out-dir "$tmp" "$PRIMARY_LIB"
  mv "$tmp/moonproof.rb" "$lib_dst/native.rb"
  rm -rf "$tmp"
  sed_in_place "s|ffi_lib 'moonproof_ffi'|ffi_lib File.expand_path(FFI.map_library_name('moonproof_ffi'), __dir__)|" \
    "$lib_dst/native.rb"
  grep -q "FFI.map_library_name('moonproof_ffi')" "$lib_dst/native.rb" \
    || die "[ruby] ffi_lib patch did not apply; the generated loader changed shape"
  cp "$PRIMARY_LIB" "$lib_dst/$PRIMARY_NAME"
}

gen_csharp() {
  have_bindgen uniffi-bindgen-cs csharp || return 0
  local version
  version=$(uniffi-bindgen-cs --version | awk '{print $2}')
  if [[ "$version" != *"v0.32"* ]]; then
    local msg="uniffi-bindgen-cs is $version; the cdylib needs a v0.32 build (run \`mise run setup-bindgens\`)"
    [[ $STRICT -eq 1 ]] && die "$msg"
    echo "==> [csharp] skipped: $msg"
    return 0
  fi
  local out="$FFI_DIR/csharp"
  echo "==> [csharp] ${LIB_TARGETS[*]}"
  rm -rf "$out/src" "$out/runtimes"
  mkdir -p "$out/src"
  uniffi-bindgen-cs --library --config "$REPO_ROOT/crates/ffi/uniffi.toml" "$PRIMARY_LIB" --out-dir "$out/src" >/dev/null
  local i dir
  for i in "${!LIB_TARGETS[@]}"; do
    dir="$out/runtimes/$(ffi_platform dotnet "${LIB_TARGETS[$i]}")/native"
    mkdir -p "$dir"
    cp "${LIB_PATHS[$i]}" "$dir/"
  done
}

gen_python
gen_kotlin
gen_swift
gen_go
gen_ruby
gen_csharp

echo
echo "==> Generated packages under bindings/ffi/ for: ${LIB_TARGETS[*]}"
