# Handover docs

Open workstreams. Read [`../RULES.md`](../RULES.md) first.

0. **[ledger9-ga-revival.md](ledger9-ga-revival.md)** — start here.
   Every network has run ledger 9 since November 2026; ledger 9 is now
   the default build, on GA crates, compactc 0.36.1 and the GA harness
   images. Lists what is still open (SDK, Blockfrost presets, the fork
   release).

1. **[ledger-dual-single-binary.md](ledger-dual-single-binary.md)** —
   one binary serving ledger 8 and ledger 9, dispatching once per
   session on the network's protocol version. Since the hard fork this
   is needed only to read pre-fork history on mainnet and preprod.

2. **[midnight-ecosystem-backlog.md](midnight-ecosystem-backlog.md)** —
   everything else upstream shipped that we do not have. The dust-spend
   failure that headed this list (node error **170**,
   `MalformedError::InvalidDustSpendProof`) now passes on indexer
   4.4.0-rc.2 inside the full sweep; it needs a few more clean runs
   before it can be closed.

3. **[midnight-ecosystem-survey.md](midnight-ecosystem-survey.md)** —
   the ecosystem beyond the repos we track. All eight missing repos are
   now cloned and the MIPs are triaged: of fourteen, only 0001, 0002
   and 0003 are Accepted, so the proposal surface is far smaller than
   it looked.

4. **[compact-0.33-catchup.md](compact-0.33-catchup.md)** — **done.**
   Kept for the measured findings (the v6/v7 two-condition table, the
   OpenZeppelin breaking change, the two codegen gaps it exposed).

## State at hand-off

Measured 2026-11-24 on macOS (Colima), not assumed.

| | |
|---|---|
| ledger | GA crates; ledger 9 default, `--features moonproof-cli/ledger8` opt-in |
| harness | node 2.1.101 / indexer 4.4.101 / proof-server 9.0.2 |
| compactc | fork rebased to 0.36.1 locally; **not pushed, not released** |
| fixtures | all 11 recompiled at 0.36.1; v3 key sets for all, `schnorr_gate` included |
| unit tests | **1411 pass, 0 fail** on ledger 9 *and* ledger 8 |
| clippy | no errors on either generation; pre-existing pedantic warnings only |
| `cargo xtask check-ledger-boundary` | clean |
| live ledger-9 sweep | 62 of 65 `--ignored` tests pass back to back. Of the other three: the console e2e passes once `wallet new` + `faucet` set up its keystore; `shielded_transfer_reaches_in_block` hits error 170 straight after the other suites and passes alone; `decrypt_onchain_mint_with_genesis_wallet_keys` needs a hand-captured `/tmp/mint_tx.hex` |

**`cargo fmt --all -- --check` reports ~1008 diffs across the tree.**
That is pre-existing drift in uncommitted work, not caused by the
current changes, and it spans files nobody touched this session.
Deciding whether to absorb it in one formatting commit is a judgement
call that has not been made — nothing is blocked on it except rule 12's
pre-commit gate.

## What the codegen work changed

Every statically-typed emitter used to hand circuit arguments straight
to `execute_circuit`, which takes a `RuntimeValue`. Only the no-argument
case was correct. C#, Kotlin and Go failed to compile; Swift, Python and
Ruby "passed" because their gates only check syntax, so they were
emitting code that would have failed at the FFI boundary at runtime.

The lowering is now named once in
`moonproof_codegen_core::convert` — a table derived from what
`moonproof_runtime::ir::descriptor::encode_literal` actually accepts,
not from guesswork — and each emitter renders it, giving every
generated nominal its own `toRuntimeValue`. The hand-written FFI stubs
in the gates were also wrong in ways that hid the bug (`RuntimeValue`
as a bare `interface{}` in Go, `ReadCounterField` typed as an integer
when the FFI returns a decimal string, invented variant names); they
are now copied from the `bindings/ffi/**` output that
`scripts/generate-ffi-packages.sh` generates.
