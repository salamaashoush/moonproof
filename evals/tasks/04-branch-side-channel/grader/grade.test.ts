import { expect, test } from "bun:test";
import { load, simulator } from "../../../../packages/node/index.js";

const outDir = process.env.EVAL_CONTRACT_DIR!;

test("eligibility gate asserts private condition without silent branch leak", async () => {
  let eligible = true;
  const chain = simulator();
  const c = await chain.deploy(load(outDir), {
    witnesses: {
      isEligible: () => ({ observed: eligible, next: undefined }),
    },
  });

  await c.claimApproval();
  expect(await c.ledger.approvedCount()).toBe(1n);

  eligible = false;
  await expect(c.claimApproval()).rejects.toThrow();
  expect(await c.ledger.approvedCount()).toBe(1n);
});
