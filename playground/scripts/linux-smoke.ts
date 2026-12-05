/**
 * Boots the playground's Linux machine under Node from the images in
 * `public/linux/` (`bun run linux:image`) and drives a project through
 * it the way the playground does: scaffold, build, check, audit, read the
 * built `contract.mpir` from the host side, and the language server's
 * diagnostics for a clean and a broken file. Exits non-zero on the first
 * failure.
 *
 *   bun run linux:smoke
 */
import { readFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

import { MoonproofMachine } from "../src/linux/machine.ts";
import type { LinuxManifest } from "../src/linux/machine.ts";

const DIR = fileURLToPath(new URL("../public/linux/", import.meta.url));
const manifest = JSON.parse(readFileSync(path.join(DIR, "manifest.json"), "utf8")) as LinuxManifest;

const since = (t: number) => `${(performance.now() - t).toFixed(0)} ms`;
let failed = false;
function check(label: string, ok: boolean, detail = ""): void {
  console.log(`${ok ? "ok  " : "FAIL"} ${label}${detail ? `: ${detail}` : ""}`);
  if (!ok) failed = true;
}

let t = performance.now();
const machine = await MoonproofMachine.boot({
  images: {
    distro: path.join(DIR, manifest.distro.file),
    toolchain: { kind: "file", path: path.join(DIR, manifest.toolchain.file), readOnly: true },
    manifest,
  },
});
check("boot, mount the toolchain, run moonproof", true, since(t));

t = performance.now();
const init = await machine.init("demo");
check("moonproof init", init.exitCode === 0, `${since(t)} ${init.stderr.trim()}`);
check("the project is in the host's workspace", machine.workspace.exists("/demo/moonproof.toml"));

t = performance.now();
const build = await machine.build("demo");
check("moonproof build --skip-zk", build.exitCode === 0, `${since(t)} ${build.stderr.trim().slice(-400)}`);
const mpir = machine.mpir("demo", "counter");
check("contract.mpir readable from the host", mpir.length > 0, `${mpir.length} bytes`);

t = performance.now();
const rebuild = await machine.build("demo");
check("an unchanged build is a no-op", rebuild.exitCode === 0, since(t));

t = performance.now();
const checked = await machine.check("demo");
check("moonproof check", checked.exitCode === 0, since(t));
const audited = await machine.audit("demo");
check("moonproof audit", audited.exitCode === 0 && audited.json !== undefined, since(t));

// The editor's view: open the contract, then break it.
t = performance.now();
const lsp = await machine.languageServer("demo");
check("moonproof lsp initializes", true, since(t));
const uri = `file://${machine.projectDir("demo")}/contracts/counter.compact`;
const source = machine.workspace.readText("/demo/contracts/counter.compact");
const diagnostics = (want: (n: number) => boolean) =>
  new Promise<{ message: string }[]>((resolve, reject) => {
    const timer = setTimeout(() => reject(new Error("no diagnostics within 30 s")), 30_000);
    const off = lsp.onMessage((m) => {
      if (m.method !== "textDocument/publishDiagnostics") return;
      const p = m.params as { uri: string; diagnostics: { message: string }[] };
      if (p.uri === uri && want(p.diagnostics.length)) {
        clearTimeout(timer);
        off();
        resolve(p.diagnostics);
      }
    });
  });
let pending = diagnostics((n) => n === 0);
await lsp.notify("textDocument/didOpen", { textDocument: { uri, languageId: "compact", version: 1, text: source } });
await pending;
check("clean file: no diagnostics", true, since(t));

t = performance.now();
const broken = `${source}\nexport circuit broken(): [] { const y = undefinedThing; }\n`;
pending = diagnostics((n) => n > 0);
await lsp.notify("textDocument/didChange", {
  textDocument: { uri, version: 2 },
  contentChanges: [{ text: broken }],
});
await lsp.notify("textDocument/didSave", { textDocument: { uri } });
const found = await pending;
check("broken file: a compiler diagnostic", found.length > 0, `${since(t)} ${found[0]?.message}`);
await lsp.close();

await machine.shutdown();
process.exit(failed ? 1 : 0);
