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
import { simulator, connect, NIGHT, Contract } from "moonproof";

function chainFor(kind) {
  return kind === "simulator" ? simulator() : connect(kind);
}

// The address a receipt's balance changes name `who` by.
async function holderAddress(who) {
  if (who instanceof Contract) return who.address();
  if (who && typeof who.userAddress === "string") return who.userAddress;
  throw new TypeError("a balance belongs to an account or a deployed contract");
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

// The bytes a secret is stored and sent as: a Uint8Array as is, a string
// as UTF-8, an integer little-endian. Trailing zero bytes are dropped, as
// the ledger drops them from every value it stores.
function secretBytes(secret) {
  let bytes;
  if (secret instanceof Uint8Array) bytes = secret;
  else if (typeof secret === "string") bytes = new TextEncoder().encode(secret);
  else if (typeof secret === "bigint" || typeof secret === "number") {
    let n = BigInt(secret);
    if (n < 0n) throw new TypeError("a secret integer is not negative");
    const out = [];
    while (n > 0n) {
      out.push(Number(n & 0xffn));
      n >>= 8n;
    }
    bytes = Uint8Array.from(out);
  } else throw new TypeError("a secret is a Uint8Array, a string or an integer");
  let end = bytes.length;
  while (end > 0 && bytes[end - 1] === 0) end--;
  if (end < 4) throw new TypeError("a secret shorter than 4 significant bytes would match by chance");
  return bytes.subarray(0, end);
}

function contains(haystack, needle) {
  outer: for (let i = 0; i + needle.length <= haystack.length; i++) {
    for (let j = 0; j < needle.length; j++) {
      if (haystack[i + j] !== needle[j]) continue outer;
    }
    return true;
  }
  return false;
}

export const expect = baseExpect.extend({
  /**
   * `expect(contract).not.toExpose(secret)`: the contract's public state
   * holds no trace of `secret`; on a receipt (`contract.tx.<circuit>()`),
   * nothing the call puts on chain does.
   */
  async toExpose(received, secret) {
    const target = await received;
    let data;
    let where;
    if (target instanceof Contract) {
      data = await target.publicState();
      where = "the contract's public state";
    } else if (target && target.publicData instanceof Uint8Array) {
      data = target.publicData;
      where = "what the call puts on chain";
    } else {
      throw new TypeError("toExpose takes a deployed contract or a receipt from `contract.tx.<circuit>()`");
    }
    const pass = contains(data, secretBytes(secret));
    return {
      pass,
      message: () =>
        this.isNot ? `expected the secret to stay out of ${where}, but it is there` : `expected ${where} to hold the secret`,
    };
  },

  /**
   * `await expect(contract.tx.someCircuit()).toChangeBalance(who, delta, token?)`:
   * the call moved `who`'s balance of `token` (NIGHT by default) by `delta`.
   */
  async toChangeBalance(received, who, delta, token = NIGHT) {
    const receipt = await receiptOf(received);
    const holder = { kind: who instanceof Contract ? "contract" : "user", address: await holderAddress(who) };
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

export { NIGHT };
export { describe, mergeTests, mergeExpects };
export default test;
