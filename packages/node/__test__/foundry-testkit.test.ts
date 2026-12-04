import { readFileSync } from "node:fs";
import { join } from "node:path";

import { Artifact, NIGHT, load, simulator } from "../index.js";
import { bind } from "../test-core.mjs";
import {
  describe,
  expect,
  invariants,
  scopedWitness,
  test,
  withPrank,
  withSnapshot,
  withWitness,
} from "../test-bun.mjs";

const fixtures = join(import.meta.dir, "../../../crates/test-fixtures/contracts");
const zkirFixtures = join(import.meta.dir, "../../../crates/zkir-compiler/tests/fixtures");

const adderArtifact = () => load(join(fixtures, "adder"));
const adderCallerArtifact = () => load(join(fixtures, "adder_caller"));
const counterArtifact = () => load(join(fixtures, "counter"));
const registryArtifact = () => load(join(fixtures, "registry"));
const timelockArtifact = () => load(join(fixtures, "timelock"));
const tokenDepositArtifact = () => load(join(fixtures, "token_deposit"));
const shieldedVaultArtifact = () =>
  Artifact.fromBytes(
    "shielded_vault",
    new Uint8Array(readFileSync(join(zkirFixtures, "pact_shielded_vault.mpir"))),
  );

const localCount = (count: number) => ({ observed: count, next: count + 1 });
const nextNonce = (nonce: number) => ({ observed: nonce, next: nonce + 1 });

function dummyShieldedCoin(value: bigint) {
  return {
    nonce: new Uint8Array(32).fill(0x11),
    color: new Uint8Array(32).fill(0x22),
    value,
  };
}

function fieldBytesToBigInt(bytes: Uint8Array): bigint {
  let out = 0n;
  for (let i = bytes.length - 1; i >= 0; i -= 1) {
    out = (out << 8n) | BigInt(bytes[i]);
  }
  return out;
}

