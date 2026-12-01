import { expect, test } from "bun:test";
import { load, simulator } from "../../../../packages/node/index.js";

const outDir = process.env.EVAL_CONTRACT_DIR!;

test("bounded counter increment, decrement, underflow revert, and reset", async () => {
  const chain = simulator();
  const c = await chain.deploy(load(outDir));
  expect(await c.ledger.round()).toBe(0n);

  await c.increment(5);
  expect(await c.ledger.round()).toBe(5n);

  await c.decrement(2);
  expect(await c.ledger.round()).toBe(3n);

  await expect(c.decrement(4)).rejects.toThrow();
  expect(await c.ledger.round()).toBe(3n);

  await c.reset();
  expect(await c.ledger.round()).toBe(0n);
});
