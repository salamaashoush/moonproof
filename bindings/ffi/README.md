# bindings/ffi/

UniFFI bindings of [`moonproof-ffi`](../../crates/ffi) for Python,
Kotlin, Swift, Go, Ruby and C#. Users install the published packages;
nothing generated is committed here. Each subdirectory holds the
hand-written manifest for one language, and
`scripts/generate-ffi-packages.sh` fills it in with the generated module
and the cdylib.

## Published packages

Every package is released from one `v*` tag by
`.github/workflows/publish-ffi.yml`, at the workspace version, for
linux x86_64 and aarch64 (glibc 2.28 or newer), macOS x86_64 and arm64
(11.0 or newer) and windows x86_64.

- Python: `moonproof` on PyPI, one `py3-none-<platform>` wheel per
  platform with its cdylib inside the package.
- Kotlin/JVM: `io.github.salamaashoush:moonproof` on Maven Central, one JAR carrying
  every platform's cdylib under `<os>-<arch>/`;
  `NativeLibraryLoader` extracts the matching one at load time.
- C#: `Moonproof` on nuget.org, with the cdylibs under
  `runtimes/<rid>/native/`, where .NET resolves them by RID.
- Ruby: `moonproof` on RubyGems, one platform gem per platform
  (`x86_64-linux-gnu`, `aarch64-linux-gnu`, `x86_64-darwin`,
  `arm64-darwin`, `x64-mingw-ucrt`). There is no source gem, so other
  platforms fail at install rather than at load.
- Go: module `github.com/salamaashoush/moonproof-go`, tagged
  `vX.Y.Z` in its own repository (below).
- Swift: package `https://github.com/salamaashoush/moonproof-swift`,
  tagged `X.Y.Z` in its own repository, with the native library as a
  macOS xcframework attached to this repository's GitHub Release.

The GitHub Release for the tag also carries each platform's bare cdylib
as `moonproof-ffi-<target>.tar.gz`.

### Why Go and Swift live in their own repositories

Neither has a registry: both resolve a package from a git tag, so the
generated sources have to sit in a tagged commit.

Go modules may live in a subdirectory with a `bindings/ffi/go/vX.Y.Z`
tag, and that tag could point at a release-only commit holding the
generated code. cgo, though, links at build time and Go has no
install hook, so the cdylibs must be inside the module too: about
50 MB compressed per release. `git clone` fetches every tag, so each
release would add that to every clone of this repository. A separate
module repository confines the weight to Go users, who download only
the module zip of the version they pin through the module proxy. The
cost is a second repository, a deploy key, and an import path that
does not mention this repository.

SwiftPM needs `Package.swift` at the repository root and a plain
semver tag. In this repository that tag is the `v*` tag that triggers
the release, and pointing it at a commit with generated sources would
rewrite a published tag. The xcframework itself is too large for git,
so it is a release asset and the manifest in `moonproof-swift`
references it by URL and checksum.

## Developing against an unreleased checkout

```sh
scripts/generate-ffi-packages.sh                  # host platform
scripts/generate-ffi-packages.sh --target x86_64-unknown-linux-gnu
scripts/generate-ffi-packages.sh --help
```

The default builds the cdylib for the host and generates every
language. `uniffi-bindgen-go` and `uniffi-bindgen-cs` are not on
crates.io; `mise run setup-bindgens` installs the pinned versions, and
without them Go and C# are skipped. A Linux target other than the host
is cross-built with `cargo-zigbuild`.

Scaffolded projects (`moonproof init`) pin the published package and
switch to this directory when `MOONPROOF_FFI_PACKAGES` points at it
(Swift, Kotlin, C#, Ruby). For Python, `pip install
<checkout>/bindings/ffi/python`; for Go, a `replace` directive on
`<checkout>/bindings/ffi/go`. Each language's README has the details.

## Releasing

`cargo xtask release-bindings X.Y.Z` bumps every manifest and tags.
The workflow refuses a tag that any manifest disagrees with, and
publishes nothing until every package has built. One-time setup:

- PyPI: a trusted publisher for project `moonproof` bound to this
  repository, workflow `publish-ffi.yml`, environment `pypi`.
- RubyGems: a trusted publisher for gem `moonproof` bound to the same
  workflow, environment `rubygems`. The first release of a new gem
  goes through a pending trusted publisher, which needs the owning
  account's ID passed as `owner` to
  `rubygems/configure-rubygems-credentials` for that one run.
- nuget.org: a trusted publishing policy for this repository and
  workflow, and the nuget.org account name in the repository variable
  `NUGET_USER`. Environment `nuget`.
- Maven Central: a Central Portal account with the `io.github.salamaashoush`
  namespace verified, a user token in the secrets
  `MAVEN_CENTRAL_USERNAME` and `MAVEN_CENTRAL_PASSWORD`, and an
  ASCII-armored GPG private key (public half on a keyserver) in
  `MAVEN_SIGNING_KEY` with its passphrase in
  `MAVEN_SIGNING_KEY_PASSWORD`. Environment `maven-central`.
- Go: the repository `salamaashoush/moonproof-go` with at least one
  commit on its default branch, and a deploy key with write access
  whose private half is the secret `GO_MODULE_DEPLOY_KEY`.
  Environment `go-module`.
- Swift: the same for `salamaashoush/moonproof-swift`, secret
  `SWIFT_PACKAGE_DEPLOY_KEY`, environment `swift-package`.

The environments can carry required reviewers; nothing else depends on
them existing. The repository names are `GO_MODULE_REPO` and
`SWIFT_PACKAGE_REPO` at the top of the workflow.

Package names (`moonproof` on PyPI and RubyGems, `Moonproof`
on nuget.org, `io.github.salamaashoush` on Maven Central) have to be free or
owned before the first release.
