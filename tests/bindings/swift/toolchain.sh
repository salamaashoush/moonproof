# Sourced by the Swift runners after they set REPO_ROOT. Defines:
#   SWIFTC      the compiler command, as an array
#   SHLIB_EXT   the host's shared-library suffix
#   SWIFT_SHIMS a directory to prepend to LD_LIBRARY_PATH
#
# macOS compiles with Xcode's toolchain through xcrun: the swift.org
# toolchain mise installs ships no macOS SDK, so `import Foundation`
# fails with it. Linux uses the toolchain mise.toml pins, resolved from
# the repo's config so the caller's working directory does not matter.

case "$(uname -s)" in
  Darwin)
    SWIFTC=(xcrun swiftc)
    SHLIB_EXT=dylib
    SWIFT_SHIMS=""
    ;;
  *)
    SWIFTC=(mise -C "$REPO_ROOT" exec -- swiftc)
    SHLIB_EXT=so
    # Swift install via mise was forced to use the Ubuntu 24.04 tarball; it
    # needs `libncurses.so.6` which CachyOS / Arch ships only as
    # `libncursesw.so.6`. Both symlink and `ld.so.cache` lookups are
    # user-controllable via LD_LIBRARY_PATH.
    SWIFT_SHIMS="$HOME/.local/lib/swift-shims"
    if [[ ! -e "$SWIFT_SHIMS/libncurses.so.6" ]]; then
      mkdir -p "$SWIFT_SHIMS"
      ln -sf /usr/lib/libncursesw.so.6 "$SWIFT_SHIMS/libncurses.so.6"
    fi
    ;;
esac

