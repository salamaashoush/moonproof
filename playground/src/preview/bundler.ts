import * as esbuild from "esbuild-wasm/esm/browser.js";
import esbuildWasmUrl from "esbuild-wasm/esbuild.wasm?url";

import type { Files } from "../compact/protocol.ts";

let initPromise: Promise<void> | undefined;

interface GlobalEsbuild {
  __MOONPROOF_ESBUILD_STOP__?: () => Promise<void> | void;
}

export function disposePreviewBundler(): void {
  initPromise = undefined;
  const g = globalThis as GlobalEsbuild;
  const stop = g.__MOONPROOF_ESBUILD_STOP__;
  g.__MOONPROOF_ESBUILD_STOP__ = undefined;
  if (stop) {
    try {
      void stop();
    } catch {
      // Ignore already-stopped worker
    }
  }
}

function ensureEsbuild(): Promise<void> {
  if (!initPromise) {
    disposePreviewBundler();
    const g = globalThis as GlobalEsbuild;
    initPromise = esbuild
      .initialize({
        wasmURL: esbuildWasmUrl,
        worker: true,
      })
      .then(() => {
        g.__MOONPROOF_ESBUILD_STOP__ = () => esbuild.stop();
      })
      .catch((err) => {
        initPromise = undefined;
        throw err;
      });
  }
  return initPromise;
}

function resolveVfsPath(fromDir: string, spec: string, files: Files): string | undefined {
  const baseParts = fromDir ? fromDir.split("/").filter(Boolean) : [];
  const specParts = spec.split("/");
  const combined = spec.startsWith("/") ? [] : [...baseParts];
  for (const part of specParts) {
    if (!part || part === ".") continue;
    if (part === "..") combined.pop();
    else combined.push(part);
  }
  const normalized = combined.join("/");
  const candidates = [
    normalized,
    `${normalized}.ts`,
    `${normalized}.tsx`,
    `${normalized}.js`,
    `${normalized}.jsx`,
    `${normalized}.json`,
    `${normalized}/index.ts`,
    `${normalized}/index.tsx`,
    `${normalized}/index.js`,
  ];
  return candidates.find((c) => typeof files[c] === "string");
}

function loaderFor(path: string): esbuild.Loader {
  if (path.endsWith(".tsx")) return "tsx";
  if (path.endsWith(".ts")) return "ts";
  if (path.endsWith(".jsx")) return "jsx";
  if (path.endsWith(".json")) return "json";
  if (path.endsWith(".css")) return "css";
  return "js";
}

const REACT_SHIM = `export default globalThis.__MOONPROOF_REACT__;
export const {
  useState, useEffect, useMemo, useCallback, useRef, useContext, createContext,
  useSyncExternalStore, Fragment, createElement
} = globalThis.__MOONPROOF_REACT__;`;

const JSX_RUNTIME_SHIM = `export const { jsx, jsxs, Fragment } = globalThis.__MOONPROOF_JSX_RUNTIME__;`;

const MOONPROOF_NODE_SHIM = `export const {
  NIGHT, Artifact, Contract, Receipt, Chain, load, simulator, connect
} = globalThis.__MOONPROOF_NODE_MOD__;`;

const MOONPROOF_SDK_SHIM = `export const {
  connectWallet, moonproofMidnightProvider, MidnightWalletRegistry,
  announceMidnightProvider, discoverMidnightProviders,
  injectedWalletAdapter, laceWalletAdapter, loopbackWalletAdapter,
  formatNightAmount, formatDustAmount
} = globalThis.__MOONPROOF_SDK_MOD__;`;

const MOONPROOF_WALLET_UI_SHIM = `export const {
  mountConnectDialog, mountAccountPicker, WALLET_THEME_PRESETS,
  createWalletTheme, buildWalletThemeCss
} = globalThis.__MOONPROOF_WALLET_UI_MOD__;`;

const MOONPROOF_REACT_SHIM = `export const {
  MoonproofProvider, useMoonproof, useWallet, useWallets, useBalances,
  ConnectButton, ConnectModal
} = globalThis.__MOONPROOF_REACT_MOD__;`;

const MOONPROOF_TEST_SHIM = `export const {
  test, describe, it, expect, beforeEach, afterEach, beforeAll, afterAll, NIGHT
} = globalThis.__MOONPROOF_TEST_MOD__;
export default globalThis.__MOONPROOF_TEST_MOD__.test;`;

