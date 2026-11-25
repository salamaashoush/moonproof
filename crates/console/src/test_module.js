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
  throw new Error(
    `chain "${kind}" is not available to tests: they run on the in-process simulator ("simulator")`,
  );
}

export const test = baseTest.extend({
  // Which chain the tests run on, set with `test.use({ chainKind })` or a
  // project's `use` block.
  chainKind: ["simulator", { option: true, scope: "worker" }],

  chain: [
    async ({ chainKind }, use) => {
      await use(chainFor(chainKind));
    },
    { scope: "worker" },
  ],

  // Every test starts from the chain as the worker left it and leaves it
  // that way: the chain is shared by the worker's tests, never their state.
  _isolateChain: [
    async ({ chain }, use) => {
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

  deploy: async ({ chain, alice }, use) => {
    await use((contract, options = {}) => chain.deploy(contract, { ...options, as: options.as ?? alice }));
  },
});

function describeRevert(reason) {
  return reason === undefined ? "to revert" : `to revert with "${reason}"`;
}

export const expect = baseExpect.extend({
  /**
   * `await expect(contract.someCircuit()).toRevert(reason?)`: the call was
   * rejected, and its message contains `reason` when one is given.
   */
  async toRevert(received, reason) {
    let error;
    try {
      await received;
    } catch (thrown) {
      error = thrown;
    }
    const message = error === undefined ? undefined : String(error?.message ?? error);
    const pass = error !== undefined && (reason === undefined || message.includes(reason));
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

export { describe, mergeTests, mergeExpects };
export default test;
