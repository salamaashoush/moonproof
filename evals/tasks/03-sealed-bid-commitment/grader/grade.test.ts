import { expect, test } from "bun:test";
import { load, simulator } from "../../../../packages/node/index.js";

const outDir = process.env.EVAL_CONTRACT_DIR!;

function bytes32(byte: number): Uint8Array {
  const b = new Uint8Array(32);
  b[0] = byte;
  return b;
}

test("sealed-bid auction commits with private witness salt and verifies reveal", async () => {
  const bidder = bytes32(0x11);
  const salt = bytes32(0xab);
  const wrongSalt = bytes32(0xcd);
  const bid = 500n;

  const chain = simulator();
  const c = await chain.deploy(load(outDir), {
    witnesses: {
      secretBid: () => ({ observed: bid, next: undefined }),
      bidSalt: () => ({ observed: salt, next: undefined }),
    },
  });

  await c.placeBid(bidder);
  expect(await c.verifyBid(bidder, bid, salt)).toBe(true);
  expect(await c.verifyBid(bidder, bid, wrongSalt)).toBe(false);
  expect(await c.verifyBid(bidder, 501n, salt)).toBe(false);
  await expect(c.placeBid(bidder)).rejects.toThrow();
});
