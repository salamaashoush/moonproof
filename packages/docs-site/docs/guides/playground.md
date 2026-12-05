---
title: Browser Web Playground IDE
description: Prototype, audit, profile, test, and deploy Midnight Compact contracts directly in the browser with Moonproof's WebAssembly IDE and live React dApp preview.
---

# Browser Web Playground IDE

:::tip Launch live in your browser
Open the hosted static WebAssembly IDE directly at <a href="/playground/" target="_blank" rel="noopener noreferrer"><strong>Launch Moonproof Playground ↗</strong></a> (no install or Docker required).
:::

The Moonproof Web Playground (`playground/` backed by `crates/playground-wasm`) runs the Midnight Compact toolchain directly in the browser via WebAssembly. You can write Compact contracts, inspect Ledger 9 state, run static and dynamic privacy audits, profile Halo2 ZKIR budgets, execute TypeScript test suites, preview live React dApps, and deploy to live Midnight networks with zero Docker or CLI setup.

![Moonproof Web Playground IDE showing Compact Monaco editor, live dApp preview, privacy audit, and Halo2 ZKIR profile](/images/playground-ide.png)

## Architecture: Three Dedicated Web Workers

To keep Monaco editing and live React previews responsive during simulation, analysis, and chain sync, the Playground isolates all heavy computation across three Web Workers:

```mermaid
flowchart LR
  subgraph Main ["Browser Main Thread"]
    direction TB
    ED["Monaco Editor\nCompact Syntax · CodeLens · Hover"]
    PRV["esbuild-wasm React dApp Preview\nLive Workspace Bundler & SDK Shims"]
    PAN["Audit / Console / Trace UI\nInspector · REPL · SARIF & LCOV"]
  end

  subgraph Workers ["Dedicated Web Workers (postMessage)"]
    direction TB
    SW["session.worker.ts\nLedger 9 WASM Simulator\nAudit · ZKIR Profile · 9-Lang Codegen"]
    LW["lsp.worker.ts\nCompact LSP JSON-RPC\nCompletions · Symbols · Inline MP001"]
    WW["wallet.worker.ts\nOff-Main-Thread @moonproof/wasm\nLive Sync · DUST Fees · ZK Proving"]
  end

  ED <-->|"JSON-RPC 2.0"| LW
  ED -->|"Deploy / Call"| SW
  PRV <-->|"Local Sim RPC"| SW
  PRV <-->|"Live Network RPC"| WW
  PAN <-->|"Audit / Trace / REPL"| SW

  class ED,PRV,PAN mpIndigo
  class SW mpTeal
  class LW mpViolet
  class WW mpSlate
```

| Worker | Backing Module | Responsibilities |
| --- | --- | --- |
| `session.worker.ts` | `moonproof-playground-wasm` (`Playground`) | In-browser Ledger 9 simulation, snapshots, time travel, `MP001`–`MP005` static taint analysis, `MP001-DYNAMIC` runtime leak checks, Halo2 ZKIR v2/v3 profiling, deep IR coverage, 9-language SDK codegen, and stock `compactc` `index.js` lifting. |
| `lsp.worker.ts` | `moonproof-playground-wasm` (`LanguageServer`) | JSON-RPC 2.0 Compact LSP over `postMessage`: Monaco hover tooltips (with ZKIR `k`/rows), completions, go-to-definition, document symbols, CodeLens (`▶ Call <circuit>` and `k`/rows/`⚠ k-cliff`), quick fixes, document formatting, and live inline `MP001`/`MP004` diagnostics. |
| `wallet.worker.ts` | `@moonproof/wasm` (`ConnectedWallet`, `connect`, `load`) | Off-main-thread live Midnight Indexer syncing, DUST fee balancing, ZK transaction proving, and remote contract deploy/join/call so folding hundreds of thousands of blocks never freezes the UI. |

## Built-in Example Workspaces

Nine example workspaces are bundled in `playground/src/examples/index.ts`; each compiles when it opens:

