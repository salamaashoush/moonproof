# RFC 0010: Test and automation runner

| Status | Accepted |
|---|---|
| Created | 2026-11-25 |
| Related | 0009 (the Rust contract-testing harness this generalises) |

## Summary

`moonproof test` runs TypeScript test files today by shelling out to
`cargo test`, which does nothing for them, and `moonproof console` evaluates
plain JavaScript only. This RFC adds a test and automation runner that runs
`*.test.ts` files and `*.ts` scripts on the embedded ferrijs engine, against
an in-process simulator or a live network, with one Rust core that other
languages can drive later.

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

Three layers, each usable without the one above it.

1. **`ferrijs-test` and `ferrijs-expect`** (in the ferrijs repository). A
   generic test runner with no blockchain or browser knowledge:
   - the test model (suites, tests, hooks, annotations, steps) and the plan
     builder;
   - a dispatcher with parallel and serial suites, retries and sharding;
   - a fixture graph with test, worker and global scopes;
   - discovery, filtering, listing and reporters (list, line, dot, json,
     junit, github);
   - the JavaScript frontend: rolldown bundling of TypeScript to cached
     bytecode, collection of `test` / `describe` registrations, and
     per-worker execution;
   - Jest-compatible matchers implemented in Rust, bound to JavaScript.

   The model, dispatcher, fixture graph, reporters, matchers and JavaScript
   frontend are ported from ferridriver's runner, whose browser-free parts
   are already shaped this way. A host plugs in through a trait: it supplies
   extensions (globals and modules) and fixtures. ferridriver can move onto
   the same core later, keeping its browser fixtures.

2. **`moonproof-testkit`** (this repository). The language-agnostic contract
   environment every frontend drives. Values are `RuntimeValue`s, never
   JSON:
   - load a contract artifact by project name or path;
   - deploy it, call circuits, and read typed ledger fields;
   - named accounts;
   - cheatcodes (time travel, snapshot and revert, expected reverts,
     circuit coverage).

   It has two chains behind one interface:
   - `simulator`: in-process circuit execution, no proofs, milliseconds per
     call;
   - a network (`localdev` or any configured preset): real proofs, real
     fees, and accounts funded from genesis per test, so tests never contend
     for the genesis wallet.

   The console, the runner and the Rust `moonproof-test` crate all sit on
   it.

3. **Frontends.**
   - **TypeScript, via ferrijs:** a ferrijs extension exposes
     `moonproof/test` (the runner API plus the contract fixtures) and
     `moonproof` (the environment API scripts and the REPL use).
   - **Rust:** `#[moonproof::test]` stays as it is and moves onto
     `moonproof-testkit`.
   - **Other languages:** a later frontend speaks to the runner over its
     JSON event protocol.

## The TypeScript API

The API is Playwright Test's, because it is the most capable declarative
test API in the TypeScript ecosystem and ferridriver already implements it:

- `test`, `describe`, the hooks, `test.skip` / `only` / `fixme` / `fail` /
  `slow`, `test.step` and `test.info()`;
- `test.use` to configure per file or per describe;
- `test.extend` for composable, lazily-resolved fixtures.

Matchers are Jest's, plus contract-specific ones:

- `toRevert(reason?)`, for expected reverts;
- `toEmitUnshielded`, for token movements;
- `toChangeBalance`, for balance changes.

Built-in fixtures:

- `chain`: the environment, with its cheatcodes (`chain.advance`,
  `chain.snapshot`, `chain.revert`). It is worker-scoped; an automatic
  test-scoped fixture snapshots it before each test and reverts after.
- `deploy`: deploys a contract by name.
- `alice` ... `eve`: named accounts. Fresh per test on a network; distinct
  keys on the simulator.

Options set through `test.use`:

- `chainKind`: `"simulator"` or a network name (a fixture is already
  named `chain`, and an option cannot share a fixture's name);
- `fund`: per-account NIGHT on a network.

Every test runs on the simulator by default. The same file runs on a network
with `--chain localdev` (and `--wallet`, else `[wallet] default_wallet`).
There, `connect()` builds the chain: calls are proven and wait for
finality, so the run uses one worker and a test gets ten minutes unless
`[test] timeout` says otherwise; `advance`, `snapshot` and `revert` reject,
so each test works with the contracts it deploys. Every call is signed by
the unlocked wallet, and an account name resolves only when
`[dev.accounts.<name>] wallet` maps it to that wallet. Funding a fresh
wallet per account (the `fund` option) is the step that lets `alice` and
`bob` differ on a network.

Types come from the binary: `moonproof build` writes `ferrijs-test.d.ts`,
`moonproof.d.ts` (the `moonproof` and `moonproof/test` modules) and
`contracts.d.ts` (each compiled contract's circuits, ledger fields,
witnesses and constructor arguments) under `.moonproof/types`, which the
template's `tsconfig.json` includes. No npm package is needed to write or
type-check a test, and `deploy` refuses a contract name the project does not
declare.

Values cross by their declared type, so each has one JS type: a `Uint`
whose bound fits a JS number is a `number`, a wider `Uint` and a `Counter`
a `bigint`, bytes a `Uint8Array`, an enum its variant's name, and a circuit
returning `[]` answers `undefined`. A witness is
`(privateState, ...args) => ({ observed, next })`.

## Scripts

`moonproof run deploy.ts` runs a file once with the `moonproof` module
bound, on the network the project configures. `simulator()` and
`connect(network?)` in the same module answer the chains tests use, with
the same contract handles, so a script rehearses on the simulator what it
then does on a network. Deployments go through the same
deploy journal `moonproof deploy` uses, so a rerun is idempotent and
resumable. The console's `--exec` becomes the same path, which gives it
TypeScript, imports and the bytecode cache.

## The command

`moonproof test` dispatches by the files the project has:

- TypeScript and JavaScript projects (`[project] language`) go to the
  runner, which discovers `*.test.ts`, `*.spec.ts` and their `.js` forms;
- other languages go to their own test command (`cargo test`, `pytest`, ...).

Both are driven by one `[test]` section in `moonproof.toml`:

- `testDir`, `testMatch`, `timeout`, `retries`, `workers`, `reporter`,
  `projects`;
- `use.chainKind`, the default chain.

The runner's flags mirror Playwright's:

- a positional filter (Playwright's `--grep`), `--project`, `--shard`,
  `--workers`, `--retries`, `--reporter`, `--list`, `--forbid-only`,
  `--update-snapshots`;
- `--chain`, which sets `use.chainKind`.

## Isolation and performance

Each worker owns one realm and one environment. Fixtures in worker scope
(the simulator instance, a funded deployer) are built once per worker, and
those in test scope once per test. On the simulator, a test-scoped
`snapshot` / `revert` around each test makes repeated setup free. Bundling is
done once per run, and the bytecode cache skips both the bundler and the
compiler when no input changed.
