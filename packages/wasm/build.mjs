// Assembles `@moonproof/wasm` — the pure browser / Web Worker / Deno WASM
// package — from the single Rust wasm-bindgen output built in `packages/node`.
// Zero native `.node` addons or Node-only optionalDependencies are included.

import { cpSync, existsSync, mkdirSync, rmSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const nodePkg = resolve(here, "../node");
const wasmSrc = join(nodePkg, "wasm");
const dist = join(here, "dist");

if (!existsSync(join(wasmSrc, "moonproof_node_bg.wasm"))) {
  throw new Error(
    "Missing compiled WASM binary at packages/node/wasm/moonproof_node_bg.wasm. " +
      "Run `cd packages/node && bun run build:wasm` first.",
  );
}

rmSync(dist, { recursive: true, force: true });
mkdirSync(join(dist, "wasm"), { recursive: true });

for (const file of ["moonproof_node.js", "moonproof_node.d.ts", "moonproof_node_bg.wasm"]) {
  cpSync(join(wasmSrc, file), join(dist, "wasm", file));
}

cpSync(join(nodePkg, "browser.js"), join(dist, "index.js"));
cpSync(join(nodePkg, "browser.d.ts"), join(dist, "index.d.ts"));
cpSync(join(nodePkg, "moonproof.d.ts"), join(dist, "moonproof.d.ts"));
if (existsSync(join(nodePkg, "indexer.d.ts"))) {
  cpSync(join(nodePkg, "indexer.d.ts"), join(dist, "indexer.d.ts"));
}
if (existsSync(join(nodePkg, "index.d.ts"))) {
  cpSync(join(nodePkg, "index.d.ts"), join(dist, "node-types.d.ts"));
}

console.log("Built @moonproof/wasm into packages/wasm/dist");
