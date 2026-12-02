# `@moonproof/test`

Contract testing harness and fixtures for Midnight Compact contracts on Bun and Node.js.

```ts
import { test, expect } from "@moonproof/test";

test("increment advances the round", async ({ deploy }) => {
  const counter = await deploy("counter");
  await counter.increment();
  expect(await counter.ledger.round()).toBe(1n);
});
```
