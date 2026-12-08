import { cpSync, existsSync, mkdirSync, readdirSync, readFileSync, statSync } from "node:fs";
import { createRequire } from "node:module";
import path from "node:path";
import { fileURLToPath } from "node:url";

const require = createRequire(import.meta.url);

import { type PreviewOrigin, servePreviewOrigin } from "@barqjs/arc-playground/origin";
import barq from "@barqjs/vite";
import { defineConfig, type PluginOption } from "vite";

const REPO_ROOT = fileURLToPath(new URL("..", import.meta.url));
const FIXTURES_ROOT = path.join(REPO_ROOT, "crates", "test-fixtures", "contracts");

const ARTIFACT_MIME: Record<string, string> = {
  ".mpir": "application/octet-stream",
  ".cbor": "application/octet-stream",
  ".verifier": "application/octet-stream",
  ".prover": "application/octet-stream",
  ".bzkir": "application/octet-stream",
  ".zkir": "application/json; charset=utf-8",
  ".json": "application/json; charset=utf-8",
  ".compact": "text/plain; charset=utf-8",
};

const SERVED_CONTRACTS = [
  "counter",
  "registry",
  "timelock",
  "members",
  "mint",
  "vault",
  "adder",
  "adder_caller",
  "schnorr_gate",
  "predicate_registry",
];

/**
 * Serves real compiled Midnight contract artifacts (`contract.mpir`,
 * `keys/*.verifier`, `keys/*.prover`, `zkir/*.bzkir`) at `/contracts/<name>/...`
 * so `@moonproof/node/browser`'s `load("/contracts/counter")` and
 * `HttpZkConfigProvider` work identically in dev and production builds.
 */
function serveContractArtifacts(): PluginOption {
  return {
    name: "moonproof:serve-contract-artifacts",
    configureServer(server) {
      server.middlewares.use("/contracts/", (req, res, next) => {
        const raw = (req.url ?? "").split("?")[0] ?? "";
        const rel = decodeURIComponent(raw).replace(/^\/+/, "");
        if (!rel) return next();
        const full = path.resolve(FIXTURES_ROOT, rel);
        if (!full.startsWith(FIXTURES_ROOT) || !existsSync(full) || !statSync(full).isFile()) {
          return next();
        }
        const ext = path.extname(full);
        res.setHeader("Content-Type", ARTIFACT_MIME[ext] ?? "application/octet-stream");
        res.setHeader("Cache-Control", "no-cache");
        res.end(readFileSync(full));
      });
    },
    writeBundle(options) {
      const outDir = options.dir ? path.resolve(options.dir) : path.resolve("dist");
      for (const name of SERVED_CONTRACTS) {
        const src = path.join(FIXTURES_ROOT, name);
        if (!existsSync(src)) continue;
        const dst = path.join(outDir, "contracts", name);
        mkdirSync(dst, { recursive: true });
        for (const sub of ["contract.mpir", "keys", "zkir"]) {
          const from = path.join(src, sub);
          if (existsSync(from)) {
            cpSync(from, path.join(dst, sub), { recursive: true });
          }
        }
      }
    },
  };
}

const HOST_PACKAGES = "virtual:moonproof/host-packages";
const TYPE_LIBS = "virtual:moonproof/type-libs";

/** Every file under `folder` whose name `keep` accepts, by its path from `folder`. */
function filesUnder(folder: string, keep: (name: string) => boolean): Record<string, string> {
  const out: Record<string, string> = {};
  for (const entry of readdirSync(folder, { recursive: true, withFileTypes: true })) {
    if (!entry.isFile() || !keep(entry.name)) continue;
    const full = path.join(entry.parentPath, entry.name);
    out[path.relative(folder, full).split(path.sep).join("/")] = readFileSync(full, "utf8");
  }
  return out;
}

/**
 * The `@moonproof/*` packages the dApp preview installs from the playground,
 * as text by package and path: the wallet and React bindings as built in this
 * repository, and the preview's `@moonproof/wasm` sources. A module of its own
 * rather than `import.meta.glob` with `?raw`, whose query Vite's bundled dev
 * mode drops, which loads the packages into the playground's page instead.
 */
