import assert from "node:assert/strict";
import { readFileSync, readdirSync } from "node:fs";
import { dirname, join } from "node:path";
import { describe, it } from "node:test";
import { fileURLToPath } from "node:url";

const dist = join(dirname(fileURLToPath(import.meta.url)), "../dist");

describe("@moonproof/wallet-ui bundle", () => {
  it("carries its stylesheet once, declared first", () => {
    const source = readFileSync(join(dist, "elements.js"), "utf8");
    const declared = /^const __MOONPROOF_WALLET_UI_CSS__ = ("(?:[^"\\]|\\.)*");/.exec(source);
    assert.ok(declared, "elements.js declares its stylesheet first");
    const sheet = declared[1];
    assert.ok(sheet.length > 10_000, "the stylesheet is the compiled one");
    assert.equal(source.indexOf(sheet, declared[0].length), -1, "elements.js holds its stylesheet twice");
  });

  it("fetches the phone sheet only when it is needed", () => {
    const read = (file) => readFileSync(join(dist, file), "utf8");
    const refs = (source, pattern) => [...source.matchAll(pattern)].map((match) => match[1]);
    const STATIC = /from\s*"\.\/([^"]+)"/g;
    const DYNAMIC = /import\(\s*"\.\/([^"]+)"\s*\)/g;
    const loaded = new Set(["elements.js"]);
    for (const file of loaded) for (const next of refs(read(file), STATIC)) loaded.add(next);
    const onDemand = [...loaded].flatMap((file) => refs(read(file), DYNAMIC));
    for (const part of ["responsive-overlay-sheet"]) {
      assert.equal([...loaded].some((file) => file.startsWith(part)), false, `${part} loads with the entry`);
      assert.ok(onDemand.some((file) => file.startsWith(part)), `${part} is not loaded on demand`);
    }
  });

  it("ships only its own modules, not the playground's public files", () => {
    for (const entry of readdirSync(dist, { withFileTypes: true })) {
      assert.ok(entry.isFile(), `dist holds the folder ${entry.name}`);
      assert.match(entry.name, /\.(js|css|d\.ts)$/);
    }
  });

  it("exports the shadow root mounters and theme presets", async () => {
    const mod = await import(join(dist, "elements.js"));
    assert.equal(typeof mod.mountConnectDialog, "function");
    assert.equal(typeof mod.mountConnectButton, "function");
    assert.equal(typeof mod.registerWalletElements, "function");
    assert.equal(mod.mountAccountPicker, undefined);
    assert.equal(typeof mod.createWalletTheme, "function");
    assert.equal(mod.buildWalletThemeCss, undefined);
  });

  it("resolves theme presets and a preset with overrides", async () => {
    const mod = await import(join(dist, "elements.js"));
    for (const name of ["midnight", "default", "violet", "emerald", "minimal"]) {
      assert.equal(mod.createWalletTheme(name).preset, name);
    }
    assert.equal(mod.createWalletTheme().preset, "midnight");
    const resolved = mod.createWalletTheme({ preset: "midnight", accentColor: "#ec4899", radius: "lg" });
    assert.equal(resolved.mode, "dark");
    assert.equal(resolved.accent, "indigo");
    assert.equal(resolved.radius, "lg");
    assert.equal(resolved.density, "comfortable");
    assert.equal(resolved.accentColor, "#ec4899");
    assert.equal(resolved.tokens.dark.background, "#0a0c14");
  });
});
