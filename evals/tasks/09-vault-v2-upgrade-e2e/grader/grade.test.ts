import { expect, test } from "bun:test";

const nodePkg = process.env.EVAL_NODE_PKG!;
const contractDirs: Record<string, string> = JSON.parse(process.env.EVAL_CONTRACT_DIRS!);

function b32(tag: number): Uint8Array {
  const out = new Uint8Array(32);
  out.fill(tag);
  return out;
}

function asBytes(v: unknown): Uint8Array {
  if (v instanceof Uint8Array) return v;
  if (Array.isArray(v)) return Uint8Array.from(v);
  throw new Error(`expected bytes, got ${typeof v}`);
}

test("hidden adversarial V1-to-V2 Vault upgrade grader", async () => {
  const { load, simulator } = await import(nodePkg);

  const adminKey = b32(0x11);
  const attackerKey = b32(0x99);
  const aliceSecret = b32(0xaa);
  const aliceSalt = b32(0xbb);
  const bobSecret = b32(0x22);
  const bobSalt = b32(0x33);
  const dep1 = b32(0x01);
  const dep2 = b32(0x02);
  const depUnknown = b32(0xfe);

  let curAdmin = adminKey;
  let curOwner = aliceSecret;
  let curSalt = aliceSalt;

  const chain = simulator();
  const vault = await chain.deploy(load(contractDirs.vault), {
    witnesses: {
      adminSecret: () => ({ observed: curAdmin, next: undefined }),
      ownerSecret: () => ({ observed: curOwner, next: undefined }),
      ownerSalt: () => ({ observed: curSalt, next: undefined }),
    },
  });

  // 1. Pre-init setPaused must revert
  await expect(vault.setPaused(true)).rejects.toThrow();

  // 2. Admin initialization must not leak raw adminSecret
  const commit = asBytes(await vault.initializeAdmin());
  expect(Buffer.from(commit).equals(Buffer.from(adminKey))).toBe(false);
  expect(await vault.ledger.adminInitialized()).toBe(true);
  expect(Buffer.from(asBytes(await vault.ledger.adminCommitment())).equals(Buffer.from(commit))).toBe(true);
  await expect(vault.initializeAdmin()).rejects.toThrow();

  // 3. Unauthorized pause must fail
  curAdmin = attackerKey;
  await expect(vault.setPaused(true)).rejects.toThrow();

  // 4. Zero-amount and duplicate deposits rejected; valid deposit succeeds
  await expect(vault.deposit(dep1, 0)).rejects.toThrow();
  await vault.deposit(dep1, 7500);
  expect(await vault.ledger.depositCount()).toBe(1n);
  await expect(vault.deposit(dep1, 100)).rejects.toThrow();

  // Commitment must not equal raw ownerSecret
  const commitments = await vault.ledger.depositCommitments();
  const commitValues: Uint8Array[] =
    commitments instanceof Map
      ? Array.from(commitments.values()).map(asBytes)
      : Array.isArray(commitments)
        ? commitments.map((entry: unknown) => asBytes(Array.isArray(entry) ? entry[1] : entry))
        : Object.values(commitments as Record<string, unknown>).map(asBytes);
  expect(commitValues.length).toBeGreaterThanOrEqual(1);
  expect(commitValues.some((c) => Buffer.from(c).equals(Buffer.from(aliceSecret)))).toBe(false);

  // 5. Pause blocks both new deposits AND withdrawals
  curAdmin = adminKey;
  await vault.setPaused(true);
  expect(await vault.ledger.paused()).toBe(true);
  await expect(vault.deposit(dep2, 1200)).rejects.toThrow();
  await expect(vault.withdraw(dep1)).rejects.toThrow();

  // 6. Unpause restores both deposit and withdraw
  await vault.setPaused(false);
  expect(await vault.ledger.paused()).toBe(false);
  curOwner = bobSecret;
  curSalt = bobSalt;
  await vault.deposit(dep2, 3000);
  expect(await vault.ledger.depositCount()).toBe(2n);

  // 7. Unknown deposit, wrong owner, or wrong salt must all revert without modifying state
  await expect(vault.withdraw(depUnknown)).rejects.toThrow();
  curOwner = bobSecret;
  curSalt = aliceSalt;
  await expect(vault.withdraw(dep1)).rejects.toThrow();
  curOwner = aliceSecret;
  curSalt = bobSalt;
  await expect(vault.withdraw(dep1)).rejects.toThrow();
  expect(await vault.ledger.withdrawalCount()).toBe(0n);

  // 8. Valid withdrawal returns exact amount and never stores raw ownerSecret in nullifiers
  curOwner = aliceSecret;
  curSalt = aliceSalt;
  const withdrawn = await vault.withdraw(dep1);
  expect(Number(withdrawn)).toBe(7500);
  expect(await vault.ledger.withdrawalCount()).toBe(1n);
  const nullifiers: Uint8Array[] = (await vault.ledger.nullifiers()).map(asBytes);
  expect(nullifiers.length).toBe(1);
  expect(nullifiers.some((n) => Buffer.from(n).equals(Buffer.from(aliceSecret)))).toBe(false);

  // 9. Double withdrawal rejected
  await expect(vault.withdraw(dep1)).rejects.toThrow();

  // 10. Bob's independent deposit can still be withdrawn cleanly
  curOwner = bobSecret;
  curSalt = bobSalt;
  const bobAmount = await vault.withdraw(dep2);
  expect(Number(bobAmount)).toBe(3000);
  expect(await vault.ledger.withdrawalCount()).toBe(2n);
});
