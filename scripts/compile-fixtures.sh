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
failed=()
skipped_v3=()
for source in "$fixtures_root"/**/*.compact; do
  contract_dir="$(dirname "$source")"
  echo "==> compiling $(basename "$source")"
  # compactc writes into <target_dir>/{contract,zkir,keys,compiler}/.
  # We compile in-place so the outputs land next to the source.
  #
  # compactc reports a source error as an "Exception:" line but still
  # exits 0, so a failure is detected by checking that the compile
  # actually produced a contract-info.json newer than the source. Without
  # this the loop silently leaves stale outputs behind and reports
  # success, which is worse than failing: the fixtures then disagree with
  # the compiler they claim to come from.
  if ! "$compactc_bin" "$source" "$contract_dir"; then
    failed+=("$source")
    continue
  fi
  info="$contract_dir/compiler/contract-info.json"
  if [ ! -f "$info" ] || [ "$source" -nt "$info" ]; then
    failed+=("$source")
    continue
  fi

  # A verifier key is tied to its proof stack: the default ZKIR v2 build
  # emits `verifier-key[v6]`, which ledger 8 reads, while ledger 9 needs
  # the `verifier-key[v7]` that only `--feature-zkir-v3` produces. One
  # binary has to serve both generations, so both key sets are committed
  # — the v3 artifacts alongside in `keys-v3/` and `zkir-v3/`, which
  # `FileSystemZkConfigProvider` prefers when this build proves v3.
  v3_out="$(mktemp -d)"
  v3_log="$(mktemp)"
  "$compactc_bin" --feature-zkir-v3 "$source" "$v3_out" > "$v3_log" 2>&1 || true
  # `-d` alone is not enough: zkir-v3 writes the .bzkir before deriving
  # keys, so a panic during key generation leaves an empty `keys/`.
  if [ -n "$(ls -A "$v3_out/keys" 2>/dev/null)" ]; then
    rm -rf "$contract_dir/keys-v3" "$contract_dir/zkir-v3"
    cp -r "$v3_out/keys" "$contract_dir/keys-v3"
    cp -r "$v3_out/zkir" "$contract_dir/zkir-v3"
  elif [ -d "$v3_out/zkir" ] || [ -d "$v3_out/contract" ]; then
    # Reached the zkir stage but produced no keys. Two very different
    # causes, so they are reported apart: a pure library module (the
    # vendored OpenZeppelin ones) declares no provable circuits and so
    # has no keys in *either* generation — nothing is missing. A
    # contract that does have a v6 key set but no v3 one was refused by
    # zkir-v3: compactc 0.33's zkir-v3 panics with "ZkStdLibArch must
    # enable jubjub" on any contract using the jubjub natives, so those
    # keep a v6 key set only until upstream ships a zkir-v3 with that
    # arch enabled. Warn rather than fail — the ledger-8 artifacts are
    # complete and the ledger-9 side degrades to a visible skip.
    rm -rf "$contract_dir/keys-v3" "$contract_dir/zkir-v3"
    if [ -n "$(ls -A "$contract_dir/keys" 2>/dev/null)" ]; then
      skipped_v3+=("$(basename "$source")")
    fi
  else
    failed+=("$source (zkir-v3)")
    cat "$v3_log" >&2
  fi
  rm -rf "$v3_out" "$v3_log"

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
  echo "note: no ZKIR-v3 key set for ${#skipped_v3[@]} contract(s); ledger-9 tests skip them:" >&2
  for f in "${skipped_v3[@]}"; do echo "        $f" >&2; done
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
