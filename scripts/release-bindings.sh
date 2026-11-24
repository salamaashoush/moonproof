#!/usr/bin/env bash
# Synchronized version bump + tag across every Moonproof binding.
#
# Three-axis versioning lives in this script:
#   1. Workspace Cargo.toml `[workspace.package].version` — source of
#      truth for every Rust crate.
#   2. Per-binding pyproject.toml / package.json / Gradle / gemspec /
#      csproj manifests — pinned to the same value the workspace declares.
#   3. Per-host NAPI-RS sub-package version pins inside each
#      `optionalDependencies` map.
#
# Usage:
#   ./scripts/release-bindings.sh <version>
#   ./scripts/release-bindings.sh 0.2.0
#   ./scripts/release-bindings.sh --dry-run 0.2.0
#
# Pushing the resulting tag triggers every publish workflow that keys
# off `tags: ['v*']`:
#   - publish.yml             → npm @moonproof/native-proof + @moonproof/sdk
#   - publish-ffi.yml         → PyPI moonproof, Maven Central io.moonproof:ffi,
#                               NuGet Moonproof.RuntimeFfi, RubyGems moonproof,
#                               the moonproof-go module and moonproof-swift package

set -euo pipefail

DRY_RUN=0
if [[ "${1:-}" == "--dry-run" ]]; then
  DRY_RUN=1
  shift
fi

VERSION="${1:-}"
if [[ -z "$VERSION" ]]; then
  echo "usage: $0 [--dry-run] <version>" >&2
  echo "       version must be a SemVer string, e.g. 0.2.0" >&2
  exit 2
fi

# Sanity: SemVer-like (relaxed to allow prerelease + build metadata).
if [[ ! "$VERSION" =~ ^[0-9]+\.[0-9]+\.[0-9]+([-+][0-9A-Za-z.-]+)?$ ]]; then
  echo "release-bindings: '$VERSION' does not look like a SemVer version" >&2
  exit 2
fi

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$REPO_ROOT"

# Refuse to run with uncommitted changes — a release tag should be a
# clean snapshot.
if [[ -n "$(git status --porcelain)" ]]; then
  echo "release-bindings: working tree not clean — commit or stash first" >&2
  exit 1
fi

CURRENT_VERSION=$(grep -m 1 -E '^version *= *"[^"]+"' Cargo.toml | sed -E 's/.*"([^"]+)".*/\1/')
if [[ "$CURRENT_VERSION" == "$VERSION" ]]; then
  echo "release-bindings: workspace already at version $VERSION" >&2
  exit 1
fi

echo "==> bump $CURRENT_VERSION -> $VERSION"

run() {
  if [[ "$DRY_RUN" -eq 1 ]]; then
    echo "  [dry-run] $*"
  else
    "$@"
  fi
}

# ---------------------------------------------------------------------------
# 1. Workspace Cargo.toml [workspace.package].version
# ---------------------------------------------------------------------------
echo "==> workspace Cargo.toml"
if [[ "$DRY_RUN" -eq 1 ]]; then
  echo "  [dry-run] sed -i Cargo.toml [workspace.package].version"
else
  # Match the line under `[workspace.package]` only — there are
  # several `version = "..."` lines elsewhere in workspace.dependencies.
  python3 - "$VERSION" <<'PY'
import re, sys
version = sys.argv[1]
path = 'Cargo.toml'
with open(path) as f:
    text = f.read()
out = re.sub(
    r'(\[workspace\.package\][^\[]*?version\s*=\s*")[^"]+(")',
    r'\g<1>' + version + r'\g<2>',
    text,
    flags=re.DOTALL,
    count=1,
)
if out == text:
    print(f'release-bindings: failed to rewrite [workspace.package].version in {path}', file=sys.stderr)
    sys.exit(1)
with open(path, 'w') as f:
    f.write(out)
PY
fi

# ---------------------------------------------------------------------------
# 2. Per-package Cargo.toml versions (NAPI-RS packages — they each
#    declare their own version since they're separate crates).
# ---------------------------------------------------------------------------
for pkg in native-proof native-wallet native-runtime native-indexer; do
  echo "==> packages/$pkg/Cargo.toml"
  if [[ "$DRY_RUN" -eq 1 ]]; then
    echo "  [dry-run] sed -i packages/$pkg/Cargo.toml version"
  else
    python3 - "packages/$pkg/Cargo.toml" "$VERSION" <<'PY'
