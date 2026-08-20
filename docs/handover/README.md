# Handover docs

Open workstreams. Read [`../RULES.md`](../RULES.md) first.

1. **[ledger-dual-single-binary.md](ledger-dual-single-binary.md)** —
   the hard constraint, and the only large piece not started. One
   binary must serve ledger 8 and ledger 9, dispatching once per
   session on the network's protocol version. Two feature-selected
   builds is not an acceptable outcome.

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

Everything below is measured, not assumed.

| | |
|---|---|
| compactc | fork released as `compactc-v0.33.122-runtime-ir.1`, installed, `DEFAULT_FORK_VERSION` bumped |
| fixtures | all 11 recompiled at 0.33.122, dual v6/v7 key sets |
| unit tests | **1401 pass, 0 fail** on ledger 8 *and* ledger 9 |
| clippy | clean on both generations, `--all-targets` |
| `cargo xtask check-ledger-boundary` | clean |
| codegen gates | all 17 previously-failing `--ignored` gates green |
| live ledger-8 suites | every one green; see the backlog for the single load-dependent failure |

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
are now copied from the checked-in `bindings/ffi/**` output.
