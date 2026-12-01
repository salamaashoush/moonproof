import { expect, test } from "bun:test";
import { load, simulator } from "../../../../packages/node/index.js";

const outDir = process.env.EVAL_CONTRACT_DIR!;

function bytes32(byte: number): Uint8Array {
  const b = new Uint8Array(32);
  b[0] = byte;
  return b;
}

test("migrated registry inserts unique keys and increments count", async () => {
  const k1 = bytes32(0x10);
  const k2 = bytes32(0x20);
  const chain = simulator();
  const c = await chain.deploy(load(outDir));

  await c.register(k1, 42n);
  expect(await c.ledger.count()).toBe(1n);
  const entries1 = await c.ledger.entries();
  expect(Object.keys(entries1).length).toBe(1);

  await expect(c.register(k1, 99n)).rejects.toThrow();

  await c.register(k2, 100n);
  expect(await c.ledger.count()).toBe(2n);
  const entries2 = await c.ledger.entries();
  expect(Object.keys(entries2).length).toBe(2);
});
