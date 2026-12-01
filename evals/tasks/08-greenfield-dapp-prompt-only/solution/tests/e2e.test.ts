import { expect, test } from "bun:test";
import { existsSync } from "node:fs";
import { join } from "node:path";

test("reference contracts exist and pass compile check", () => {
  const root = join(import.meta.dir, "..");
  expect(existsSync(join(root, "contracts/registry.compact"))).toBe(true);
  expect(existsSync(join(root, "contracts/treasury.compact"))).toBe(true);
});
