import { expect, test } from "bun:test";
import { load, simulator } from "../../../../packages/node/index.js";

const outDir = process.env.EVAL_CONTRACT_DIR!;

function makeSecret(byte: number): Uint8Array {
  const b = new Uint8Array(32);
  b[0] = byte;
  return b;
}

test("private nullifier voting prevents double-voting without leaking raw secret", async () => {
  let currentSecret = makeSecret(0x42);
  const chain = simulator();
  const c = await chain.deploy(load(outDir), {
    witnesses: {
      voterSecret: () => ({ observed: currentSecret, next: undefined }),
    },
  });

  await c.castVote(true);
  expect(await c.ledger.yesVotes()).toBe(1n);
  expect(await c.ledger.noVotes()).toBe(0n);

  // Raw secret must NOT be stored in nullifiers
  const stored: Uint8Array[] = await c.ledger.nullifiers();
  expect(stored.length).toBe(1);
  expect(stored.some((n) => Buffer.from(n).equals(Buffer.from(currentSecret)))).toBe(false);

  // Same voter cannot vote twice
  await expect(c.castVote(false)).rejects.toThrow();

  // Different voter can vote no
  currentSecret = makeSecret(0x99);
  await c.castVote(false);
  expect(await c.ledger.noVotes()).toBe(1n);
});