function hostPackages(): PluginOption {
  const resolved = `\0${HOST_PACKAGES}`;
  const built = (name: string) => path.join(REPO_ROOT, "packages", name);
  const shipped = (file: string) => file.endsWith(".js") || file.endsWith(".css");
  return {
    name: "moonproof:host-packages",
    resolveId: (id) => (id === HOST_PACKAGES ? resolved : undefined),
    load(id) {
      if (id !== resolved) return undefined;
      const packages: Record<string, Record<string, string>> = {};
      for (const name of ["react", "wallet", "wallet-ui"]) {
        const files: Record<string, string> = {};
        for (const [file, text] of Object.entries(filesUnder(path.join(built(name), "dist"), shipped))) {
          files[`dist/${file}`] = text;
          this.addWatchFile(path.join(built(name), "dist", file));
        }
        files["package.json"] = readFileSync(path.join(built(name), "package.json"), "utf8");
        packages[name] = files;
      }
      const compact = fileURLToPath(new URL("src/compact/", import.meta.url));
      packages.wasm = {
        "package.json": readFileSync(path.join(built("wasm"), "package.json"), "utf8"),
        "preview-sdk.ts": readFileSync(path.join(compact, "preview-sdk.ts"), "utf8"),
        "moonproof-shim.ts": readFileSync(path.join(compact, "moonproof-shim.ts"), "utf8"),
      };
      for (const file of ["preview-sdk.ts", "moonproof-shim.ts"]) {
        this.addWatchFile(path.join(compact, file));
      }
      return `export default ${JSON.stringify(packages)};`;
    },
  };
}

/**
 * The type declarations the editor's TypeScript reads for the packages a
 * project `moonproof init` makes imports, each as an installed package would
 * lay them out (`node_modules/@moonproof/wasm/package.json` and its
 * `.d.ts`): the `@moonproof/*` packages as built in this repo, React's
 * types and `vite/client` from the playground's own `node_modules`.
 */
function typeLibs(): PluginOption {
  const resolved = `\0${TYPE_LIBS}`;
  const ours = (name: string) => path.join(REPO_ROOT, "packages", name);
  const installed = (name: string) => path.join(path.dirname(fileURLToPath(import.meta.url)), "node_modules", name);
  // Each package's folder and where in it its declarations are: "." for its top level only.
  const PACKAGES: readonly (readonly [string, string, readonly string[]])[] = [
    ["@moonproof/wasm", ours("wasm"), ["dist"]],
    ["@moonproof/react", ours("react"), ["dist"]],
    ["@moonproof/wallet", ours("wallet"), ["dist"]],
    ["@moonproof/wallet-ui", ours("wallet-ui"), ["dist"]],
    ["@moonproof/node", ours("node"), ["."]],
    ["@moonproof/vm", ours("vm"), ["."]],
    ["@moonproof/test", ours("test"), ["."]],
    ["@types/react", installed("@types/react"), [".", "ts5.0"]],
    ["@types/react-dom", installed("@types/react-dom"), ["."]],
    ["csstype", installed("csstype"), ["."]],
    ["vite", installed("vite"), [".", "types"]],
  ];
  return {
    name: "moonproof:type-libs",
    resolveId: (id) => (id === TYPE_LIBS ? resolved : undefined),
    load(id) {
      if (id !== resolved) return undefined;
      const libs: Record<string, string> = {};
      for (const [name, folder, roots] of PACKAGES) {
        const manifest = path.join(folder, "package.json");
        libs[`node_modules/${name}/package.json`] = readFileSync(manifest, "utf8");
        this.addWatchFile(manifest);
        for (const root of roots) {
          const base = path.join(folder, root);
          if (!existsSync(base)) continue;
          const entries = readdirSync(base, { recursive: root !== ".", withFileTypes: true });
          for (const entry of entries) {
            if (!entry.isFile() || !entry.name.endsWith(".d.ts")) continue;
            const full = path.join(entry.parentPath, entry.name);
            libs[`node_modules/${name}/${path.relative(folder, full).split(path.sep).join("/")}`] = readFileSync(full, "utf8");
            this.addWatchFile(full);
          }
        }
      }
      const clientDts = path.join(REPO_ROOT, "packages", "unplugin", "src", "client.d.ts");
      if (existsSync(clientDts)) {
        libs["node_modules/@moonproof/unplugin-client-globals.d.ts"] = readFileSync(clientDts, "utf8");
        this.addWatchFile(clientDts);
      }
      return `export default ${JSON.stringify(libs)};`;
    },
  };
}

