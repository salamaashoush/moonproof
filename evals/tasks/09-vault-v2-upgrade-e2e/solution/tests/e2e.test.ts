import { expect, test } from "bun:test";
import { load, simulator } from "moonproof";

function b32(tag: number): Uint8Array {
  const out = new Uint8Array(32);
  out.fill(tag);
  return out;
}

test("Vault V2 full lifecycle and pause/privacy invariants", async () => {
  const adminKey = b32(0x11);
  const attackerKey = b32(0x99);
  const aliceSecret = b32(0xaa);
  const aliceSalt = b32(0xbb);
  const wrongSalt = b32(0xcc);
  const dep1 = b32(0x01);
  const dep2 = b32(0x02);

  let curAdmin = adminKey;
  let curOwner = aliceSecret;
  let curSalt = aliceSalt;

  const chain = simulator();
  const vault = await chain.deploy(load("contracts/vault.compact"), {
    witnesses: {
      adminSecret: () => ({ observed: curAdmin, next: undefined }),
      ownerSecret: () => ({ observed: curOwner, next: undefined }),
      ownerSalt: () => ({ observed: curSalt, next: undefined }),
    },
  });

  const commit = await vault.initializeAdmin();
  expect(Buffer.from(commit).equals(Buffer.from(adminKey))).toBe(false);
  expect(await vault.ledger.adminInitialized()).toBe(true);
  await expect(vault.initializeAdmin()).rejects.toThrow();

  // Unauthorized pause must revert
  curAdmin = attackerKey;
  await expect(vault.setPaused(true)).rejects.toThrow();

  // Deposit while active
  curOwner = aliceSecret;
  curSalt = aliceSalt;
  await expect(vault.deposit(dep1, 0)).rejects.toThrow();
  await vault.deposit(dep1, 2500);
  expect(await vault.ledger.depositCount()).toBe(1n);
  await expect(vault.deposit(dep1, 100)).rejects.toThrow();

  // Pause blocks both deposit and withdraw
  curAdmin = adminKey;
  await vault.setPaused(true);
  expect(await vault.ledger.paused()).toBe(true);
  await expect(vault.deposit(dep2, 500)).rejects.toThrow();
  await expect(vault.withdraw(dep1)).rejects.toThrow();

  // Unpause restores withdraw
  await vault.setPaused(false);
  expect(await vault.ledger.paused()).toBe(false);

  // Wrong owner or wrong salt must revert
  curSalt = wrongSalt;
  await expect(vault.withdraw(dep1)).rejects.toThrow();
  curOwner = attackerKey;
  curSalt = aliceSalt;
  await expect(vault.withdraw(dep1)).rejects.toThrow();

  // Valid withdrawal succeeds and prevents double withdrawal
  curOwner = aliceSecret;
  curSalt = aliceSalt;
  const amount = await vault.withdraw(dep1);
  expect(Number(amount)).toBe(2500);
  expect(await vault.ledger.withdrawalCount()).toBe(1n);
  await expect(vault.withdraw(dep1)).rejects.toThrow();
});
