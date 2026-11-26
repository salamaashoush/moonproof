# RFC 0010: Test and automation runner

| Status | Accepted, revised 2026-11-26 |
|---|---|
| Created | 2026-11-25 |
| Related | 0009 (the Rust contract-testing harness this generalises) |

**Revision, 2026-11-26.** The first version ran tests, scripts and the
console on an embedded QuickJS engine with moonproof's own runner. That
meant a second JavaScript binding beside the Node addon, a runner to
maintain, and tests that never exercised the binding applications ship
with. The design is now one Rust core and each language's own test
runner: TypeScript runs on Bun (the targeted runtime) or Node, over the
native addon, with `bun test` or vitest. The sections below describe the
revised design.

## Summary

`moonproof test` runs contract tests in every language through one Rust
core, against an in-process simulator or a live network, with each
language's own test runner. For TypeScript that is `bun test` (or vitest
on Node) with the `moonproof/test` fixtures; `moonproof run` and
`moonproof console` run scripts and a REPL on the same runtime and addon.

```ts
import { test, expect } from "moonproof/test";

test.use({ chainKind: "simulator" });

test("only the owner can increment", async ({ deploy, alice, bob }) => {
  const counter = await deploy("counter", { as: alice });
  await counter.increment();
  expect(await counter.ledger.round()).toBe(1n);
  await expect(counter.as(bob).increment()).toRevert("not owner");
});
```

## Layers

1. **The core**: `moonproof-testkit`, `moonproof-session` and
   `moonproof-runtime-ir`. It knows no language, and its values are
   `RuntimeValue`s, never JSON. It holds:
   - `ContractChain`, one interface over the simulator and a configured
     network. It deploys, joins, calls, batches and maintains contracts,
     and reads typed ledger fields, balances and time.
   - `Project`, which finds contracts by name or path, accounts and
     network chains.
   - The test semantics every language shares. Its `expect` answers
     balance changes, events and exposure; coverage merges across
     processes; snapshots isolate tests.
   - `Session`, the wallet, network and transaction operations.
   - `present`, how every binding shows a value: a `Uint` by its bound, a
     `Counter` as a big integer, receipts, token strings.
2. **Bindings**, thin: the Node addon for TypeScript and JavaScript, the
   FFI bindings for other languages, the Rust crates directly.
3. **Each language's own runner**: `bun test` or vitest for TypeScript,
   `cargo test` for Rust, pytest and the rest for theirs. A language's
   fixtures and matchers bind the core's semantics to its runner and
   decide nothing themselves.

`moonproof test` orchestrates: it reads `[test]`, picks the chain, wallet
and shard, runs the language's runner with that contract in the
environment (`MOONPROOF_TEST_CHAIN`, `MOONPROOF_WALLET`,
`MOONPROOF_COVERAGE_DIR`), and merges each worker's coverage into one
report.

## The TypeScript API

Tests run on `bun test` (or vitest under Node) and import their fixtures
from `moonproof/test`:

- `test(name, ({ chain, deploy, alice, ... }) => ...)`, with `only`,
  `skip`, `describe` and the runner's hooks;
- `test.use({ chainKind, timeout })` for the tests below it in a block;
- `expect` is the runner's, with the contract matchers added:
  `toRevert(reason?)`, `toChangeBalance(who, delta, token?)`,
  `toEmit(kindOrTag)` and `toExpose(secret)`. Each asks the core (a
  `Receipt` or a `Contract` answers it), so another language's matchers
  agree.

Fixtures:

- `chain`: one per chain kind per worker process. On the simulator every
  test runs between a snapshot and a revert, so each starts from the same
  state.
- `deploy`: deploys a project contract by name, or a loaded `Artifact`.
- `alice` ... `eve` and `account(name)`: resolved only when a test asks,
  since on a network only the signing wallet and names
  `[dev.accounts.<name>] wallet` maps to it exist.

Every test runs on the simulator by default; `--chain localdev` (or
`[test] use.chainKind`, or `test.use`) runs it on a network, where calls
are proven, a test gets ten minutes, and `advance`, `snapshot` and
`revert` reject. A network run keeps to one process; a wallet's signing
turns are also held across processes, through a lock file per network and
wallet, so any processes signing with it take turns.

Types come from the addon: `@moonproof/node` ships `moonproof.d.ts`
(its generated bindings with the chain API typed over the project's
contracts) and `test.d.ts`. `moonproof build` copies both from the addon
the project runs against into `.moonproof/types/moonproof/`, and writes
`contracts.d.ts` beside it, which declares each compiled contract's
circuits, ledger fields, witnesses and constructor arguments in
`Contracts`. The template's `tsconfig.json` maps `moonproof` and
`moonproof/test` to the copies.

Values cross by their declared type, so each has one JS type: a `Uint`
whose bound fits a JS number is a `number`, a wider `Uint` and a `Counter`
a `bigint`, bytes a `Uint8Array`, an enum its variant's name, and a circuit
returning `[]` answers `undefined`. A witness is
`(privateState, ...args) => ({ observed, next })`.

## Scripts and the console

`moonproof run deploy.ts` runs a file on Bun (or Node, with
`--runtime node`) with `moonproof` bound to the native addon, on the
network the project configures. `simulator()` and `connect(network?)`
answer the chains tests use, with the same contract handles, so a script
rehearses on the simulator what it then does on a network. Deployments go
through the deployment cache `moonproof deploy` uses.

`moonproof console` opens Node's REPL on the same runtime with the module's
exports as globals. The wallet is unlocked before the prompt takes the
terminal, so a password prompt never competes with it.

## The command

`moonproof test` dispatches by `[project] language`:

- TypeScript and JavaScript go to `bun test` (`--parallel` on the
  simulator) or vitest under Node, with `moonproof` and `moonproof/test`
  bound through a Bun preload or a generated vitest config;
- other languages go to their own test command (`cargo test`, `pytest`, ...).

`[test]` in `moonproof.toml` supplies `testDir`, `timeout`, `retries`,
`workers`, `outputDir` and `use.chainKind`. The command passes a filter
(`-t`), `--workers`, `--retries`, `--shard`, `--reporter`,
`--update-snapshots`, `--chain`, `--wallet` and `--coverage` to the
runner; with `--coverage` every worker writes its circuit counts and the
run reports their sum and writes `coverage.json`.

## Performance

Measured on the simulator with a debug core: seven tests take 271 ms on
`bun test`, 334 ms on the former QuickJS runner and 625 ms on vitest; 70
tests across ten files take 298 ms with `bun test --parallel`, against 541
ms and 623 ms. Bun runs files one after another by default (2.45 s for the
70), which is why the simulator run passes `--parallel`.
