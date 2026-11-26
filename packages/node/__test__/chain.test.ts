/**
 * The chain API over the compiled fixture contracts: on the simulator
 * always, and on the local devnet when `MOONPROOF_LIVE` is set (with the
 * dev stack up and a funded wallet named by `MOONPROOF_WALLET`, unlocked
 * through the keychain or `MOONPROOF_WALLET_PASSWORD`):
 *
 *   moonproof dev start
 *   MOONPROOF_LIVE=1 MOONPROOF_WALLET=dev bun test chain
 */
import { describe, expect, test } from "bun:test";
import { join } from "node:path";

import { connect, load, simulator } from "../index.js";

const fixtures = join(import.meta.dir, "../../../crates/test-fixtures/contracts");
const counter = () => load(join(fixtures, "counter"));
const registry = () => load(join(fixtures, "registry"));
const localCount = (count: number) => ({ observed: count, next: count + 1 });

describe("on the simulator", () => {
  test("a deploy, a call and a ledger read", async () => {
    const chain = simulator();
    const c = await chain.deploy(counter());
    await c.increment();
    expect(await c.ledger.round()).toBe(1n);
    expect(c.address).toMatch(/^[0-9a-f]{64}$/);
  });

  test("a witness reads and rotates the private state", async () => {
    const chain = simulator();
    const r = await chain.deploy(registry(), { privateState: 10, witnesses: { localCount } });
    expect(await r.incrementBy(5)).toBe(10n);
    expect(await r.privateState()).toBe(11);
  });

  test("a receipt answers balances, events and exposure", async () => {
    const c = await simulator().deploy(counter());
    const receipt = await c.tx.increment();
    expect(receipt.result).toBeUndefined();
    expect(receipt.balanceChange(c)).toBe(0n);
    expect(receipt.emitted("UnshieldedMint")).toBe(false);
    expect(receipt.publicData).toBeInstanceOf(Uint8Array);
  });

  test("a batch lands whole or not at all", async () => {
    const chain = simulator();
    const c = await chain.deploy(counter());
    await chain.batch(async () => {
      await c.increment();
      await c.increment();
    });
    expect(await c.ledger.round()).toBe(2n);
    await expect(
      chain.batch(async () => {
        await c.increment();
        throw new Error("changed my mind");
      }),
    ).rejects.toThrow("none of its calls landed");
    expect(await c.ledger.round()).toBe(2n);
  });

  test("a removed verifier key rejects calls until one is inserted", async () => {
    const chain = simulator();
    const c = await chain.deploy(counter());
    await c.circuitMaintenanceTx.increment.removeVerifierKey();
    await expect(c.increment()).rejects.toThrow("no verifier key");
    const key = await Bun.file(join(fixtures, "counter/keys/increment.verifier")).bytes();
    await c.circuitMaintenanceTx.increment.insertVerifierKey(key);
    await c.increment();
    expect(await c.ledger.round()).toBe(1n);
  });

  test("an unknown circuit rejects rather than throws", async () => {
    const c = await simulator().deploy(counter());
    await expect(c.call("decrement")).rejects.toThrow("no circuit `decrement`");
  });

  test("fractional or unsafe JS numbers are rejected", async () => {
    const chain = simulator();
    const r = await chain.deploy(registry(), { privateState: 10, witnesses: { localCount } });
    await expect(r.incrementBy(1.5)).rejects.toThrow("whole number");
    await expect(r.incrementBy(Number.NaN)).rejects.toThrow("whole number");
    await expect(r.incrementBy(2 ** 53)).rejects.toThrow("whole number");
  });
});

describe.if(Boolean(process.env.MOONPROOF_LIVE))("on the local devnet", () => {
  const minutes = 10 * 60 * 1000;

  test(
    "a deploy, a proven call, a join and a batch",
    async () => {
      const chain = await connect("localdev");
      const c = await chain.deploy(counter());
      const receipt = await c.tx.increment();
      expect(typeof receipt.txHash).toBe("string");
      const joined = await chain.join(counter(), c.address);
      await joined.increment();
      const landed = await chain.batch(async () => {
        await c.increment();
        await c.increment();
      });
      expect(typeof landed?.txHash).toBe("string");
      expect(await c.ledger.round()).toBe(4n);
    },
    minutes,
  );
});