describe("Foundry-grade testkit NAPI bridge", () => {
  test("1. live zkirCheck verifies single and cross-contract calls", async () => {
    const chain = simulator();
    expect(chain.zkirCheckEnabled()).toBe(false);
    chain.setZkirCheck(true);
    expect(chain.zkirCheckEnabled()).toBe(true);

    const adder = await chain.deploy(adderArtifact());
    const caller = await chain.deploy(adderCallerArtifact(), { args: adder });

    const direct = await adder.tx.add(5);
    expect(direct.zkirReports.length).toBe(1);
    expect(direct.zkirReports[0].circuit).toBe("add");
    expect(direct.zkirReports[0].passed).toBe(true);
    expect(direct.zkirReports[0].k).toBeGreaterThan(0);
    expect(direct.zkirReports[0].instructionCount).toBeGreaterThan(0);
    await expect(direct).toPassZkirCheck();

    const cross = await caller.tx.add(7);
    expect(cross.calls.length).toBe(1);
    expect(cross.zkirReports.length).toBe(2);
    expect(cross.zkirReports.every((r) => r.passed && r.k > 0 && r.instructionCount > 0)).toBe(true);
    await expect(cross).toPassZkirCheck();

    const summary = await chain.profilerSummary();
    expect(summary.length).toBe(2);
    expect(summary.every((p) => (p.zkirInstructions ?? 0) > 0 && (p.halo2K ?? 0) > 0)).toBe(true);

    chain.setZkirCheck(false);
    expect(chain.zkirCheckEnabled()).toBe(false);
    const unchecked = await adder.tx.add(1);
    expect(unchecked.zkirReports.length).toBe(0);
    await expect(unchecked).not.toPassZkirCheck();
  });

  test("2. layered dynamic witnesses, withWitness, scopedWitness, and witnessCalls", async () => {
    const chain = simulator();
    const reg = await chain.deploy(registryArtifact(), {
      privateState: 10,
      witnesses: { localCount },
    });

    // Fallback to JS callback is logged in witnessCalls.
    expect(await reg.incrementBy(2)).toBe(10n);
    expect(await reg.privateState()).toBe(11);
    const initialCalls = await reg.witnessCalls();
    expect(initialCalls.length).toBe(1);
    expect(initialCalls[0].name).toBe("localCount");
    expect(initialCalls[0].observed).toBe(10n);
    expect(initialCalls[0].nextPrivateState).toBe(11n);

    // Constant override supersedes JS callback while preserving private state.
    await reg.setWitness("localCount", 777);
    expect(await reg.incrementBy(2)).toBe(777n);
    expect(await reg.privateState()).toBe(11);

    // setWitnessWithState rotates private state explicitly.
    await reg.setWitnessWithState("localCount", 888, 50);
    expect(await reg.incrementBy(1)).toBe(888n);
    expect(await reg.privateState()).toBe(50);

    // Scripted sequence + witness snapshot/revert rewinds cursor and call log.
    await reg.setWitnessSequence("localCount", [100, 200]);
    expect(await reg.incrementBy(1)).toBe(100n);
    const wsnap = await reg.snapshotWitnesses();
    const countAtSnap = (await reg.witnessCalls()).length;
    expect(countAtSnap).toBe(4);
    expect(await reg.incrementBy(1)).toBe(200n);
    await reg.revertWitnesses(wsnap);
    expect((await reg.witnessCalls()).length).toBe(countAtSnap);
    expect(await reg.incrementBy(1)).toBe(200n);

    // withWitness temporarily overrides and always restores afterwards.
    await reg.removeWitness("localCount");
    const insideWithWitness = await withWitness(reg, { localCount: 4242 }, async () => {
      return await reg.incrementBy(1);
    });
    expect(insideWithWitness).toBe(4242n);
    // Restored to fallback callback using rotated private state (50 -> 51).
    expect(await reg.incrementBy(1)).toBe(50n);
    expect(await reg.privateState()).toBe(51);

    // scopedWitness works with `await using` and restores on block exit.
    {
      await using _guard = await scopedWitness(reg, { localCount: 9001 });
      expect(await reg.incrementBy(1)).toBe(9001n);
    }
    expect(await reg.incrementBy(1)).toBe(51n);
    expect(await reg.privateState()).toBe(52);

    await reg.clearWitnesses();
    await reg.clearWitnessLog();
    expect((await reg.witnessCalls()).length).toBe(0);
  });

  test("3. callWithDiff, txWithDiff, diffSince, and inspectAllLedgers", async () => {
    const chain = simulator();
    const alice = chain.account("alice");
    const adder = await chain.deploy(adderArtifact());
    const caller = await chain.deploy(adderCallerArtifact(), { args: adder });

    const baseline = await chain.snapshot();

    const txRes = await caller.txWithDiff.add(4);
    expect(txRes.diffs.length).toBe(2);
    expect(txRes.receipt.stateDiffs.length).toBe(2);
    const adderDiff = txRes.diffs.find((d) => d.contractName === "adder");
    expect(adderDiff).toBeDefined();
    expect(adderDiff!.isEmpty).toBe(false);
    expect(adderDiff!.pretty).toContain("~ total:");
    await expect(txRes).toChangeState("total", { kind: "modified", after: /^0x040+$/ });
    await expect(txRes.receipt).toChangeState("last", /^0x040+$/);

    const directRes = await adder.callWithDiff("add", 6, alice);
    expect(directRes.diffs.length).toBe(1);
    await expect(directRes).toChangeState("total", { kind: "modified", before: /^0x040+$/, after: /^0x0a0+$/ });

    const counter = await chain.deploy(counterArtifact());
    const incRes = await counter.txWithDiff.increment();
    await expect(incRes).toChangeState("round", { kind: "modified", before: "0", after: "1" });
    const incRes2 = await counter.callWithDiff("increment", [], alice);
    await expect(incRes2).toChangeState("round", { before: 1n, after: 2n });

    const since = await chain.diffSince(baseline);
    const counterDiff = since.find((d) => d.contractName === "counter");
    expect(counterDiff).toBeDefined();
    expect(counterDiff!.pretty).toContain("+ round: 2");
    await expect(since).toChangeState("round", { kind: "added", after: 2n });

    const ledgers = await chain.inspectAllLedgers();
    expect(ledgers.length).toBe(3);
    const counterLedger = ledgers.find((l) => l.contractName === "counter");
    const adderLedger = ledgers.find((l) => l.contractName === "adder");
    expect(counterLedger?.fields.round).toBe("2");
    expect(adderLedger?.fields.total).toMatch(/^0x0a0+$/);
  });

  test("4. static privacy audit passes clean contracts and catches MP001 on leaky contracts", async () => {
    const cleanArt = shieldedVaultArtifact();
    const cleanReport = cleanArt.staticAudit();
    expect(cleanReport.contractName).toBe("shielded_vault");
    expect(cleanReport.clean).toBe(true);
    expect(cleanReport.findings.length).toBe(0);
    expect(cleanArt.assertPrivacyClean().clean).toBe(true);
    await expect(cleanArt).toPassPrivacyAudit();

    const chain = simulator();
    const cleanCounter = await chain.deploy(counterArtifact());
    const deployedCleanReport = await cleanCounter.audit();
    expect(deployedCleanReport.clean).toBe(true);
    expect((await cleanCounter.staticAudit()).clean).toBe(true);
    expect((await cleanCounter.assertPrivacyClean()).clean).toBe(true);
    await expect(cleanCounter).toPassPrivacyAudit();

    // `registry` returns its `localCount` witness directly from `incrementBy` (MP001).
    const leakyArt = registryArtifact();
    const leakyReport = leakyArt.staticAudit();
    expect(leakyReport.clean).toBe(false);
    expect(leakyReport.findings.some((f) => f.rule === "MP001")).toBe(true);
    expect(() => leakyArt.assertPrivacyClean()).toThrow("MP001");
    await expect(leakyArt).not.toPassPrivacyAudit();

    const leakyContract = await chain.deploy(leakyArt, {
      privateState: 0,
      witnesses: { localCount },
    });
    const deployedLeaky = await leakyContract.audit();
    expect(deployedLeaky.clean).toBe(false);
    expect(deployedLeaky.findings.some((f) => f.rule === "MP001")).toBe(true);
    await expect(leakyContract.assertPrivacyClean()).rejects.toThrow("MP001");
    await expect(leakyContract).not.toPassPrivacyAudit();
  });

  test("5. 5D profiler and cheatcodes (warp, deal, prank, withPrank, withSnapshot)", async () => {
    const chain = simulator();
    const bob = chain.account("bob");

    // warp unlocks timelock at an exact Unix timestamp.
    const startNow = await chain.now();
    const unlockAt = startNow + 3600;
    const lock = await chain.deploy(timelockArtifact(), {
      args: unlockAt,
      privateState: 0,
      witnesses: { nextNonce },
    });
    await expect(lock.open()).toRevert();
    await chain.warp(BigInt(unlockAt + 1));
    expect(await chain.now()).toBe(unlockAt + 1);
    await lock.open();

    // deal replaces balances; prank and withPrank override the caller.
    const depositContract = await chain.deploy(tokenDepositArtifact());
    await chain.deal(bob, 500n, NIGHT);
    expect(await chain.balance(bob)).toBe(500n);
    await chain.deal(bob, "300");
    expect(await chain.balance(bob)).toBe(300n);

    // Without prank, alice has 0 NIGHT -> reverts.
    await expect(depositContract.deposit(dummyShieldedCoin(10n), 100)).toRevert();

    // One-shot prank uses bob for a single call only.
    await chain.prank(bob);
    await depositContract.deposit(dummyShieldedCoin(10n), 100);
    expect(await chain.balance(bob)).toBe(200n);
    await expect(depositContract.deposit(dummyShieldedCoin(10n), 100)).toRevert();

    // withPrank applies across multiple calls and stops in finally.
    await withPrank(chain, bob, async () => {
      await depositContract.deposit(dummyShieldedCoin(10n), 100);
      await depositContract.deposit(dummyShieldedCoin(10n), 100);
    });
    expect(await chain.balance(bob)).toBe(0n);

    await chain.deal(bob, 100);
    await expect(depositContract.deposit(dummyShieldedCoin(10n), 100)).toRevert();

    // withSnapshot restores all state after returning the closure's value.
    const counter = await chain.deploy(counterArtifact());
    const insideRound = await withSnapshot(chain, async () => {
      await counter.increment();
      await counter.increment();
      return await counter.ledger.round();
    });
    expect(insideRound).toBe(2n);
    expect(await counter.ledger.round()).toBe(0n);

    // 5D profiler summary, table, JSON, and reset.
    const summary = await chain.profilerSummary();
    expect(summary.length).toBeGreaterThan(0);
    expect(typeof summary[0].avgComputeTime).toBe("bigint");
    const table = await chain.profilerTable();
    expect(table).toContain("Contract");
    expect(table).toContain("timelock");
    expect(table).toContain("counter");
    const parsed = JSON.parse(await chain.profilerJson());
    expect(parsed.total_calls).toBeGreaterThanOrEqual(6);
    expect(parsed.total_failures).toBeGreaterThanOrEqual(3);

    await chain.resetProfiler();
    expect((await chain.profilerSummary()).length).toBe(0);
  });

  test("6. stateful invariants() passing and failing/shrinking campaigns with stateDiffs", async () => {
    const chain = simulator();
    const adder = await chain.deploy(adderArtifact());
    const depositContract = await chain.deploy(tokenDepositArtifact());

    // Passing campaign with expected reverts ignored and chain restored afterwards.
    const passReport = await invariants(chain)
      .action("add_small", 4, async (seed) => {
        const amount = (seed % 10n) + 1n;
        await adder.add(amount);
        return `amount=${amount}`;
      })
      .action("unfunded_deposit", 2, async () => {
        await depositContract.deposit(dummyShieldedCoin(10n), 100);
        return "deposited";
      })
      .invariant("total_bounded", async () => {
        const total = fieldBytesToBigInt((await adder.ledger.total()) as Uint8Array);
        if (total > 500n) {
          return `unexpected total ${total}`;
        }
      })
      .run({ runs: 8, depth: 8, seed: 0xcafe_0001n });

    expect(passReport.passed).toBe(true);
    expect(passReport.runsExecuted).toBe(8);
    expect(passReport.revertsIgnored).toBeGreaterThan(0);
    await expect(passReport).toHoldAllInvariants();
    expect(fieldBytesToBigInt((await adder.ledger.total()) as Uint8Array)).toBe(0n);

    // Failing campaign: delta-debugged shrunk counterexample strips reverts and carries stateDiffs.
    const failReport = await (chain as any)
      .invariants()
      .action("small_add", 3, async (seed: bigint) => {
        const amount = (seed % 5n) + 1n;
        await adder.add(amount);
        return `amount=${amount}`;
      })
      .action("large_add", 2, async (seed: bigint) => {
        const amount = 15n + (seed % 11n);
        await adder.add(amount);
        return `amount=${amount}`;
      })
      .action("unfunded_deposit", 2, async () => {
        await depositContract.deposit(dummyShieldedCoin(10n), 100);
        return "deposited";
      })
      .invariant("total_below_40", async () => {
        const total = fieldBytesToBigInt((await adder.ledger.total()) as Uint8Array);
        if (total >= 40n) {
          throw new Error(`adder total reached ${total} >= 40`);
        }
      })
      .run({ runs: 20, depth: 12, seed: 0xdead_beefn, shrinkBudget: 64 });

    expect(failReport.passed).toBe(false);
    await expect(failReport).not.toHoldAllInvariants();
    expect(failReport.failure).toBeDefined();
    const failure = failReport.failure!;
    expect(failure.invariantName).toBe("total_below_40");
    expect(typeof failure.seed).toBe("bigint");
    expect(failure.minimalSequence.length).toBeGreaterThan(0);
    expect(failure.minimalSequence.length).toBeLessThanOrEqual(failure.originalSequence.length);
    expect(failure.minimalSequence.every((rec: { reverted: boolean }) => !rec.reverted)).toBe(true);
    expect(
      failure.stateDiffs.some(
        (d: { contractName: string; changes: Array<{ field: string }> }) =>
          d.contractName === "adder" && d.changes.some((c) => c.field === "total"),
      ),
    ).toBe(true);
    expect(failReport.pretty).toContain("FAIL: invariant `total_below_40`");
    expect(failReport.pretty).toContain("adder");

    // Chain is restored to baseline (total === 0n) after shrinking.
    expect(fieldBytesToBigInt((await adder.ledger.total()) as Uint8Array)).toBe(0n);
  });

  test("7a. fixture test enabling setZkirCheck(true) and startPrank without cleanup", async ({
    chain,
    bob,
  }) => {
    expect(chain.zkirCheckEnabled()).toBe(false);
    chain.setZkirCheck(true);
    await chain.startPrank(bob);
    expect(chain.zkirCheckEnabled()).toBe(true);
  });

  test("7b. subsequent fixture test gets clean zkirCheck=false and no leaked prank", async ({
    chain,
    bob,
  }) => {
    expect(chain.zkirCheckEnabled()).toBe(false);
    const depositContract = await chain.deploy(tokenDepositArtifact());
    await chain.deal(bob, 500n, NIGHT);
    // If startPrank(bob) had leaked, alice's call below would spend bob's NIGHT and succeed.
    await expect(depositContract.deposit(dummyShieldedCoin(10n), 100)).toRevert();
  });

  test("7c. throwing test still resets setZkirCheck(false) and stopPrank() on teardown", async () => {
    const registered: Array<() => Promise<void>> = [];
    const registerFn = Object.assign(
      (_name: string, fn: () => Promise<void>) => {
        registered.push(fn);
      },
      { only: () => {}, skip: () => {} },
    );
    const describeFn = Object.assign((_name: string, fn: () => void) => fn(), {
      only: () => {},
      skip: () => {},
    });
    const bound = bind({
      test: registerFn,
      describe: describeFn,
      expect: { extend: () => {} },
      beforeAll: () => {},
      afterAll: () => {},
      beforeEach: () => {},
      afterEach: () => {},
    });

    bound.test("throws after enabling zkirCheck + prank", async ({ chain, bob }: any) => {
      chain.setZkirCheck(true);
      await chain.startPrank(bob);
      throw new Error("boom");
    });

    let zkirAfterThrow: boolean | undefined;
    bound.test("next test observes clean chain", async ({ chain }: any) => {
      zkirAfterThrow = chain.zkirCheckEnabled();
    });

    await expect(registered[0]!()).rejects.toThrow("boom");
    await registered[1]!();
    expect(zkirAfterThrow).toBe(false);
  });
});
