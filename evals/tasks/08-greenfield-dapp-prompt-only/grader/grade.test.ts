import { expect, test } from "bun:test";
import { load, simulator } from "../../../../packages/node/index.js";

const contractDirs = JSON.parse(process.env.EVAL_CONTRACT_DIRS!) as Record<string, string>;

function bytes32(seed: number): Uint8Array {
  const b = new Uint8Array(32);
  b[0] = seed;
  b[15] = (seed * 7) & 0xff;
  b[31] = seed ^ 0xa5;
  return b;
}

test("hidden adversarial A-to-Z grader for prompt-only Private Grants DAO contracts", async () => {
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

  let currentAdmin = adminSecret;
  let currentVoter = voterA;
  let currentRecipient = recipientSecret;
  let currentSalt = recipientSalt;

  const chain = simulator();
  const registry = await chain.deploy(load(contractDirs.registry!), {
    witnesses: {
      adminSecret: () => ({ observed: currentAdmin, next: undefined }),
    },
  });
  const treasury = await chain.deploy(load(contractDirs.treasury!), {
    witnesses: {
      voterSecret: () => ({ observed: currentVoter, next: undefined }),
      recipientSecret: () => ({ observed: currentRecipient, next: undefined }),
      recipientSalt: () => ({ observed: currentSalt, next: undefined }),
    },
  });

  // 1. Registry: admin init (secret never leaked!), auth, membership, duplicate & revocation guards
  const adminCommit: Uint8Array = await registry.initializeAdmin();
  expect(adminCommit).toBeInstanceOf(Uint8Array);
  expect(adminCommit.length).toBe(32);
  expect(Buffer.from(adminCommit).equals(Buffer.from(adminSecret))).toBe(false);
  await expect(registry.initializeAdmin()).rejects.toThrow();

  await registry.registerMember(alice);
  await registry.registerMember(bob);
  await expect(registry.registerMember(alice)).rejects.toThrow();

  currentAdmin = attackerSecret;
  await expect(registry.registerMember(bytes32(0xb3))).rejects.toThrow();
  await expect(registry.revokeMember(bob)).rejects.toThrow();

  currentAdmin = adminSecret;
  expect(Boolean(await registry.isActiveMember(alice))).toBe(true);
  expect(Boolean(await registry.isActiveMember(bob))).toBe(true);
  expect(Boolean(await registry.isActiveMember(bytes32(0xb9)))).toBe(false);

  await registry.revokeMember(bob);
  expect(Boolean(await registry.isActiveMember(bob))).toBe(false);
  await expect(registry.revokeMember(bob)).rejects.toThrow();
  expect(await registry.ledger.memberCount()).toBe(2n);

  // 2. Treasury: sealed proposal + anonymous voting + double-vote guard
  await expect(treasury.submitProposal(proposal, 0)).rejects.toThrow();
  await treasury.submitProposal(proposal, 7500);
  await expect(treasury.submitProposal(proposal, 100)).rejects.toThrow();

  currentVoter = voterA;
  await treasury.castVote(proposal, true);
  await expect(treasury.castVote(proposal, true)).rejects.toThrow();

  currentVoter = voterB;
  await treasury.castVote(proposal, true);

  currentVoter = voterC;
  await treasury.castVote(proposal, false);

  // 3. Quorum + private recipient preimage verification + single disbursement
  await expect(treasury.claimGrant(proposal, 3)).rejects.toThrow();

  currentRecipient = attackerSecret;
  await expect(treasury.claimGrant(proposal, 2)).rejects.toThrow();

  currentRecipient = recipientSecret;
  currentSalt = wrongSalt;
  await expect(treasury.claimGrant(proposal, 2)).rejects.toThrow();

  currentSalt = recipientSalt;
  const amount = Number(await treasury.claimGrant(proposal, 2));
  expect(amount).toBe(7500);
  await expect(treasury.claimGrant(proposal, 2)).rejects.toThrow();

  // 4. On-chain privacy verification: raw secrets never stored in nullifiers
  const nullifiers: Uint8Array[] = await treasury.ledger.voteNullifiers();
  expect(nullifiers.length).toBe(3);
  for (const secret of [voterA, voterB, voterC, adminSecret, recipientSecret]) {
    expect(nullifiers.some((n) => Buffer.from(n).equals(Buffer.from(secret)))).toBe(false);
  }
  expect(await treasury.ledger.disbursedCount()).toBe(1n);
});
