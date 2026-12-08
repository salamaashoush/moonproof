// Builds `@moonproof/unplugin` into `packages/unplugin/dist`.

import { execFileSync } from "node:child_process";
import { cpSync, existsSync, rmSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const repoRoot = resolve(here, "../..");

const candidates = [
  join(repoRoot, "node_modules", ".bin", "tsc"),
  join(repoRoot, "packages", "sdk", "node_modules", ".bin", "tsc"),
  join(repoRoot, "playground", "node_modules", ".bin", "tsc"),
];
const tsc = candidates.find((p) => existsSync(p)) ?? "tsc";

const dist = join(here, "dist");
rmSync(dist, { recursive: true, force: true });
execFileSync(tsc, ["-p", join(here, "tsconfig.json")], { stdio: "inherit" });
cpSync(join(here, "src", "client.d.ts"), join(dist, "client.d.ts"));
console.log("Built @moonproof/unplugin into packages/unplugin/dist");
