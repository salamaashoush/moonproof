import { test, expect } from "moonproof/test";

test("a new counter starts at zero", async ({ deploy }) => {
  const counter = await deploy("counter");
  expect(await counter.ledger.round()).toBe(0n);
});

test("increment advances the round", async ({ deploy }) => {
  const counter = await deploy("counter");
  await counter.increment();
  await counter.increment();
  expect(await counter.ledger.round()).toBe(2n);
});

test("anyone may increment", async ({ deploy, bob }) => {
  const counter = await deploy("counter");
  await counter.as(bob).increment();
  expect(await counter.ledger.round()).toBe(1n);
});

test("every test starts from a clean chain", async ({ deploy }) => {
  const counter = await deploy("counter");
  expect(await counter.ledger.round()).toBe(0n);
});
