import { expect, test } from "bun:test";
import { load, simulator } from "../../../../packages/node/index.js";

const outDir = process.env.EVAL_CONTRACT_DIR!;

function bytes32(byte: number): Uint8Array {
  const b = new Uint8Array(32);
  b[0] = byte;
  return b;
}

test("escrow accumulates deposits, withdraws accurately, and reverts on overdraft", async () => {
  const alice = bytes32(0x01);
  const chain = simulator();
  const c = await chain.deploy(load(outDir));

  expect(Number(await c.deposit(alice, 100))).toBe(100);
  expect(Number(await c.deposit(alice, 50))).toBe(150);

  expect(Number(await c.withdraw(alice, 40))).toBe(110);

  await expect(c.withdraw(alice, 200)).rejects.toThrow();
  expect(Number(await c.withdraw(alice, 110))).toBe(0);
});
