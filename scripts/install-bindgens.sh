#!/usr/bin/env bash
# Install the third-party UniFFI bindgens moonproof-ffi needs for Go and
# C#. Neither is on crates.io, so both install from git at a pinned
# revision. Used by `mise run setup-bindgens` and the release workflow.

set -euo pipefail

# Upstream uniffi-bindgen-go stops at UniFFI 0.31; this fork carries the
# port to 0.32. Return to upstream once NordSecurity tags a 0.32 release.
echo "==> Installing uniffi-bindgen-go (fork, uniffi-0.32)"
cargo install --locked \
  --git https://github.com/salamaashoush/uniffi-bindgen-go \
  --rev fa6f1d7e23a1963e863fa9e7b637c56bbb7b986e \
  uniffi-bindgen-go

echo "==> Installing uniffi-bindgen-cs"
cargo install --locked \
  --git https://github.com/NordSecurity/uniffi-bindgen-cs \
  --tag v0.12.0+v0.32.0 \
  uniffi-bindgen-cs

bin="${CARGO_INSTALL_ROOT:-${CARGO_HOME:-$HOME/.cargo}}/bin"
"$bin/uniffi-bindgen-go" --version
"$bin/uniffi-bindgen-cs" --version
