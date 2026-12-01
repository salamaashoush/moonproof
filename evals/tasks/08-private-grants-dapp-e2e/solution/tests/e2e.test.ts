import { expect, test } from "bun:test";
import { join } from "node:path";
import { PrivateGrantsDApp } from "../src/client.ts";

function b32(fill: number): Uint8Array {
  const out = new Uint8Array(32);
  out[0] = fill;
  out[31] = fill ^ 0x5a;
  return out;
}

test("PrivateGrantsDApp full A-to-Z lifecycle", async () => {
  const root = join(import.meta.dir, "..");
  const adminSecret = b32(0x01);
  const wrongAdmin = b32(0x02);
  const member1 = b32(0x11);
  const member2 = b32(0x22);
  const proposal = b32(0x33);
  const voter1 = b32(0x41);
  const voter2 = b32(0x42);
  const recipientSecret = b32(0x77);
  const recipientSalt = b32(0x88);

  const dapp = await PrivateGrantsDApp.deploy({
    registryPath: join(root, "contracts/registry.compact"),
    treasuryPath: join(root, "contracts/treasury.compact"),
    adminSecret,
  });

  await dapp.registerMember(member1, adminSecret);
  await dapp.registerMember(member2, adminSecret);
  await expect(dapp.registerMember(b32(0x23), wrongAdmin)).rejects.toThrow();
  expect(await dapp.isActiveMember(member1)).toBe(true);

  await dapp.revokeMember(member2, adminSecret);
  expect(await dapp.isActiveMember(member2)).toBe(false);

  await dapp.submitProposal(proposal, 5000, recipientSecret, recipientSalt);
  await dapp.castVote(proposal, true, voter1);
  await expect(dapp.castVote(proposal, true, voter1)).rejects.toThrow();
  await dapp.castVote(proposal, true, voter2);

  await expect(dapp.claimGrant(proposal, 3, recipientSecret, recipientSalt)).rejects.toThrow();
  await expect(dapp.claimGrant(proposal, 2, b32(0x99), recipientSalt)).rejects.toThrow();

  const payout = await dapp.claimGrant(proposal, 2, recipientSecret, recipientSalt);
  expect(payout).toBe(5000);
  await expect(dapp.claimGrant(proposal, 2, recipientSecret, recipientSalt)).rejects.toThrow();

  const stats = await dapp.stats();
  expect(stats.memberCount).toBe(2n);
  expect(stats.disbursedCount).toBe(1n);
  expect(stats.voteNullifiers.length).toBe(2);
});
