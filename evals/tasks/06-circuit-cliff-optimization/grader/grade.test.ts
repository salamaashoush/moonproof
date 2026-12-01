import { expect, test } from "bun:test";
import { load, simulator } from "../../../../packages/node/index.js";

const outDir = process.env.EVAL_CONTRACT_DIR!;

function bytes32(byte: number): Uint8Array {
  const b = new Uint8Array(32);
  b[0] = byte;
  return b;
}

test("optimized fingerprint registers unique commitments without leaking preimage", async () => {
  const preimage = bytes32(0x77);
  const chain = simulator();
  const c = await chain.deploy(load(outDir), {
    witnesses: {
      secretPreimage: () => ({ observed: preimage, next: undefined }),
    },
  });

  const fp = await c.registerFingerprint();
  expect(fp).toBeInstanceOf(Uint8Array);
  expect(fp.length).toBe(32);
  expect(Buffer.from(fp).equals(Buffer.from(preimage))).toBe(false);
  const stored: Uint8Array[] = await c.ledger.fingerprints();
  expect(stored.some((x) => Buffer.from(x).equals(Buffer.from(fp)))).toBe(true);
  await expect(c.registerFingerprint()).rejects.toThrow();
});
