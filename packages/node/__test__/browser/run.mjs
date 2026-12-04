/**
 * Automated browser test for `@moonproof/node`'s wasm-bindgen build.
 *
 * Serves `packages/node` (for `browser.js` + `wasm/moonproof_node*`) and
 * `crates/test-fixtures/contracts` (for `counter` and `registry`) on an
 * ephemeral localhost port, opens `__test__/browser/page.html` in headless
 * Chromium via Playwright, and runs every check inside the page.
 *
 * Run via `bun run test:browser` (after `bun run build:wasm`).
 */

import { existsSync, readFileSync, statSync } from "node:fs";
import http from "node:http";
import { extname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { chromium } from "playwright";

const here = fileURLToPath(new URL(".", import.meta.url));
const pkgRoot = resolve(here, "../..");
const fixturesRoot = resolve(pkgRoot, "../../crates/test-fixtures/contracts");
const wasmFile = join(pkgRoot, "wasm/moonproof_node_bg.wasm");

if (!existsSync(wasmFile)) {
  console.error(`Missing ${wasmFile}. Run \`bun run build:wasm\` in packages/node first.`);
  process.exit(1);
}

const MIME = {
  ".html": "text/html; charset=utf-8",
  ".js": "text/javascript; charset=utf-8",
  ".mjs": "text/javascript; charset=utf-8",
  ".wasm": "application/wasm",
  ".json": "application/json; charset=utf-8",
  ".cbor": "application/octet-stream",
  ".mpir": "application/octet-stream",
  ".verifier": "application/octet-stream",
  ".prover": "application/octet-stream",
};

function resolveFile(urlPath) {
  const clean = decodeURIComponent(urlPath.split("?")[0]);
  if (clean.startsWith("/fixtures/")) {
    const rel = clean.slice("/fixtures/".length);
    const full = resolve(fixturesRoot, rel);
    if (!full.startsWith(fixturesRoot)) return null;
    return full;
  }
  const rel = clean.replace(/^\/+/, "");
  const full = resolve(pkgRoot, rel);
  if (!full.startsWith(pkgRoot)) return null;
  return full;
}

const server = http.createServer((req, res) => {
  const full = resolveFile(req.url || "/");
  if (!full || !existsSync(full) || !statSync(full).isFile()) {
    res.writeHead(404);
    res.end("Not Found");
    return;
  }
  const type = MIME[extname(full)] || "application/octet-stream";
  res.writeHead(200, { "Content-Type": type });
  res.end(readFileSync(full));
});

await new Promise((ok) => server.listen(0, "127.0.0.1", ok));
const { port } = server.address();
const baseUrl = `http://127.0.0.1:${port}`;

let browser;
try {
  browser = await chromium.launch();
  const context = await browser.newContext();
  const page = await context.newPage();

  const pageErrors = [];
  const consoleErrors = [];
  page.on("pageerror", (err) => pageErrors.push(err.message || String(err)));
  page.on("console", (msg) => {
    if (msg.type() === "error") consoleErrors.push(msg.text());
  });

  await page.goto(`${baseUrl}/__test__/browser/page.html`, { waitUntil: "networkidle" });
  await page.waitForFunction(() => window.__moonproofReady === true, { timeout: 15_000 });

  const results = await page.evaluate(() => window.runChecks());
  let failed = 0;
  for (const r of results) {
    if (r.ok) {
      console.log(`✓ ${r.name} [${r.ms}ms]`);
    } else {
      failed += 1;
      console.error(`✗ ${r.name} [${r.ms}ms]\n  ${r.error}`);
    }
  }

  for (const err of pageErrors) {
    failed += 1;
    console.error(`✗ pageerror: ${err}`);
  }
  for (const err of consoleErrors) {
    failed += 1;
    console.error(`✗ console.error: ${err}`);
  }

  console.log(`\n${results.length - failed} pass, ${failed} fail (${results.length} browser checks)`);
  if (failed > 0) process.exitCode = 1;
} finally {
  if (browser) await browser.close();
  server.close();
}
