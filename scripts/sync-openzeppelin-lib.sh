#!/usr/bin/env bash
#
# Refresh the OpenZeppelin compact-contracts modules vendored under
# `crates/test-fixtures/contracts/predicate_registry/lib/`.
#
# Only the modules `predicate_registry.compact` actually imports are
# vendored — the upstream repo carries far more. Each file keeps a
# provenance header naming the release it came from, so `git diff`
# after a bump shows both the version change and the source change.
#
# Usage:
#   scripts/sync-openzeppelin-lib.sh [<tag>] [<checkout>]
#
# `<tag>` defaults to VERSION below; `<checkout>` defaults to a sibling
# `../compact-contracts` clone and is cloned into a temp dir if absent.
# Recompile afterwards with `scripts/compile-fixtures.sh`.

set -euo pipefail

VERSION="${1:-v0.3.0-alpha.2}"
UPSTREAM="https://github.com/OpenZeppelin/compact-contracts.git"

repo_root="$(cd "$(dirname "$0")/.." && pwd)"
lib_root="$repo_root/crates/test-fixtures/contracts/predicate_registry/lib"

# Vendored module → path under the upstream repo.
MODULES=(
  "access/Ownable"
  "security/Initializable"
  "security/Pausable"
  "utils/Utils"
)

checkout="${2:-$(cd "$repo_root/.." && pwd)/compact-contracts}"
cleanup=""
if [ ! -d "$checkout/.git" ]; then
  checkout="$(mktemp -d)"
  cleanup="$checkout"
  echo "==> cloning $UPSTREAM into $checkout"
  git clone --quiet "$UPSTREAM" "$checkout"
fi
trap '[ -n "$cleanup" ] && rm -rf "$cleanup"' EXIT

git -C "$checkout" fetch --quiet --tags origin
if ! git -C "$checkout" rev-parse -q --verify "refs/tags/$VERSION" >/dev/null; then
  echo "error: tag $VERSION not found in $checkout" >&2
  exit 1
fi

echo "==> vendoring OpenZeppelin compact-contracts $VERSION"
for module in "${MODULES[@]}"; do
  src="contracts/src/$module.compact"
  dest="$lib_root/$module.compact"
  mkdir -p "$(dirname "$dest")"
  {
    echo "// Vendored from $UPSTREAM ($VERSION), MIT."
    echo "// Source: $src — refresh with scripts/sync-openzeppelin-lib.sh"
    git -C "$checkout" show "$VERSION:$src"
  } > "$dest"
  echo "    $module.compact"
done

echo "==> done. Recompile with scripts/compile-fixtures.sh"
