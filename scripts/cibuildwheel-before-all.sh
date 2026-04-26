#!/usr/bin/env bash
# Runs once per cibuildwheel container before any wheel build.
#
# Inside the manylinux Docker image we don't have Rust by default —
# install it via rustup. After this script runs, cargo + rustup are
# on $PATH for every subsequent step (the [tool.cibuildwheel.linux]
# `environment` config in pyproject.toml prepends ~/.cargo/bin).

set -euo pipefail

if ! command -v cargo >/dev/null 2>&1; then
  echo "==> [cibuildwheel/before-all] installing rustup + stable toolchain"
  curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y --default-toolchain stable --profile minimal
fi

# shellcheck disable=SC1091
source "$HOME/.cargo/env"

# Add the matrix target if a CARGO_TARGET env var was passed in by the
# workflow (only happens for the aarch64 cross-build). When unset,
# rustup defaults to the host triple.
if [[ -n "${CARGO_TARGET:-}" ]]; then
  echo "==> [cibuildwheel/before-all] adding rustup target $CARGO_TARGET"
  rustup target add "$CARGO_TARGET"
fi

echo "==> [cibuildwheel/before-all] done — rustc $(rustc --version) cargo $(cargo --version)"
