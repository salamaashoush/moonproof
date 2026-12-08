/// <reference types="bun" />

import { afterEach, describe, expect, test } from "bun:test";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";

import {
  RESOLVED_DEV_WALLET_ID,
  RESOLVED_NETWORK_ID,
  VIRTUAL_DEV_WALLET_ID,
  VIRTUAL_NETWORK_ID,
  moonproof,
  parseMoonproofToml,
  renderVirtualDevWalletSource,
  renderVirtualDevWalletStub,
  renderVirtualNetworkSource,
  scanOutputsForDevSecrets,
  toPublicDevAccounts,
} from "../src/index.ts";

const TEST_SEED = "a1b2c3d4e5f60718293a4b5c6d7e8f90112233445566778899aabbccddeeff00";
const TEST_MNEMONIC = "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about";

const tempDirs: string[] = [];

function makeTempProject(): string {
  const dir = mkdtempSync(path.join(tmpdir(), "moonproof-unplugin-"));
  tempDirs.push(dir);
  return dir;
}

afterEach(() => {
  while (tempDirs.length > 0) {
    const dir = tempDirs.pop();
    if (dir !== undefined) rmSync(dir, { recursive: true, force: true });
  }
});

describe("@moonproof/unplugin browser-safe renderers", () => {
  test("render.ts has zero node:* imports so browsers can bundle it safely", () => {
    const src = readFileSync(new URL("../src/render.ts", import.meta.url), "utf8");
    expect(src).not.toMatch(/from\s+["']node:/);
    expect(src).not.toMatch(/require\s*\(\s*["']node:/);
  });

  test("parseMoonproofToml reads default_network, network overrides, contracts, and accounts", () => {
    const toml = `
default_network = "preview"

[project]
name = "counter-app"
language = "typescript"

[contracts.counter]
source = "contracts/counter.compact"
output_dir = "managed/counter"

[networks.preview]
indexer_http = "https://custom.preview.invalid/api/v4/graphql"
proof_server_url = "http://127.0.0.1:6399"

[accounts.alice]
mnemonic = "${TEST_MNEMONIC}"
`;
    const parsed = parseMoonproofToml(toml);
    expect(parsed.defaultNetwork).toBe("preview");
    expect(parsed.projectName).toBe("counter-app");
    expect(parsed.contracts.counter?.source).toBe("contracts/counter.compact");
    expect(parsed.contracts.counter?.outputDir).toBe("managed/counter");
    expect(parsed.networks.preview?.indexer_http).toBe("https://custom.preview.invalid/api/v4/graphql");
    expect(parsed.networks.preview?.proof_server_url).toBe("http://127.0.0.1:6399");
    expect(parsed.accounts.alice?.mnemonic).toBe(TEST_MNEMONIC);
  });

  test("toPublicDevAccounts strips secret, mnemonic, and seed fields", () => {
    const out = toPublicDevAccounts([
      {
        name: "alice",
        unshieldedAddress: "mn_addr_undeployed1alice",
        shieldedAddress: "mn_shield_undeployed1alice",
        coinPublicKey: "0xabc",
        secret: TEST_SEED,
        mnemonic: TEST_MNEMONIC,
        seed: TEST_SEED,
      },
    ]);
    expect(out).toEqual([
      {
        name: "alice",
        unshieldedAddress: "mn_addr_undeployed1alice",
        shieldedAddress: "mn_shield_undeployed1alice",
        coinPublicKey: "0xabc",
      },
    ]);
    const serialized = JSON.stringify(out);
    expect(serialized).not.toContain(TEST_SEED);
    expect(serialized).not.toContain(TEST_MNEMONIC);
  });

  test("renderVirtualNetworkSource reflects moonproof.toml and omits dev accounts in prod mode", () => {
    const manifest = parseMoonproofToml(`
default_network = "preview"

[networks.preview]
indexer_http = "https://indexer.custom.invalid/graphql"
`);
    const devSource = renderVirtualNetworkSource({
      mode: "dev",
      manifest,
      contracts: { counter: "0xdeadbeef" },
      accounts: [{ name: "alice", unshieldedAddress: "mn_addr_1alice", secret: TEST_SEED }],
    });
    expect(devSource).toContain('export const defaultNetwork = "preview";');
    expect(devSource).toContain("https://indexer.custom.invalid/graphql");
    expect(devSource).toContain("0xdeadbeef");
    expect(devSource).toContain("mn_addr_1alice");
    expect(devSource).not.toContain(TEST_SEED);

    const prodSource = renderVirtualNetworkSource({
      mode: "prod",
      manifest,
      contracts: { counter: "0xdeadbeef" },
      accounts: [{ name: "alice", unshieldedAddress: "mn_addr_1alice", secret: TEST_SEED }],
    });
    expect(prodSource).toContain("export const accounts = [];");
    expect(prodSource).not.toContain("mn_addr_1alice");
    expect(prodSource).not.toContain(TEST_SEED);
  });

  test("renderVirtualDevWalletSource emits secrets in dev mode and zero secrets in prod mode", () => {
    const devSource = renderVirtualDevWalletSource({
      mode: "dev",
      networkId: "undeployed",
      proofServerUrl: "http://127.0.0.1:6300",
      devAccounts: [{ name: "genesis", kind: "seed", secret: TEST_SEED }],
    });
    expect(devSource).toContain(TEST_SEED);
    expect(devSource).toContain('export const devNetworkId = "undeployed";');

    const prodSource = renderVirtualDevWalletSource({
      mode: "prod",
      networkId: "preview",
      proofServerUrl: "https://proof-server.preview.midnight.network",
      devAccounts: [{ name: "genesis", kind: "seed", secret: TEST_SEED }],
    });
    expect(prodSource).toBe(
      renderVirtualDevWalletStub({
        networkId: "preview",
        proofServerUrl: "https://proof-server.preview.midnight.network",
      }),
    );
    expect(prodSource).toContain("export const devAccounts = [];");
    expect(prodSource).not.toContain(TEST_SEED);
  });
});

describe("@moonproof/unplugin/vite", () => {
  test("resolves and loads virtual modules with zero secret leakage in prod mode", () => {
    const root = makeTempProject();
    writeFileSync(
      path.join(root, "moonproof.toml"),
      `default_network = "localdev"\n\n[accounts.alice]\nmnemonic = "${TEST_MNEMONIC}"\n`,
    );
    mkdirSync(path.join(root, ".moonproof"), { recursive: true });
    writeFileSync(
      path.join(root, ".moonproof", "dev.json"),
      JSON.stringify({
        contracts: { counter: "0x1234" },
        accounts: [
          {
            name: "genesis",
            kind: "seed",
            secret: TEST_SEED,
            unshieldedAddress: "mn_addr_undeployed1genesis",
          },
        ],
      }),
    );

    const plugin = moonproof({ root });
    expect(plugin.resolveId?.(VIRTUAL_NETWORK_ID)).toBe(RESOLVED_NETWORK_ID);
    expect(plugin.resolveId?.(VIRTUAL_DEV_WALLET_ID)).toBe(RESOLVED_DEV_WALLET_ID);

    const cfg = plugin.config?.({}, { command: "serve", mode: "development" });
    expect(cfg?.optimizeDeps.exclude).toContain("@moonproof/wasm");

    const devNet = plugin.load?.call({ environment: { mode: "dev" } }, RESOLVED_NETWORK_ID);
    expect(devNet).toContain("mn_addr_undeployed1genesis");
    expect(devNet).not.toContain(TEST_SEED);
    expect(devNet).not.toContain(TEST_MNEMONIC);

    const devWallet = plugin.load?.call({ environment: { mode: "dev" } }, RESOLVED_DEV_WALLET_ID);
    expect(devWallet).toContain(TEST_SEED);

    // Build / prod mode must NEVER emit dev secrets in either virtual module.
    plugin.config?.({}, { command: "build", mode: "production" });
    const prodNet = plugin.load?.call({ environment: { mode: "prod" } }, RESOLVED_NETWORK_ID);
    const prodWallet = plugin.load?.call({ environment: { mode: "prod" } }, RESOLVED_DEV_WALLET_ID);
    expect(prodNet).toContain("export const accounts = [];");
    expect(prodNet).not.toContain(TEST_SEED);
    expect(prodNet).not.toContain(TEST_MNEMONIC);
    expect(prodWallet).toContain("export const devAccounts = [];");
    expect(prodWallet).not.toContain(TEST_SEED);
    expect(prodWallet).not.toContain(TEST_MNEMONIC);

    // writeBundle passes for clean output and rejects any leaked seed or mnemonic.
    expect(() =>
      plugin.writeBundle?.({}, {
        "index.js": { type: "chunk", fileName: "assets/index.js", code: prodNet! + prodWallet! },
      }),
    ).not.toThrow();

    expect(() =>
      plugin.writeBundle?.({}, {
        "leaked-seed.js": { type: "chunk", fileName: "assets/leaked-seed.js", code: `const s = "${TEST_SEED.toUpperCase()}";` },
      }),
    ).toThrow(/leaked a development secret/i);

    expect(() =>
      plugin.writeBundle?.({}, {
        "leaked-mnemonic.js": { type: "chunk", fileName: "assets/leaked-mnemonic.js", code: `const m = "${TEST_MNEMONIC}";` },
      }),
    ).toThrow(/leaked a development secret/i);
  });

  test("scanOutputsForDevSecrets catches raw bytes and base64-encoded seeds", () => {
    const rawSeed = Buffer.from(TEST_SEED, "hex");
    expect(() =>
      scanOutputsForDevSecrets([{ file: "app.wasm", content: rawSeed }], [TEST_SEED]),
    ).toThrow(/raw bytes/);

    const b64Seed = rawSeed.toString("base64");
    expect(() =>
      scanOutputsForDevSecrets(
        [{ file: "inline.js", content: `const dataUrl = "data:application/octet-stream;base64,${b64Seed}";` }],
        [TEST_SEED],
      ),
    ).toThrow(/base64/);
  });
});