| Example Workspace | Category | Contracts & Files | Highlights |
| --- | --- | --- | --- |
| **Counter + Live React dApp** | Starter | `contracts/counter.compact`, `src/App.tsx`, `tests/counter.test.ts` | Stateful `Counter` with a side-by-side `@moonproof/wasm` + `@moonproof/react` dApp, test suite, and Halo2 ZKIR profile. |
| **Privacy Audit Lab (MP001)** | Privacy & Audit | `contracts/registry.compact`, `tests/registry.test.ts` | Demonstrates static `MP001`–`MP005` taint findings and dynamic `expect(receipt).toExpose(secret)` witness leak detection. |
| **Timelock & Time Travel** | Starter | `contracts/timelock.compact`, `tests/timelock.test.ts` | Constructor arguments, witness initialization, and `blockTimeGte` assertions verified with `chain.advance()` and `toRevert()`. |
| **ZK Predicate Registry (12 Circuits)** | ZK Cryptography | `contracts/predicate_registry.compact`, `tests/predicate_registry.test.ts` | Multi-circuit identity attestation contract (age, KYC, nationality, residency, personhood) showcasing ZKIR `k`/row profiling and 9-language codegen. |
| **MerkleTree Membership** | ZK Cryptography | `contracts/members.compact`, `tests/members.test.ts` | Anonymous set membership using `MerkleTree<10, Bytes<32>>` and `MerkleTreePath` verification. |
| **Shielded Token Mint (ZSwap)** | ZSwap & DeFi | `contracts/mint.compact` | Mints shielded ZSwap coins with per-contract color derivation using `mintShieldedToken`. |
| **Shielded Coin Vault** | ZSwap & DeFi | `contracts/vault.compact` | Contract-owned shielded custody using `receiveShielded` and `sendShielded` with `QualifiedShieldedCoinInfo`. |
| **Cross-Contract Composition** | Advanced | `contracts/adder_caller.compact`, `contracts/adder.compact` | Multi-contract workspace pairing caller and callee contracts for deployment and typed SDK inspection. |
| **Schnorr Signature Gate** | ZK Cryptography | `contracts/schnorr_gate.compact` | Verifies elliptic-curve Schnorr signatures inside a Compact circuit before updating state. |

## Workbench Layout & Interactive Panels

### Six Sidebar Views