/** Bundle a workspace React dApp (`src/App.tsx`) using real `@moonproof/node` & `@moonproof/sdk` imports. */
export async function bundleWorkspaceApp(entry: string, files: Files): Promise<string> {
  await ensureEsbuild();

  const plugin: esbuild.Plugin = {
    name: "moonproof-preview-vfs",
    setup(build) {
      build.onResolve({ filter: /.*/ }, (args) => {
        if (args.path === "react") return { path: "react", namespace: "shim" };
        if (args.path === "react/jsx-runtime" || args.path === "react/jsx-dev-runtime") {
          return { path: "react/jsx-runtime", namespace: "shim" };
        }
        if (args.path === "@moonproof/wasm" || args.path === "@moonproof/node") {
          return { path: "@moonproof/wasm", namespace: "shim" };
        }
        if (
          args.path === "@moonproof/wallet" ||
          args.path === "@moonproof/sdk" ||
          args.path === "@moonproof/sdk/wallet" ||
          args.path === "@moonproof/sdk/wallet/browser" ||
          args.path === "@moonproof/midnight-js-provider"
        ) {
          return { path: "@moonproof/wallet", namespace: "shim" };
        }
        if (args.path === "@moonproof/wallet-ui" || args.path === "@moonproof/wallet-ui/elements") {
          return { path: "@moonproof/wallet-ui", namespace: "shim" };
        }
        if (args.path === "@moonproof/react") {
          return { path: "@moonproof/react", namespace: "shim" };
        }
        if (args.kind === "entry-point") {
          return { path: args.path, namespace: "vfs" };
        }
        if (args.path.startsWith(".") || args.path.startsWith("/")) {
          const fromDir = args.importer.includes("/")
            ? args.importer.slice(0, args.importer.lastIndexOf("/"))
            : "";
          const resolved = resolveVfsPath(fromDir, args.path, files);
          if (resolved) return { path: resolved, namespace: "vfs" };
        }
        return {
          errors: [{ text: `Unresolved import "${args.path}" in workspace app.` }],
        };
      });

      build.onLoad({ filter: /.*/, namespace: "shim" }, (args) => {
        if (args.path === "react") return { contents: REACT_SHIM, loader: "js" };
        if (args.path === "react/jsx-runtime") return { contents: JSX_RUNTIME_SHIM, loader: "js" };
        if (args.path === "@moonproof/wasm") return { contents: MOONPROOF_NODE_SHIM, loader: "js" };
        if (args.path === "@moonproof/wallet-ui") {
          return { contents: MOONPROOF_WALLET_UI_SHIM, loader: "js" };
        }
        if (args.path === "@moonproof/react") {
          return { contents: MOONPROOF_REACT_SHIM, loader: "js" };
        }
        return { contents: MOONPROOF_SDK_SHIM, loader: "js" };
      });

      build.onLoad({ filter: /.*/, namespace: "vfs" }, (args) => {
        const contents = files[args.path];
        if (typeof contents !== "string") {
          return { errors: [{ text: `File not found in workspace: ${args.path}` }] };
        }
        return { contents, loader: loaderFor(args.path) };
      });
    },
  };

  const result = await esbuild.build({
    entryPoints: [entry],
    bundle: true,
    write: false,
    format: "iife",
    globalName: "__MOONPROOF_APP_EXPORTS__",
    jsx: "automatic",
    target: "es2022",
    plugins: [plugin],
  });

  const code = result.outputFiles?.[0]?.text;
  if (!code) throw new Error("esbuild produced empty output for preview app");
  return `${code}\nreturn __MOONPROOF_APP_EXPORTS__;`;
}

/** Bundle a workspace `tests/*.test.ts` file using real `@moonproof/node/test` & `@moonproof/node` imports. */
export async function bundleTsTest(entry: string, files: Files): Promise<string> {
  await ensureEsbuild();

  const plugin: esbuild.Plugin = {
    name: "moonproof-test-vfs",
    setup(build) {
      build.onResolve({ filter: /.*/ }, (args) => {
        if (
          args.path === "@moonproof/test" ||
          args.path === "@moonproof/node/test" ||
          args.path === "vitest" ||
          args.path === "bun:test"
        ) {
          return { path: "@moonproof/test", namespace: "shim" };
        }
        if (args.path === "@moonproof/wasm" || args.path === "@moonproof/node") {
          return { path: "@moonproof/wasm", namespace: "shim" };
        }
        if (
          args.path === "@moonproof/wallet" ||
          args.path === "@moonproof/sdk" ||
          args.path === "@moonproof/sdk/wallet" ||
          args.path === "@moonproof/sdk/wallet/browser" ||
          args.path === "@moonproof/midnight-js-provider"
        ) {
          return { path: "@moonproof/wallet", namespace: "shim" };
        }
        if (args.path === "@moonproof/wallet-ui" || args.path === "@moonproof/wallet-ui/elements") {
          return { path: "@moonproof/wallet-ui", namespace: "shim" };
        }
        if (args.path === "@moonproof/react") {
          return { path: "@moonproof/react", namespace: "shim" };
        }
        if (args.kind === "entry-point") {
          return { path: args.path, namespace: "vfs" };
        }
        if (args.path.startsWith(".") || args.path.startsWith("/")) {
          const fromDir = args.importer.includes("/")
            ? args.importer.slice(0, args.importer.lastIndexOf("/"))
            : "";
          const resolved = resolveVfsPath(fromDir, args.path, files);
          if (resolved) return { path: resolved, namespace: "vfs" };
        }
        return {
          errors: [{ text: `Unresolved test import "${args.path}".` }],
        };
      });

      build.onLoad({ filter: /.*/, namespace: "shim" }, (args) => {
        if (args.path === "@moonproof/wasm") return { contents: MOONPROOF_NODE_SHIM, loader: "js" };
        if (args.path === "@moonproof/wallet") return { contents: MOONPROOF_SDK_SHIM, loader: "js" };
        return { contents: MOONPROOF_TEST_SHIM, loader: "js" };
      });

      build.onLoad({ filter: /.*/, namespace: "vfs" }, (args) => {
        const contents = files[args.path];
        if (typeof contents !== "string") {
          return { errors: [{ text: `File not found in workspace: ${args.path}` }] };
        }
        return { contents, loader: loaderFor(args.path) };
      });
    },
  };

  const result = await esbuild.build({
    entryPoints: [entry],
    bundle: true,
    write: false,
    format: "iife",
    target: "es2022",
    plugins: [plugin],
  });

  const code = result.outputFiles?.[0]?.text;
  if (!code) throw new Error("esbuild produced empty output for test file");
  return code;
}