/**
 * The dApp preview's own origin: beside the dev server, on a free port of
 * `127.0.0.1` while the playground is on `localhost`, so the two share neither
 * origin nor cookies. A build reads it from `PLAYGROUND_PREVIEW_ORIGIN`, where
 * `previewOriginFiles()` of `@barqjs/arc-playground/origin` are deployed; without
 * one, `@barqjs/arc-playground` falls back to strict opaque-origin `srcdoc` mode
 * using the self-hosted `esbuild.wasm`.
 */
function previewOrigin(): PluginOption {
  let origin: PreviewOrigin | undefined;
  return {
    name: "moonproof:preview-origin",
    async config(_config, env) {
      if (env.command === "serve") origin = await servePreviewOrigin();
      const served = origin?.origin ?? process.env.PLAYGROUND_PREVIEW_ORIGIN ?? "";
      return { define: { "import.meta.env.VITE_PREVIEW_ORIGIN": JSON.stringify(served) } };
    },
    configureServer(server) {
      server.httpServer?.once("close", () => void origin?.close());
    },
  };
}

/**
 * Serves and emits `esbuild.wasm` at `<base>/esbuild.wasm` so single-origin
 * `srcdoc` previews (such as GitHub Pages) compile TypeScript/JSX without
 * depending on a third-party CDN.
 */
function selfHostedEsbuildWasm(): PluginOption {
  const wasmPath = require.resolve("esbuild-wasm/esbuild.wasm");
  return {
    name: "moonproof:esbuild-wasm",
    configureServer(server) {
      server.middlewares.use("/esbuild.wasm", (_req, res) => {
        res.setHeader("Content-Type", "application/wasm");
        res.setHeader("Cache-Control", "public, max-age=31536000, immutable");
        res.end(readFileSync(wasmPath));
      });
    },
    generateBundle() {
      this.emitFile({
        type: "asset",
        fileName: "esbuild.wasm",
        source: readFileSync(wasmPath),
      });
    },
  };
}

/**
 * `@moonproof/wallet-ui` is aliased to its workspace source outside
 * `playground/`, where `@barqjs/*` are optional peer deps. Route its
 * `@barqjs/*` imports through the playground's `node_modules` so Vite
 * resolves the installed packages instead of optional-peer stubs.
 */
function resolveWorkspaceBarq(): PluginOption {
  const importer = path.join(REPO_ROOT, "playground/src/main.tsx");
  const walletUiDir = path.join(REPO_ROOT, "packages/wallet-ui/");
  return {
    name: "moonproof:resolve-workspace-barq",
    enforce: "pre",
    resolveId(source, from, opts) {
      if (!from || !from.startsWith(walletUiDir) || !source.startsWith("@barqjs/")) {
        return null;
      }
      return this.resolve(source, importer, { ...opts, skipSelf: true });
    },
  };
}

export default defineConfig({
  base: process.env.PLAYGROUND_BASE_PATH ?? "/",
  plugins: [
    resolveWorkspaceBarq(),
    barq({
      boot: { workbench: "moonproof-playground", label: "Loading the Moonproof playground" },
    }) as unknown as PluginOption,
    serveContractArtifacts(),
    previewOrigin(),
    selfHostedEsbuildWasm(),
    hostPackages(),
    typeLibs(),
  ],
  optimizeDeps: {
    exclude: ["@wterm/dom", "esbuild-wasm"],
  },
  server: {
    fs: {
      // The workspace packages and the contract fixtures.
      allow: [REPO_ROOT],
    },
  },
  resolve: {
    alias: {
      "@moonproof/wasm": path.join(REPO_ROOT, "packages/wasm/dist/index.js"),
      "@moonproof/wallet": path.join(REPO_ROOT, "packages/wallet/dist/index.js"),
      "@moonproof/sdk/wallet": path.join(REPO_ROOT, "packages/wallet/dist/index.js"),
      "@moonproof/wallet-ui": path.join(REPO_ROOT, "packages/wallet-ui/src/index.ts"),
    },
  },
  worker: { format: "es" },
  build: {
    target: "es2022",
  },
});