| View | Shortcut | Purpose |
| --- | --- | --- |
| **Explorer** | `⇧⌘E` | Virtual workspace file tree for `.compact` contracts, `moonproof.toml`, `src/App.tsx`, and `tests/*.test.ts`. |
| **Contracts** | `⇧⌘M` | Lists compiled contracts and deployed instances; click any entry to open the 5-tab Contract Inspector. |
| **Deploy & Network** | `⇧⌘D` | Schema-driven constructor forms, initial private state and witness overrides, Simulator Clock (`+1h`, `+1d`, `+1 Block`) and named snapshots (`Snap` / `Revert`), drag-and-drop WASM artifact lifter, remote Blockfrost `project_id` input, ZK Proof Server switcher (`Local :6300`, `Remote`, `Custom`), Join-by-address, and live GraphQL `contractAction` queries. |
| **Tests** | — | Discovers workspace `*.test.ts` suites and runs them in-browser via `esbuild-wasm` against `@moonproof/test` (supporting `expect().toRevert()` and `expect().toExpose()`). |
| **Wallet** | `⇧⌘K` | The playground's built-in dev wallet, which a dApp in the preview reaches as **Playground Dev Wallet** on `window.midnight`. **Local Simulator:** five pre-funded accounts (`alice` to `eve`, each with `1,000,000` NIGHT and `10,000` DUST), Fund and NIGHT transfers. **Midnight networks:** the dev wallet's own keys (the local harness's genesis seed, a BIP-39 recovery phrase or an HD seed), synced in `wallet.worker.ts`. Browser extensions such as Lace Midnight connect beside it. |
| **Search** | `⇧⌘F` | Full-text search across all virtual workspace files with click-to-jump into Monaco. |

:::tip
The Playground compiles Compact with the real toolchain. A Linux machine ([unkernel](https://unkernel.dev/): Linux compiled to WebAssembly) boots in the page on the first build and runs the `moonproof` CLI and the official compactc, so a build is `moonproof build --skip-zk` on the workspace's files. compactc's errors land in **Problems**, and the built `contract.mpir` and ZKIR load into the simulator. New projects come from `moonproof init`'s templates. Proving keys are not generated in the page, because key generation in the emulated machine takes minutes. The first build downloads about 40 MiB of the machine's disks, read on demand.
:::

### Five-Tab Contract Inspector

Opening any contract from **Contracts**, **Deploy & Network**, or an editor CodeLens opens a dedicated inspector tab with five sections:

1. **Circuits:** Lists exported circuits with schema-driven argument fields and JSON witness overrides. Run **Simulate** (dry-run without mutating state) or **Call** as the active account to view return values, live before/after ledger diffs, `MP001-DYNAMIC` witness leak alerts, and Halo2 `k`/rows badges.
2. **Ledger ADTs:** Live decoded view of on-chain ledger fields (`Counter`, `Map`, `Set`, `MerkleTree`, and custom structs).
3. **Private State:** Inspect and edit per-account JSON private state for the deployed contract.
4. **9-Lang SDK:** Generates and displays typed client bindings in a read-only Monaco viewer across all 9 languages (TypeScript, Rust, Python, Go, Kotlin, Swift, C#, Ruby, Dart) with one-click **Copy** and **Download**.
5. **Audit & Profile:** Contract-scoped view of privacy findings, Halo2 ZKIR metrics, and IR coverage.

### Live Side-by-Side React dApp Preview

When a workspace contains `src/App.tsx` (such as **Counter + Live React dApp**), the Playground opens a live preview pane beside Monaco. `playground/src/preview/bundler.ts` compiles the app in-browser using `esbuild-wasm` and resolves live shims for:

- `@moonproof/wasm`
- `@moonproof/wallet`
- `@moonproof/wallet-ui`
- `@moonproof/react`
- `@moonproof/sdk`
- `@moonproof/midnight-js-provider`

Switching the network selector in the top bar between **Local Simulator** and a live remote network routes the same React dApp code automatically without changing any imports.

### Six-Tab Bottom Panel (`⌘J`)

| Tab | Capabilities |
| --- | --- |
| **Audit & Profile** | Combines static `MP001`–`MP005` taint checks and dynamic `MP001-DYNAMIC` leak alerts with the Halo2 ZKIR circuit table (`k`, `rows / 2^k`, utilization bar, 85% `k-cliff` warnings, estimated DUST specks, top opcodes), IR coverage metrics, and one-click **Download SARIF** (SARIF 2.1.0) and **Download LCOV** buttons. |
| **Console** | Interactive `moonproof>` WASM REPL with starter chips and 16 commands (plus `:help`). |
| **Trace (`-vvv`)** | Structured execution trace events and full text trace for the latest or selected circuit call. |
| **Transactions** | Chronological history of deploys, simulations, and calls with status, `k`/rows badges, dynamic leak alerts, Trace links, and one-click **Re-run**. |
| **Problems** | Live diagnostics from `lsp.worker.ts` and static privacy auditing with click-to-jump file locations. |
| **Output** | Structured log stream for WASM bootstrap, GraphQL Indexer probes, proof server health checks, and remote transactions. |

![Live MP001 direct witness disclosure and MP005 unconstrained witness findings inside the Playground](/images/playground-audit.png)

#### Console REPL Commands

| Command | Action |
| --- | --- |
| `:deploy [contract] [argsJson]` | Deploy a compiled contract onto the local simulator |
| `:call <circuit> [argsJson]` | Execute a circuit on the active deployed contract |
| `:simulate <circuit> [argsJson]` | Dry-run a circuit without mutating simulator state |
| `:ledger [contract]` | Print live decoded ledger ADT state |
| `:audit [contract]` | Run static `MP001`–`MP005` privacy taint analysis |
| `:profile [contract]` | Run the Halo2 ZKIR `k`/rows/cliff and 5D budget profiler |
| `:coverage [contract]` | Display IR circuit, branch, assert, and ledger-op coverage |
| `:codegen <lang> [contract]` | Emit typed bindings (`ts`, `rust`, `py`, `go`, `kt`, `swift`, `cs`, `rb`, `dart`) |
| `:snapshot [label]` | Capture a full simulator state snapshot |
| `:revert <id>` | Restore simulator state to snapshot `#id` |
| `:warp <seconds>` | Advance the simulator block timestamp (time travel) |
| `:mine [blocks]` | Mine `N` simulator blocks |
| `:accounts` | List dev accounts and NIGHT/DUST balances |
| `:faucet [account]` | Credit `+100,000` NIGHT and `+5,000` DUST |
| `:test` | Run all workspace `*.test.ts` suites |
| `:reset` | Reset simulator deployments and block clock |
| `:help` | Show all console commands |

## Network Presets, Persistence & Sharing

The top-bar network switcher includes five built-in targets from `playground/src/compact/remote.ts`:

| Preset | Network ID | Indexer Endpoint | Proof Server Default | Auth / Notes |
| --- | --- | --- | --- | --- |
| **Local Simulator** | `undeployed` | In-browser WASM | Built-in simulator | Zero external dependencies; instant snapshots and time travel. |
| **Local Dev Harness** | `undeployed` | `http://127.0.0.1:8088/api/v4/graphql` | `http://127.0.0.1:6300` | Connects to a local node (`ws://127.0.0.1:9944`) and proof server. |
| **Midnight Preview** | `preview` | `https://indexer.preview.midnight.network/api/v4/graphql` | `https://proof-server.preview.midnight.network` | Public testnet with faucet link. |
| **Midnight Preprod** | `preprod` | `https://midnight-preprod.blockfrost.io/api/v0` | `https://proof-server.preprod.midnight.network` | Requires a Blockfrost `project_id` (stored in `sessionStorage`). |
| **Midnight Mainnet** | `mainnet` | `https://midnight-mainnet.blockfrost.io/api/v0` | `http://127.0.0.1:6300` | Requires a Blockfrost `project_id` and local or custom proof server. |

### Command Palette, Persistence & Export

- **Command Palette (`⌘K`):** Quick-access menu for deploying contracts, opening the Contract Inspector, running audit and profile, running tests, formatting and saving (`⌘S`), toggling the bottom panel (`⌘J`), switching networks, and switching examples.
- **IndexedDB Persistence:** Workspaces save locally into IndexedDB (`moonproof-playground-v1`) so edits persist across page reloads.
- **Pure-JS ZIP Export:** Packages all workspace files into a downloadable `.zip` archive using an inline CRC-32 builder with zero external archive dependencies.
- **URL-Encoded Workspace Sharing:** Serializes workspace files, entry path, and contract list into a shareable link under the `moonproof` URL state key.

## Running Locally & Embedding `moonproof-playground-wasm`

### Developing the Playground Locally

Run the Playground from the `playground/` directory using Bun:

```bash title="Shell"
cd playground
bun install

# 1. Build crates/playground-wasm into playground/src/wasm-pkg (requires wasm-pack + llvm-tools)
bun run wasm

# 2. Build the Linux machine's disks into public/linux/ (needs cargo-zigbuild
#    and e2fsprogs' mke2fs); rerun after changing the CLI
bun run linux:image
bun run linux:smoke   # scaffold, build, diagnostics and the LSP in the machine

# 3. Bundle the example contracts' sources (when updating the fixtures)
bun run bundle:examples

# 4. Start the Vite dev server
bun run dev

# Typecheck, production build, and preview
bun run typecheck
bun run build
bun run preview
```

### Embedding `moonproof-playground-wasm` Directly

You can embed the same WASM package (`crates/playground-wasm`) in custom documentation sites, tutorials, or Web Workers. It exports two stateful classes: `Playground` and `LanguageServer`.

| Class | Core Methods |
| --- | --- |
| `Playground` | `registerCborBase64`, `registerLifted`, `deploy`, `callCircuit`, `audit`, `profile`, `codegen`, `formatCompact`, `readLedger`, `readPrivateState`, `setPrivateState`, `coverage`, `snapshot`, `revertSnapshot`, `warp`, `mineBlocks`, `devAccounts`, `fundAccount`, `transferNight`, `generateMnemonic`, `validateMnemonic` |
| `LanguageServer` | `handle(jsonRpcMessage)` (returns outgoing JSON-RPC strings), `idle()` (flushes pending diagnostics) |

```ts title="worker-embed.ts"
import init, { LanguageServer, Playground } from "./wasm-pkg/moonproof_playground_wasm.js";

await init();

// 1. Register a contract (compiled MoonIr CBOR or lifted stock compactc index.js)
const pg = new Playground();
pg.registerCborBase64("counter", cborBase64, JSON.stringify({ increment: incrementZkir }));
// Or lift stock compactc output directly in WASM:
// pg.registerLifted("counter", indexJsText, contractInfoJson, typedIrText, JSON.stringify({ increment: incrementZkir }));

// 2. Deploy, simulate/call, audit, profile, and generate SDK bindings
const deployed = JSON.parse(pg.deploy("counter", "alice", "[]", "null", "{}"));
const outcome = JSON.parse(
  pg.callCircuit(deployed.address, "increment", "alice", "[]", null, null, false),
);
const audit = JSON.parse(pg.audit("counter"));
const profile = JSON.parse(pg.profile("counter"));
const rustSdk = JSON.parse(pg.codegen("counter", "rust"));
const formatted = pg.formatCompact(compactSource);

// 3. Drive the embedded Compact LSP over JSON-RPC 2.0
const lsp = new LanguageServer();
const responses = lsp.handle(
  JSON.stringify({ jsonrpc: "2.0", id: 1, method: "initialize", params: {} }),
);
const diagnostics = lsp.idle();
```

For desktop editors such as VS Code, Cursor, Zed, Neovim, and Helix, see [Editor Setup, Formatting & LSP](/guides/editor-and-lsp).