import re, sys
path, version = sys.argv[1], sys.argv[2]
with open(path) as f:
    text = f.read()
# First `version = "..."` line in [package] section.
out = re.sub(
    r'(\[package\][^\[]*?version\s*=\s*")[^"]+(")',
    r'\g<1>' + version + r'\g<2>',
    text,
    flags=re.DOTALL,
    count=1,
)
with open(path, 'w') as f:
    f.write(out)
PY
  fi
done

# ---------------------------------------------------------------------------
# 3. Per-package package.json versions (NAPI-RS + SDK).
# ---------------------------------------------------------------------------
update_package_json() {
  local file="$1"
  if [[ "$DRY_RUN" -eq 1 ]]; then
    echo "  [dry-run] update version + optionalDependencies in $file"
    return
  fi
  python3 - "$file" "$VERSION" <<'PY'
import json, sys
path, version = sys.argv[1], sys.argv[2]
with open(path) as f:
    pkg = json.load(f)
pkg['version'] = version
opt = pkg.get('optionalDependencies', {})
for k in list(opt.keys()):
    # Pin every @moonproof/native-* sub-package to the same version.
    opt[k] = version
with open(path, 'w') as f:
    json.dump(pkg, f, indent=2)
    f.write('\n')
PY
}

for pkg in native-proof native-wallet native-runtime native-indexer; do
  echo "==> packages/$pkg/package.json"
  update_package_json "packages/$pkg/package.json"
done

if [[ -f packages/sdk/package.json ]]; then
  echo "==> packages/sdk/package.json"
  update_package_json "packages/sdk/package.json"
fi

# ---------------------------------------------------------------------------
# 4. moonproof-ffi package manifests under bindings/ffi. publish-ffi.yml
#    refuses a tag any of them disagrees with. Go and Swift take their
#    version from the tag the workflow pushes to their repositories.
# ---------------------------------------------------------------------------
bump_manifest() {
  local path="$1" pattern="$2"
  echo "==> $path"
  if [[ "$DRY_RUN" -eq 1 ]]; then
    echo "  [dry-run] rewrite version in $path"
    return
  fi
  python3 - "$path" "$pattern" "$VERSION" <<'PY'
import re, sys
path, pattern, version = sys.argv[1], sys.argv[2], sys.argv[3]
with open(path) as f:
    text = f.read()
out, n = re.subn(pattern, r'\g<1>' + version + r'\g<2>', text, count=1, flags=re.MULTILINE)
if n != 1:
    print(f'release-bindings: no version found in {path}', file=sys.stderr)
    sys.exit(1)
with open(path, 'w') as f:
    f.write(out)
PY
}

bump_manifest bindings/ffi/python/pyproject.toml '^(version\s*=\s*")[^"]+(")'
bump_manifest bindings/ffi/kotlin/build.gradle.kts '^(version\s*=\s*")[^"]+(")'
bump_manifest bindings/ffi/ruby/moonproof.gemspec '^(\s*spec\.version\s*=\s*")[^"]+(")'
bump_manifest bindings/ffi/csharp/MoonproofFfi.csproj '(<Version>)[^<]+(</Version>)'

# ---------------------------------------------------------------------------
# 8. Cargo.lock — regenerate so the bumped versions are reflected.
#    `cargo update --workspace` pulls only workspace members forward;
#    third-party deps stay where they were.
# ---------------------------------------------------------------------------
echo "==> regenerate Cargo.lock"
run cargo update --workspace --offline 2>/dev/null || run cargo update --workspace

# ---------------------------------------------------------------------------
# 9. Sanity: workspace builds with the new version.
# ---------------------------------------------------------------------------
echo "==> sanity: cargo check --workspace"
run cargo check --workspace --quiet

# ---------------------------------------------------------------------------
# 10. Commit + tag.
# ---------------------------------------------------------------------------
TAG="v$VERSION"
echo "==> git commit + tag $TAG"
run git add -A
run git commit -m "chore(release): $TAG"
run git tag -a "$TAG" -m "Release $TAG"

cat <<EOF

Release $TAG staged locally. To publish:

  git push origin main
  git push origin $TAG

That single tag push fans out to every binding's publish workflow:

  npm:           publish.yml             (native-proof + sdk)
  FFI packages:  publish-ffi.yml         (PyPI, Maven Central, NuGet,
                                          RubyGems, moonproof-go,
                                          moonproof-swift)

EOF
