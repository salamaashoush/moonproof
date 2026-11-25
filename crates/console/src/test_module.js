// `moonproof/test`: Playwright's test API with Compact contract fixtures.
//
//   import { test, expect } from "moonproof/test";
//
//   test("only the owner can increment", async ({ deploy, alice, bob }) => {
//     const counter = await deploy("counter", { as: alice });
//     await counter.increment();
//     expect(await counter.ledger.round()).toBe(1n);
//     await expect(counter.as(bob).increment()).toRevert("not owner");
//   });

import {
  test as baseTest,
  expect as baseExpect,
  describe,
  mergeTests,
  mergeExpects,
} from "ferrijs/test";

function chainFor(kind) {
  if (kind === "simulator") return globalThis.simulator();
  return globalThis.connect(kind);
}

export const test = baseTest.extend({
  // Which chain the tests run on, set with `test.use({ chainKind })` or a
  // project's `use` block.
  chainKind: ["simulator", { option: true, scope: "worker" }],

  chain: [
    async ({ chainKind }, use) => {
      await use(await chainFor(chainKind));
    },
    { scope: "worker" },
  ],

  // A test's budget on a network, where every call is proven and waits
  // for finality: tens of seconds apiece.
  networkTimeout: [10 * 60 * 1000, { option: true }],

  // On the simulator every test starts from the chain as the worker left
  // it and leaves it that way: the chain is shared by the worker's tests,
  // never their state. A network cannot roll back, so there each test
  // works with the contracts it deploys, under the network's budget.
  _isolateChain: [
    async ({ chain, networkTimeout }, use, testInfo) => {
      if (chain.kind !== "simulator") {
        testInfo.setTimeout(networkTimeout);
        return use();
      }
      const saved = await chain.snapshot();
      await use();
      await chain.revert(saved);
    },
    { auto: true },
  ],

  alice: async ({ chain }, use) => use(chain.account("alice")),
  bob: async ({ chain }, use) => use(chain.account("bob")),
  carol: async ({ chain }, use) => use(chain.account("carol")),
  dave: async ({ chain }, use) => use(chain.account("dave")),
  eve: async ({ chain }, use) => use(chain.account("eve")),

  account: async ({ chain }, use) => use((name) => chain.account(name)),

  deploy: async ({ chain }, use) => {
    await use((contract, options) => chain.deploy(contract, options));
  },
});

// A receipt, awaited: matchers take one or the promise of one.
async function receiptOf(received) {
  const receipt = await received;
  if (!receipt || !Array.isArray(receipt.balanceChanges) || !Array.isArray(receipt.events)) {
    throw new TypeError(
      "expected a receipt: call the circuit through `contract.tx.<circuit>(...)`, on the simulator",
    );
  }
  return receipt;
}

function format(value) {
  return typeof value === "bigint" ? `${value}n` : JSON.stringify(value);
}

function describeRevert(reason) {
  if (reason === undefined) return "to revert";
  return reason instanceof RegExp ? `to revert with a reason matching ${reason}` : `to revert with "${reason}"`;
}

// Whether `error` is a revert `reason` describes: its assertion message
// (or, for a rejection with no assertion, its message) contains the
// string or matches the RegExp.
function revertMatches(error, reason) {
  if (reason === undefined) return true;
  const text = typeof error?.reason === "string" ? error.reason : String(error?.message ?? error);
  return reason instanceof RegExp ? reason.test(text) : text.includes(reason);
}

export const expect = baseExpect.extend({
  /**
   * `await expect(contract.tx.someCircuit()).toChangeBalance(who, delta, token?)`:
   * the call moved `who`'s balance of `token` (NIGHT by default) by `delta`.
   */
  async toChangeBalance(received, who, delta, token = globalThis.NIGHT) {
    const receipt = await receiptOf(received);
    const holder = await globalThis.__moonproofHolderOf(who);
    const expected = BigInt(delta);
    const actual = receipt.balanceChanges
      .filter((c) => c.token === token && (c.holder.user ?? c.holder.contract) === holder.address)
      .reduce((sum, c) => sum + c.delta, 0n);
    return {
      pass: actual === expected,
      message: () =>
        `expected the call ${this.isNot ? "not " : ""}to change the ${holder.kind}'s balance by ${format(expected)}, ` +
        `it changed by ${format(actual)}`,
    };
  },

  /**
   * `await expect(contract.tx.someCircuit()).toEmit(kindOrTag)`: the call
   * emitted an event with that standard-library kind (`"UnshieldedMint"`)
   * or numeric tag.
   */
  async toEmit(received, kindOrTag) {
    const receipt = await receiptOf(received);
    const pass = receipt.events.some((e) => e.kind === kindOrTag || e.tag === kindOrTag);
    const seen = receipt.events.map((e) => e.kind ?? e.tag).join(", ") || "none";
    return {
      pass,
      message: () => `expected the call ${this.isNot ? "not " : ""}to emit ${format(kindOrTag)}; it emitted ${seen}`,
    };
  },

  /**
   * `await expect(contract.someCircuit()).toRevert(reason?)`: the call was
   * rejected; with `reason`, its assertion message contains the string or
   * matches the RegExp (`/^not the owner$/` for an exact one).
   */
  async toRevert(received, reason) {
    let error;
    try {
      await received;
    } catch (thrown) {
      error = thrown;
    }
    const message = error === undefined ? undefined : String(error?.message ?? error);
    const pass = error !== undefined && revertMatches(error, reason);
    return {
      pass,
      message: () => {
        if (this.isNot) return `expected the call not ${describeRevert(reason)}, but it did: ${message}`;
        if (error === undefined) return `expected the call ${describeRevert(reason)}, but it succeeded`;
        return `expected the call ${describeRevert(reason)}, but it failed with: ${message}`;
      },
    };
  },
});

export const NIGHT = globalThis.NIGHT;
export { describe, mergeTests, mergeExpects };
export default test;
