# shellcheck shell=bash
# Per-platform naming for the moonproof-ffi packages, one row per
# supported Rust target. Sourced by scripts/generate-ffi-packages.sh and
# by .github/workflows/publish-ffi.yml, so adding a platform is one row
# here plus a matrix entry in the workflow.
#
# Columns:
#   rust target | cdylib file | Kotlin resource dir (the names
#   NativeLibraryLoader.currentPlatform() looks up) | .NET RID |
#   Go GOOS-GOARCH | wheel platform tag | RubyGems platform

# Release builds link the Linux cdylibs against this glibc with
# cargo-zigbuild, which is what makes the manylinux_2_28 wheel tags
# below true. Change both together.
ffi_release_glibc() {
  echo "2.28"
}

FFI_PLATFORMS=(
  "x86_64-unknown-linux-gnu  libmoonproof_ffi.so    linux-x86_64  linux-x64   linux-amd64   manylinux_2_28_x86_64  x86_64-linux-gnu"
  "aarch64-unknown-linux-gnu libmoonproof_ffi.so    linux-aarch64 linux-arm64 linux-arm64   manylinux_2_28_aarch64 aarch64-linux-gnu"
  "x86_64-apple-darwin       libmoonproof_ffi.dylib darwin-x86_64 osx-x64     darwin-amd64  macosx_11_0_x86_64     x86_64-darwin"
  "aarch64-apple-darwin      libmoonproof_ffi.dylib darwin-arm64  osx-arm64   darwin-arm64  macosx_11_0_arm64      arm64-darwin"
  "x86_64-pc-windows-msvc    moonproof_ffi.dll      win32-x86_64  win-x64     windows-amd64 win_amd64              x64-mingw-ucrt"
)

# ffi_platform <field> <rust-target>
#   field: lib | kotlin | dotnet | go | wheel | gem
ffi_platform() {
  local field="$1" target="$2" row t lib kotlin dotnet go wheel gem
  for row in "${FFI_PLATFORMS[@]}"; do
    read -r t lib kotlin dotnet go wheel gem <<<"$row"
    [[ "$t" == "$target" ]] || continue
    case "$field" in
      lib) echo "$lib" ;;
      kotlin) echo "$kotlin" ;;
      dotnet) echo "$dotnet" ;;
      go) echo "$go" ;;
      wheel) echo "$wheel" ;;
      gem) echo "$gem" ;;
      *) echo "ffi_platform: unknown field '$field'" >&2; return 2 ;;
    esac
    return 0
  done
  echo "ffi_platform: unsupported target '$target' (supported: $(ffi_targets | tr '\n' ' '))" >&2
  return 1
}

ffi_targets() {
  local row t
  for row in "${FFI_PLATFORMS[@]}"; do
    read -r t _ <<<"$row"
    echo "$t"
  done
}
