// `moonproof/test`: Playwright's test API with Compact contract fixtures.
//
//   import { test, expect } from "moonproof/test";
//
//   test("only the owner can increment", async ({ deploy, alice, bob }) => {
//     const counter = await deploy("counter", { as: alice });
//     await counter.increment();
//     expect(await counter.ledger.round()).toBe(1);
//     await expect(counter.as(bob).increment()).toRevert("not owner");
//   });

import {
  test as baseTest,
  expect as baseExpect,
  describe,
  mergeTests,
  mergeExpects,
} from "ferrijs/test";

const testing = globalThis.__moonproofTesting;

// The positional arguments of a circuit, as the executor takes them:
// nothing, the one value, or the list.
function circuitArgs(args) {
  if (args.length === 0) return null;
  if (args.length === 1) return args[0];
  return args;
}

/** A deployed contract, calling its circuits as one account. */
class Contract {
  #chain;
  #id;
  #info;
  #account;

  constructor(chain, id, info, account) {
    this.#chain = chain;
    this.#id = id;
    this.#info = info;
    this.#account = account;
    this.ledger = {};
    for (const field of info.fields) {
      this.ledger[field] = () => chain.read(id, field);
    }
    for (const circuit of info.circuits) {
      if (!(circuit in this)) {
        this[circuit] = (...args) => this.call(circuit, ...args);
      }
    }
  }

  /** The contract's name in the project. */
  get name() {
    return this.#info.name;
  }

  /** The account its circuits are called as. */
  get account() {
    return this.#account;
  }

  /** The same contract, called as `account`. */
  as(account) {
    return new Contract(this.#chain, this.#id, this.#info, account);
  }

  /** Call `circuit` with `args`; resolves to its return value. */
  call(circuit, ...args) {
    return this.#chain.call(this.#id, circuit, circuitArgs(args), this.#account.name);
  }

  /** Every ledger field, keyed by name. */
  state() {
    return this.#chain.ledger(this.#id);
  }

  /** The private state its witnesses last left. */
  privateState() {
    return this.#chain.privateState(this.#id);
  }

  /** The contract's address, hex-encoded. */
  address() {
    return this.#chain.address(this.#id);
  }
}

// A witness as a test writes it, `(privateState, ...args) => ({ observed,
// next })`, from the executor's `(privateState, args)`.
function spreadWitnesses(witnesses) {
  if (witnesses === undefined || witnesses === null) return undefined;
  const spread = {};
  for (const [name, witness] of Object.entries(witnesses)) {
    if (typeof witness !== "function") {
      throw new TypeError(`witness "${name}" must be a function, got ${typeof witness}`);
    }
    spread[name] = (privateState, args) => witness(privateState, ...args);
  }
  return spread;
}

function chainFor(kind) {
  if (kind === "simulator") return testing.simulator();
  throw new Error(
    `chain "${kind}" is not available to tests: they run on the in-process simulator ("simulator")`,
  );
}

export const test = baseTest.extend({
  // Which chain the tests run on, set with `test.use({ chain })` or a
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

  alice: async ({}, use) => use(testing.account("alice")),
  bob: async ({}, use) => use(testing.account("bob")),
  carol: async ({}, use) => use(testing.account("carol")),
  dave: async ({}, use) => use(testing.account("dave")),
  eve: async ({}, use) => use(testing.account("eve")),

  /** An account by any name; names the project declares use its keys. */
  account: async ({}, use) => use((name) => testing.account(name)),

  /** Deploy a project contract; `alice` deploys unless `as` says otherwise. */
  deploy: async ({ chain, alice }, use) => {
    await use(async (contract, options = {}) => {
      const deployer = options.as ?? alice;
      const info = testing.contract(contract);
      const id = await chain.deploy(
        contract,
        options.args ?? null,
        spreadWitnesses(options.witnesses),
        options.privateState ?? null,
        deployer.name,
      );
      return new Contract(chain, id, info, deployer);
    });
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
