/**
 * Boots the playground's Linux machine from the images in `public/linux/`
 * (`bun run linux:image`) and drives it the way the playground does, through
 * the same toolchain: scaffold both templates, build, rebuild unchanged,
 * break the contract and read compactc's diagnostic as a problem, fix it,
 * the audit placing a finding at its statement, and the language server's
 * diagnostics for a clean and a broken file.
 * Exits non-zero when a check fails.
 *
 *   bun run linux:smoke
 */
import { readFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

import { virtualFs } from "@barqjs/arc-workbench";

import { EXAMPLE_SOURCES } from "../src/examples/example-sources.ts";
import { LspConnection } from "../src/linux/lsp.ts";
import { MoonproofMachine } from "../src/linux/machine.ts";
import type { LinuxManifest, MachineImages } from "../src/linux/machine.ts";
import { linuxToolchain } from "../src/linux/toolchain.ts";

const DIR = fileURLToPath(new URL("../public/linux/", import.meta.url));
const manifest = JSON.parse(readFileSync(path.join(DIR, "manifest.json"), "utf8")) as LinuxManifest;
const images: MachineImages = {
  distro: path.join(DIR, manifest.distro.file),
  toolchain: { kind: "file", path: path.join(DIR, manifest.toolchain.file), readOnly: true },
  manifest,
};

const since = (t: number) => `${(performance.now() - t).toFixed(0)} ms`;
let failed = false;
function check(label: string, ok: boolean, detail = ""): void {
  console.log(`${ok ? "ok  " : "FAIL"} ${label}${detail ? `: ${detail}` : ""}`);
  if (!ok) failed = true;
}

const toolchain = linuxToolchain(async () => images);
const ENTRY = "contracts/counter.compact";
const BROKEN = "\nexport circuit broken(): [] { const y = undefinedThing; }\n";

let t = performance.now();
const scaffold = await toolchain.scaffold("contract", "My Counter");
const fs = virtualFs(scaffold.files);
check("scaffold the contract template (boots the machine)", fs.exists("moonproof.toml"), since(t));
check("the entry is the contract", scaffold.entry === ENTRY);

t = performance.now();
let built = await toolchain.build(fs);
const counter = built.contracts.find((one) => one.name === "counter");
check(
  "build: counter with its ZKIR",
  counter !== undefined && counter.mpir.length > 0 && "increment" in counter.zkir && built.problems.length === 0,
  since(t),
);

t = performance.now();
built = await toolchain.build(fs);
check("an unchanged build answers the same", built.contracts.length === 1, since(t));

const source = fs.read(ENTRY) ?? "";
fs.write(ENTRY, source + BROKEN);
t = performance.now();
built = await toolchain.build(fs);
const problem = built.problems[0];
check(
  "an edit right after a build is compiled: compactc's error as a problem",
  built.contracts.length === 0 &&
    problem?.severity === "error" &&
    problem.location.uri === ENTRY &&
    problem.location.line > 1 &&
    problem.message.includes("undefinedThing"),
  `${since(t)} ${problem?.location.uri}:${problem?.location.line}:${problem?.location.column} ${problem?.message}`,
);

fs.write(ENTRY, source);
t = performance.now();
built = await toolchain.build(fs);
check("fixed again: builds", built.contracts.length === 1 && built.problems.length === 0, since(t));

t = performance.now();
const dapp = virtualFs((await toolchain.scaffold("dapp", "shop")).files);
check("scaffold the dApp template", dapp.exists("index.html") && dapp.exists(ENTRY), since(t));
built = await toolchain.build(dapp);
check("build the dApp in the same guest folder", built.contracts.length === 1 && built.problems.length === 0);
const binding = built.generated.get("src/contracts/counter.ts");
check(
  "the build hands back the TypeScript bindings codegen wrote",
  typeof binding === "string" && binding.includes("increment"),
  [...built.generated.keys()].join(", "),
);
for (const [path, content] of built.generated) dapp.write(path, content);
built = await toolchain.build(dapp);
check("bindings the workspace already holds are not handed back again", built.generated.size === 0);

// A witness returned through `disclose` is reported at that statement.
t = performance.now();
const machine = await MoonproofMachine.boot({ images });
const lab = machine.projectDir("lab");
const registry = EXAMPLE_SOURCES.registry ?? "";
const encode = (text: string) => new TextEncoder().encode(text);
await machine.writeFiles(lab, [
  ["contracts/registry.compact", encode(registry)],
  ["moonproof.toml", encode('[project]\nname = "lab"\n\n[contracts.registry]\nsource = "contracts/registry.compact"\n')],
]);
await machine.build(lab);
interface AuditJson {
  contracts: { findings: { rule_id: string; span?: { file?: string; "start-line": number } }[] }[];
}
const audited = (await machine.audit(lab)).json as AuditJson | undefined;
const leak = audited?.contracts[0]?.findings.find((f) => f.rule_id === "MP001");
const leakLine = registry.split("\n").findIndex((l) => l.includes("return disclose(observed)")) + 1;
check(
  "moonproof audit --json places MP001 at its return",
  leak?.span?.["start-line"] === leakLine && leak.span.file === "registry.compact",
  `${since(t)} ${leak?.span?.file}:${leak?.span?.["start-line"]}`,
);

// The editor's view: the playground's own language server path, whose
// URIs are the editor's `file:///workspace/…`.
t = performance.now();
const streams = await toolchain.languageStreams(fs);
const lsp = new LspConnection(streams.writable, streams.readable);
await lsp.request("initialize", { processId: null, rootUri: "file:///workspace", capabilities: {} });
await lsp.notify("initialized", {});
check("moonproof lsp initializes over the toolchain's streams", true, since(t));
const uri = `file:///workspace/${ENTRY}`;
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
t = performance.now();
let pending = diagnostics((n) => n === 0);
await lsp.notify("textDocument/didOpen", { textDocument: { uri, languageId: "compact", version: 1, text: source } });
await pending;
check("clean file: no diagnostics", true, since(t));

t = performance.now();
pending = diagnostics((n) => n > 0);
await lsp.notify("textDocument/didChange", {
  textDocument: { uri, version: 2 },
  contentChanges: [{ text: source + BROKEN }],
});
await lsp.notify("textDocument/didSave", { textDocument: { uri } });
const found = await pending;
check("broken file: a compiler diagnostic", found.length > 0, `${since(t)} ${found[0]?.message}`);
await lsp.close();
await machine.shutdown();

process.exit(failed ? 1 : 0);
