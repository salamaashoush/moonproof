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
  echo "       moonproof toolchain install --source fork" >&2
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
failed=()
skipped_v3=()
for source in "$fixtures_root"/**/*.compact; do
  contract_dir="$(dirname "$source")"
  echo "==> compiling $(basename "$source")"
  # A verifier key is tied to its proof stack: ledger 9 reads the
  # `verifier-key[v7]` that ZKIR v3 produces, ledger 8 the
  # `verifier-key[v6]` of ZKIR v2. compactc 0.36 removed the v2 backend,
  # so `keys/` and `zkir/` hold the v3 set exactly as compactc emits it
  # (and as `compiler/contract-manifest.json` certifies it). The v2 set,
  # last emitted by 0.34.100, sits in `keys-v2/` and `zkir-v2/` for the
  # ledger-8 build and is left as it is.
  #
  # compactc reports a source error as an "Exception:" line but still
  # exits 0, so a failure is detected by checking that the compile
  # actually produced a contract-info.json. Without this the loop
  # silently leaves stale outputs behind and reports success, which is
  # worse than failing: the fixtures then disagree with the compiler
  # they claim to come from.
  out="$(mktemp -d)"
  log="$(mktemp)"
  if ! "$compactc_bin" "$source" "$out" > "$log" 2>&1 \
    || [ ! -f "$out/compiler/contract-info.json" ]; then
    failed+=("$source")
    cat "$log" >&2
    rm -rf "$out" "$log"
    continue
  fi
  rm -rf "$contract_dir/contract" "$contract_dir/compiler"
  cp -r "$out/contract" "$contract_dir/contract"
  cp -r "$out/compiler" "$contract_dir/compiler"

  # zkir-v3 writes the .bzkir before deriving keys, so a panic during
  # key generation leaves an empty `keys/`; a pure library module (the
  # vendored OpenZeppelin ones) declares no provable circuits and has no
  # keys in either generation. Only the first is a loss.
  rm -rf "$contract_dir/keys" "$contract_dir/zkir"
  if [ -n "$(ls -A "$out/keys" 2>/dev/null)" ]; then
    cp -r "$out/keys" "$contract_dir/keys"
    cp -r "$out/zkir" "$contract_dir/zkir"
  elif [ -n "$(ls -A "$out/zkir" 2>/dev/null)" ]; then
    skipped_v3+=("$(basename "$source")")
    cat "$log" >&2
  fi
  rm -rf "$out" "$log"

  # `codegen-core` reads the nested `compiler/runtime-ir.cbor`; the JS
  # package tests and the lift differential corpus read a flat copy at
  # the contract root. Keep them in lockstep — a stale flat copy silently
  # tests a different IR than the one just compiled.
  if [ -f "$contract_dir/compiler/runtime-ir.cbor" ]; then
    cp "$contract_dir/compiler/runtime-ir.cbor" "$contract_dir/runtime-ir.cbor"
  fi

  count=$((count + 1))
done

if [ "${#skipped_v3[@]}" -gt 0 ]; then
  echo "error: zkir-v3 produced circuits but no keys for ${#skipped_v3[@]} contract(s):" >&2
  for f in "${skipped_v3[@]}"; do echo "        $f" >&2; done
  exit 1
fi

if [ "${#failed[@]}" -gt 0 ]; then
  echo "error: ${#failed[@]} contract(s) failed to compile:" >&2
  for f in "${failed[@]}"; do echo "         $f" >&2; done
  exit 1
fi

if [ "$count" -eq 0 ]; then
  echo "no .compact sources found under $fixtures_root"
else
  echo "==> compiled $count contract source(s)"
fi
