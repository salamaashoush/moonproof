import { defineConfig } from "vite";

export default defineConfig({
  // Serves `examples/bboard/zk/bboard/...` at `/bboard/...` in both dev and
  // build without duplicating proving keys into the web directory.
  publicDir: "../zk",
  optimizeDeps: {
    // Keep `@moonproof/node` out of pre-bundling so its relative `new URL(..., import.meta.url)`
    // WASM fetch resolves straight to `wasm/moonproof_node_bg.wasm`.
    exclude: ["@moonproof/node"],
  },
  build: {
    target: "esnext",
  },
  server: {
    port: 5173,
    fs: {
      // Allow Vite to serve `@moonproof/node`'s local `wasm/` files from the monorepo.
      allow: ["../../.."],
    },
  },
});
