#!/usr/bin/env bash
# Synchronized version bump + tag across every Moonproof crate, package,
# FFI binding, and editor extension.
#
# Versioning lives in this script:
#   1. Workspace Cargo.toml `[workspace.package].version` and internal
#      `moonproof-*` dependency version pins in `[workspace.dependencies]`.
#   2. Standalone Cargo.toml manifests (`packages/node`, `packages/vm`,
#      `editors/zed`).
#   3. npm package.json manifests (`packages/{node,runtime,sdk,midnight-js-provider}`,
#      all 12 per-platform NAPI-RS sub-packages under `packages/{node,runtime}/npm/*`,
#      and `editors/vscode/package.json`) plus `optionalDependencies` pins.
#   4. FFI & Flutter manifests (`bindings/ffi/{python,kotlin,ruby,csharp}`,
#      `crates/flutter-sdk/pubspec.yaml`, `editors/zed/extension.toml`).
#
# Usage:
#   ./scripts/release-bindings.sh <version>
#   ./scripts/release-bindings.sh 0.2.0
#   ./scripts/release-bindings.sh --dry-run 0.2.0
#
# Pushing the resulting tag triggers every release workflow keyed off `v*`:
#   - release.yml          → GitHub Release (moonproof + moonproof-server +
#                            bundled @moonproof/node, install.sh, install.ps1,
#                            SHA256SUMS.txt, Homebrew moonproof.rb, VS Code .vsix)
#   - publish-native.yml   → npm (@moonproof/node, @moonproof/vm,
#                            @moonproof/sdk, @moonproof/midnight-js-provider)
#   - publish-crates.yml   → crates.io workspace crates
#   - publish-ffi.yml      → PyPI, Maven Central, NuGet, RubyGems,
#                            moonproof-go, moonproof-swift
#   - release-docker.yml   → GHCR multi-arch moonproof-server image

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
if [[ "$DRY_RUN" -eq 0 && -n "$(git status --porcelain)" ]]; then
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
# 1. Workspace Cargo.toml `[workspace.package].version` + internal crate pins
# ---------------------------------------------------------------------------
echo "==> workspace Cargo.toml"
if [[ "$DRY_RUN" -eq 1 ]]; then
  echo "  [dry-run] rewrite [workspace.package].version and internal moonproof-* workspace deps in Cargo.toml"
else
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

out, dep_count = re.subn(
    r'^(moonproof-[a-z0-9-]+\s*=\s*\{\s*version\s*=\s*")[^"]+("\s*,\s*path\s*=\s*"crates/)',
    r'\g<1>' + version + r'\g<2>',
    out,
    flags=re.MULTILINE,
)
if dep_count == 0:
    print(f'release-bindings: found 0 internal moonproof-* workspace deps in {path}', file=sys.stderr)
    sys.exit(1)

with open(path, 'w') as f:
    f.write(out)
print(f'    updated [workspace.package] + {dep_count} internal workspace dependencies')
PY
fi

# ---------------------------------------------------------------------------
# 2. Standalone Cargo.toml manifests (NAPI-RS crates + Zed extension)
# ---------------------------------------------------------------------------
for cargo_toml in packages/node/Cargo.toml packages/vm/Cargo.toml editors/zed/Cargo.toml; do
  echo "==> $cargo_toml"
  if [[ "$DRY_RUN" -eq 1 ]]; then
    echo "  [dry-run] rewrite [package].version in $cargo_toml"
  else
    python3 - "$cargo_toml" "$VERSION" <<'PY'
import re, sys
path, version = sys.argv[1], sys.argv[2]
with open(path) as f:
    text = f.read()
out, n = re.subn(
    r'(\[package\][^\[]*?version\s*=\s*")[^"]+(")',
    r'\g<1>' + version + r'\g<2>',
    text,
    flags=re.DOTALL,
    count=1,
)
if n != 1:
    print(f'release-bindings: failed to rewrite [package].version in {path}', file=sys.stderr)
    sys.exit(1)
with open(path, 'w') as f:
    f.write(out)
PY
  fi
done

# ---------------------------------------------------------------------------
# 3. package.json manifests (NAPI-RS, platform sub-packages, TS SDKs, VS Code)
# ---------------------------------------------------------------------------
update_package_json() {
  local file="$1"
  if [[ "$DRY_RUN" -eq 1 ]]; then
    echo "  [dry-run] update version (+ optionalDependencies) in $file"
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
    if k.startswith('@moonproof/'):
        opt[k] = version
peers = pkg.get('peerDependencies', {})
for k in list(peers.keys()):
    if k.startswith('@moonproof/'):
        peers[k] = f'^{version}'
with open(path, 'w') as f:
    json.dump(pkg, f, indent=2)
    f.write('\n')
PY
}

for pkg_json in \
  package.json \
  packages/node/package.json \
  packages/node/npm/*/package.json \
  packages/vm/package.json \
  packages/vm/npm/*/package.json \
  packages/sdk/package.json \
  packages/midnight-js-provider/package.json \
  packages/wallet/package.json \
  packages/wallet-ui/package.json \
  packages/react/package.json \
  packages/wasm/package.json \
  packages/test/package.json \
  packages/unplugin/package.json \
  packages/extension/package.json \
  packages/docs-site/package.json \
  editors/vscode/package.json
do
  if [[ -f "$pkg_json" ]]; then
    echo "==> $pkg_json"
    update_package_json "$pkg_json"
  fi
done

# ---------------------------------------------------------------------------
# 4. FFI, Flutter, and Zed extension manifests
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
bump_manifest bindings/ffi/csharp/Moonproof.csproj '(<Version>)[^<]+(</Version>)'
bump_manifest crates/flutter-sdk/pubspec.yaml '^(version:\s*)[^\s]+()'
bump_manifest editors/zed/extension.toml '^(version\s*=\s*")[^"]+(")'

# ---------------------------------------------------------------------------
# 5. Cargo.lock & bun.lock — regenerate so bumped workspace versions are
#    reflected and CI `bun install --frozen-lockfile` stays green.
#    `cargo update --workspace` pulls only workspace members forward;
#    third-party deps stay pinned.
# ---------------------------------------------------------------------------
echo "==> regenerate Cargo.lock"
run cargo update --workspace --offline 2>/dev/null || run cargo update --workspace

if command -v bun >/dev/null 2>&1; then
  echo "==> regenerate bun.lock"
  run bun install --lockfile-only
fi

# ---------------------------------------------------------------------------
# 6. Sanity: workspace compiles cleanly at the new version.
# ---------------------------------------------------------------------------
echo "==> sanity: cargo check --workspace"
run cargo check --workspace --quiet

# ---------------------------------------------------------------------------
# 7. Commit + tag.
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

That single tag push fans out to every release workflow:

  CLI & VS Code: release.yml            (moonproof, moonproof-server,
                                         moonproof-wallet-server,
                                         bundled @moonproof/node, installers,
                                         Homebrew formula, VS Code .vsix)
  npm packages:  publish-native.yml     (@moonproof/node, @moonproof/vm,
                                         @moonproof/wasm, @moonproof/wallet,
                                         @moonproof/wallet-ui, @moonproof/react,
                                         @moonproof/test, @moonproof/sdk,
                                         @moonproof/midnight-js-provider)
  crates.io:     publish-crates.yml     (workspace Rust crates)
  FFI packages:  publish-ffi.yml        (PyPI, Maven Central, NuGet,
                                         RubyGems, moonproof-go,
                                         moonproof-swift)
  Docker GHCR:   release-docker.yml     (ghcr.io/.../moonproof-server)

EOF
