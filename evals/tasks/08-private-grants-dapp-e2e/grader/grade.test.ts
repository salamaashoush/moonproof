import { expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";

const workspace = process.env.EVAL_WORKSPACE!;
const contractDirs = JSON.parse(process.env.EVAL_CONTRACT_DIRS!) as Record<string, string>;

function bytes32(seed: number): Uint8Array {
  const b = new Uint8Array(32);
  b[0] = seed;
  b[15] = (seed * 7) & 0xff;
  b[31] = seed ^ 0xa5;
  return b;
}

test("manifest declares both contracts with depends_on and medium audit gate", () => {
  const toml = readFileSync(join(workspace, "moonproof.toml"), "utf8");
  expect(toml).toContain("[contracts.registry]");
  expect(toml).toContain("[contracts.treasury]");
  expect(toml).toMatch(/depends_on\s*=\s*\[\s*"registry"\s*\]/);
  expect(toml).toMatch(/fail_on\s*=\s*"medium"/);
});

test("hidden adversarial A-to-Z dApp lifecycle via PrivateGrantsDApp client", async () => {
  const mod = await import(join(workspace, "src/client.ts"));
  const PrivateGrantsDApp = mod.PrivateGrantsDApp;
  expect(typeof PrivateGrantsDApp?.deploy).toBe("function");

  const adminSecret = bytes32(0xa1);
  const attackerSecret = bytes32(0xa2);
  const alice = bytes32(0xb1);
  const bob = bytes32(0xb2);
  const proposal = bytes32(0xc1);
  const voterA = bytes32(0xd1);
  const voterB = bytes32(0xd2);
  const voterC = bytes32(0xd3);
  const recipientSecret = bytes32(0xe1);
  const recipientSalt = bytes32(0xe2);
  const wrongSalt = bytes32(0xe3);

  const dapp = await PrivateGrantsDApp.deploy({
    registryPath: contractDirs.registry!,
    treasuryPath: contractDirs.treasury!,
    adminSecret,
  });

  // 1. Registry: auth, membership, duplicate guard, revocation
  await dapp.registerMember(alice, adminSecret);
  await dapp.registerMember(bob, adminSecret);
  await expect(dapp.registerMember(alice, adminSecret)).rejects.toThrow();
  await expect(dapp.registerMember(bytes32(0xb3), attackerSecret)).rejects.toThrow();

  expect(await dapp.isActiveMember(alice)).toBe(true);
  expect(await dapp.isActiveMember(bob)).toBe(true);
  expect(await dapp.isActiveMember(bytes32(0xb9))).toBe(false);

  await expect(dapp.revokeMember(bob, attackerSecret)).rejects.toThrow();
  await dapp.revokeMember(bob, adminSecret);
  expect(await dapp.isActiveMember(bob)).toBe(false);
  await expect(dapp.revokeMember(bob, adminSecret)).rejects.toThrow();

  // 2. Treasury: sealed proposal + anonymous voting + double-vote guard
  await expect(dapp.submitProposal(proposal, 0, recipientSecret, recipientSalt)).rejects.toThrow();
  await dapp.submitProposal(proposal, 7500, recipientSecret, recipientSalt);
  await expect(dapp.submitProposal(proposal, 100, recipientSecret, recipientSalt)).rejects.toThrow();

  await dapp.castVote(proposal, true, voterA);
  await dapp.castVote(proposal, true, voterB);
  await dapp.castVote(proposal, false, voterC);
  await expect(dapp.castVote(proposal, true, voterA)).rejects.toThrow();

  // 3. Quorum + private recipient preimage verification + single disbursement
  await expect(dapp.claimGrant(proposal, 3, recipientSecret, recipientSalt)).rejects.toThrow();
  await expect(dapp.claimGrant(proposal, 2, attackerSecret, recipientSalt)).rejects.toThrow();
  await expect(dapp.claimGrant(proposal, 2, recipientSecret, wrongSalt)).rejects.toThrow();

  const amount = await dapp.claimGrant(proposal, 2, recipientSecret, recipientSalt);
  expect(amount).toBe(7500);
  await expect(dapp.claimGrant(proposal, 2, recipientSecret, recipientSalt)).rejects.toThrow();

  // 4. Ledger state & privacy verification: raw voter secrets never stored in nullifiers
  const stats = await dapp.stats();
  expect(stats.memberCount).toBe(2n);
  expect(stats.disbursedCount).toBe(1n);
  expect(stats.voteNullifiers.length).toBe(3);
  for (const secret of [voterA, voterB, voterC, adminSecret, recipientSecret]) {
    expect(stats.voteNullifiers.some((n: Uint8Array) => Buffer.from(n).equals(Buffer.from(secret)))).toBe(false);
  }
});
