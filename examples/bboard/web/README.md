# Bulletin Board Web UI

Browser Vite + TypeScript UI over `examples/bboard/contracts/bboard.compact`,
using `@moonproof/node`'s WebAssembly browser build and the `BboardShape`
types emitted by `moonproof codegen --lang ts`.

## Prerequisites

Build `@moonproof/node`'s WASM package once from the repo root:

```sh
cd packages/node && bun run build:wasm
```

## Run

```sh
cd examples/bboard/web
bun install
bun run dev
```

Open `http://localhost:5173` and choose a connection mode:

- **In-Page Simulator** — instant, offline execution in WebAssembly with no
  external services.
- **Moonproof Wallet** — connects via `window.midnight["moonproof"]` or the
  Moonproof Wallet desktop app's loopback bridge (`http://127.0.0.1:6301`).
- **Localdev Genesis Wallet** — connects directly to a local `moonproof dev`
  stack (`127.0.0.1:9944`, `127.0.0.1:8088`, `127.0.0.1:6300`), proves real ZK
  circuits via HTTP, and persists private state in `localStorage`.

## Regenerate contract bindings

```sh
moonproof codegen --lang ts --contract bboard --out web/src/contracts
```
