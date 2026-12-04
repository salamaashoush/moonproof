import { cpSync, existsSync, mkdirSync, readFileSync, statSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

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

export default defineConfig({
  base: process.env.PLAYGROUND_BASE_PATH ?? "/",
  plugins: [
    barq({
      linked: "../../barq",
      boot: { workbench: "moonproof-playground", label: "Loading the Moonproof playground" },
    }) as unknown as PluginOption,
    serveContractArtifacts(),
  ],
  server: {
    fs: {
      // The workspace packages and the contract fixtures.
      allow: [REPO_ROOT],
    },
  },
  optimizeDeps: {
    // Keep wasm loaders unbundled so `new URL("./*.wasm", import.meta.url)` resolves cleanly.
    exclude: ["esbuild-wasm"],
  },
  resolve: {
    alias: {
      "@moonproof/wasm": path.join(REPO_ROOT, "packages/wasm/dist/index.js"),
      "@moonproof/wallet": path.join(REPO_ROOT, "packages/wallet/dist/index.js"),
      "@moonproof/sdk/wallet": path.join(REPO_ROOT, "packages/wallet/dist/index.js"),
      "@moonproof/wallet-ui": path.join(REPO_ROOT, "packages/wallet-ui/src/index.ts"),
      "@moonproof/react": path.join(REPO_ROOT, "packages/react/dist/index.js"),
    },
    // The aliased workspace packages and the page share one React.
    dedupe: ["react", "react-dom"],
  },
  worker: { format: "es" },
  build: {
    target: "es2022",
  },
});
