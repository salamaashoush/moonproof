// `moonproof/test`: contract fixtures and matchers bound to the
// runtime's own test runner (bun:test under Bun, vitest under Node; see
// test-bun.mjs and test-node.mjs). Every rule they apply (accounts,
// isolation, balance changes, events, exposure) is the core's; this file
// only binds it to the runner.
import { createRequire } from "node:module";

const native = createRequire(import.meta.url)("./index.js");

/** The fixtures and matchers, bound to `runner` (bun:test or vitest). */
export function bind(runner) {
  /** The chain the run tests on: `MOONPROOF_TEST_CHAIN`, the simulator by default. */
  const chainKind = process.env.MOONPROOF_TEST_CHAIN || "simulator";
  /** How long a test may take on a network, where every call is proven. */
  const networkTimeout = 10 * 60 * 1000;

  // One chain per kind in a process: the run's, and any a block picks
  // with `test.use({ chainKind })`.
  const chains = new Map();
  function chain(kind) {
    if (!chains.has(kind)) chains.set(kind, kind === "simulator" ? Promise.resolve(native.simulator()) : native.connect(kind));
    return chains.get(kind);
  }

  // Options `test.use` sets, scoped to the enclosing `describe`: blocks
  // register synchronously, so a stack mirrors their nesting.
  const scopes = [{}];
  const current = () => scopes[scopes.length - 1];

  // Accounts resolve only when a test asks for one: on a network, only the
  // signing wallet and names mapped to it exist.
  function fixtures(chain) {
    const account = (name) => chain.account(name);
    const named = Object.fromEntries(
      ["alice", "bob", "carol", "dave", "eve"].map((name) => [name, { get: () => account(name), enumerable: true }]),
    );
    return Object.defineProperties(
      { chain, account, deploy: (contract, options) => chain.deploy(contract, options) },
      named,
    );
  }

  function wrap(register) {
    return (name, body, timeout) => {
      const kind = current().chainKind ?? chainKind;
      return register(
        name,
        async () => {
          const c = await chain(kind);
          const saved = c.kind === "simulator" ? await c.snapshot() : undefined;
          try {
            await body(fixtures(c));
          } finally {
            if (saved !== undefined) await c.revert(saved);
            // Counts are per process and cumulative, so the last write
            // holds them all; worker processes may end without an exit
            // event.
            if (process.env.MOONPROOF_COVERAGE_DIR) native.writeCoverage();
          }
        },
        timeout ?? current().timeout ?? (kind === "simulator" ? undefined : networkTimeout),
      );
    };
  }

  function scoped(register) {
    return (name, body) =>
      register(name, () => {
        scopes.push({ ...current() });
        try {
          return body();
        } finally {
          scopes.pop();
        }
      });
  }
  const describe = Object.assign(scoped(runner.describe), {
    only: scoped(runner.describe.only),
    skip: scoped(runner.describe.skip),
  });

  const test = Object.assign(wrap(runner.test), {
    only: wrap(runner.test.only),
    skip: wrap(runner.test.skip),
    describe,
    /** Options for the tests below in this block: `chainKind`, `timeout`. */
    use: (options) => Object.assign(current(), options),
  });


  function revertMatches(error, reason) {
    if (reason === undefined) return true;
    const text = typeof error?.reason === "string" ? error.reason : String(error?.message ?? error);
    return reason instanceof RegExp ? reason.test(text) : text.includes(reason);
  }

  runner.expect.extend({
    /** The call was rejected; with `reason`, its assertion message contains the string or matches the RegExp. */
    async toRevert(received, reason) {
      let error;
      try {
        await received;
      } catch (thrown) {
        error = thrown ?? new Error("rejected");
      }
      const pass = error !== undefined && revertMatches(error, reason);
      const wanted = reason === undefined ? "to revert" : `to revert with ${reason}`;
      return {
        pass,
        message: () =>
          error === undefined ? `expected the call ${wanted}, but it succeeded` : `expected the call ${wanted}: ${error.message}`,
      };
    },
    /** The call moved `who`'s balance of `token` (NIGHT by default) by `delta`. */
    async toChangeBalance(received, who, delta, token) {
      const receipt = await received;
      const actual = receipt.balanceChange(who, token);
      return {
        pass: actual === BigInt(delta),
        message: () => `expected a balance change of ${delta}, it changed by ${actual}`,
      };
    },
    /** The call emitted an event of that kind (`"UnshieldedMint"`) or tag. */
    async toEmit(received, event) {
      const receipt = await received;
      return {
        pass: receipt.emitted(event),
        message: () => `expected the call to emit ${event}; it emitted ${receipt.events.map((e) => e.kind ?? e.tag).join(", ") || "none"}`,
      };
    },
    /** `secret` shows in the contract's public state, or in what a receipt's call put on chain. */
    async toExpose(received, secret) {
      const target = await received;
      const pass = target instanceof native.Contract ? await target.exposes(secret) : target.exposes(secret);
      return { pass, message: () => (pass ? "expected the secret to stay off chain, but it is there" : "expected the secret on chain") };
    },
  });

  const { beforeAll, afterAll, beforeEach, afterEach, expect } = runner;
  return { test, expect, describe, beforeAll, afterAll, beforeEach, afterEach, NIGHT: native.NIGHT, chainKind, networkTimeout };
}
