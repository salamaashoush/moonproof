import { describe, expect, test } from "bun:test";
import { existsSync, readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const extRoot = dirname(dirname(fileURLToPath(import.meta.url)));

describe("Moonproof Universal Browser Extension (MV3)", () => {
  test("manifest.json is valid MV3 with PNG icons and clean MAIN+ISOLATED scripts", () => {
    const manifest = JSON.parse(readFileSync(join(extRoot, "manifest.json"), "utf8"));
    expect(manifest.manifest_version).toBe(3);
    expect(manifest.host_permissions).toContain("http://127.0.0.1:6301/*");
    expect(manifest.background?.service_worker).toBe("background.js");

    for (const iconPath of Object.values(manifest.icons as Record<string, string>)) {
      expect(iconPath.endsWith(".png")).toBe(true);
      expect(existsSync(join(extRoot, iconPath))).toBe(true);
    }

    const scripts = manifest.content_scripts as Array<{ js: string[]; world: string }>;
    expect(scripts.some((s) => s.js.includes("inpage.js") && s.world === "MAIN")).toBe(true);
    expect(scripts.some((s) => s.js.includes("content.js") && s.world === "ISOLATED")).toBe(true);
  });

  test("inpage.js injects CAIP-372 window.midnight.moonproof and round-trips RPC", async () => {
    const listeners = new Map<string, Array<(e: unknown) => void>>();
    let announced: unknown = null;

    const fakeWindow = {
      addEventListener(type: string, cb: (e: unknown) => void) {
        const list = listeners.get(type) ?? [];
        list.push(cb);
        listeners.set(type, list);
      },
      dispatchEvent(evt: { type: string; detail?: unknown }) {
        if (evt.type === "midnight:announceProvider") announced = evt.detail;
        for (const cb of listeners.get(evt.type) ?? []) cb(evt);
        return true;
      },
      postMessage(msg: { channel: string; id: string; method: string; params: unknown }) {
        if (msg.channel !== "MOONPROOF_EXT_REQ_V1") return;
        const reply =
          msg.method === "connect"
            ? { apiVersion: "4.1.0", networkId: "preview" }
            : msg.method === "getUnshieldedBalances"
              ? { ["0".repeat(64)]: "42000000" }
              : { unshieldedAddress: "mn_addr_preview1exttest" };
        queueMicrotask(() => {
          for (const cb of listeners.get("message") ?? []) {
            cb({
              source: fakeWindow,
              data: { channel: "MOONPROOF_EXT_RES_V1", id: msg.id, ok: true, result: reply },
            });
          }
        });
      },
    };

    const code = readFileSync(join(extRoot, "inpage.js"), "utf8");
    const fakeGlobal: Record<string, unknown> = {};
    const FakeCustomEvent = class {
      constructor(
        public type: string,
        opts?: { detail?: unknown },
      ) {
        this.detail = opts?.detail;
      }
      detail: unknown;
    };

    new Function("globalThis", "window", "CustomEvent", code)(
      fakeGlobal,
      fakeWindow,
      FakeCustomEvent,
    );

    const midnight = fakeGlobal.midnight as Record<string, {
      rdns: string;
      name: string;
      apiVersion: string;
      connect(networkId: string): Promise<{
        getUnshieldedAddress(): Promise<{ unshieldedAddress: string }>;
        getUnshieldedBalances(): Promise<Record<string, bigint>>;
      }>;
    }>;

    expect(midnight.moonproof).toBeDefined();
    expect(midnight.moonproof.rdns).toBe("com.moonproof.wallet");
    expect(midnight.moonproof.apiVersion).toBe("4.1.0");
    expect(announced).toBeTruthy();

    const api = await midnight.moonproof.connect("preview");
    expect((await api.getUnshieldedAddress()).unshieldedAddress).toBe("mn_addr_preview1exttest");
    const bals = await api.getUnshieldedBalances();
    expect(bals["0".repeat(64)]).toBe(42_000_000n);
  });

  test("content.js is a lean RPC bridge without DOM input mutation", () => {
    const src = readFileSync(join(extRoot, "content.js"), "utf8");
    expect(src).toContain("MOONPROOF_EXT_REQ_V1");
    expect(src).toContain("MOONPROOF_RPC");
    expect(src).not.toContain("focusin");
    expect(src).not.toContain("fillInputElement");
  });
});
