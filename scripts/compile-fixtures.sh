#!/usr/bin/env bash
#
# Compile every `.compact` source file under
# `crates/test-fixtures/contracts/**/` and write the resulting
# `.zkir`, `.bzkir`, prover-key, and verifier-key files next to the
# source.
#
# Moonproof ships the compiled outputs committed into the repository so
# `cargo test` works without `compactc` installed. This script is only
# needed when adding a new `.compact` source or bumping the compiler.
#
# Compactc toolchain: installed via `compactc-version` at
# `~/.compact/versions/<version>/<triple>/`. The stock wrapper
# `~/.compact/bin/compactc` is broken at the time of writing (points at
# a non-existent `compactc.bin`), so we resolve the latest installed
# version ourselves and put its directory on PATH (zkir lives there
# too; compactc shells out to it for final circuit compilation).

set -euo pipefail

repo_root="$(cd "$(dirname "$0")/.." && pwd)"
fixtures_root="$repo_root/crates/test-fixtures/contracts"

if ! command -v compactc >/dev/null 2>&1 && ! [ -d "$HOME/.compact/versions" ]; then
  echo "error: compactc not installed. Install via:" >&2
  echo "       curl --proto '=https' --tlsv1.2 -LsSf https://github.com/midnightntwrk/compactc/releases/download/compactc-v0.30.0/compactc-installer.sh | sh" >&2
  exit 1
fi

# Pick the newest installed compactc version (lexicographic sort is
# fine for `0.x.y`-style version strings up to the foreseeable future).
compact_versions_dir="$HOME/.compact/versions"
latest_version="$(ls -1 "$compact_versions_dir" | sort -V | tail -n 1)"
triple_dir="$(ls -1d "$compact_versions_dir/$latest_version"/*/ | tail -n 1)"
compactc_bin="${triple_dir%/}/compactc.bin"

if [ ! -x "$compactc_bin" ]; then
  echo "error: expected compactc.bin at $compactc_bin but it is missing" >&2
  exit 1
fi

# compactc shells out to `zkir` for proving-key generation — it lives
# next to the binary in the same versioned directory.
export PATH="${triple_dir%/}:$PATH"

echo "==> using compactc v$latest_version ($compactc_bin)"

shopt -s globstar nullglob
count=0
for source in "$fixtures_root"/**/*.compact; do
  contract_dir="$(dirname "$source")"
  echo "==> compiling $(basename "$source")"
  # compactc writes into <target_dir>/{contract,zkir,keys,compiler}/.
  # We compile in-place so the outputs land next to the source.
  "$compactc_bin" "$source" "$contract_dir"
  count=$((count + 1))
done

if [ "$count" -eq 0 ]; then
  echo "no .compact sources found under $fixtures_root"
else
  echo "==> compiled $count contract source(s)"
fi
