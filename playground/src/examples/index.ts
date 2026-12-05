import { BUNDLED_CONTRACTS } from "./bundled-artifacts.ts";

export interface ExampleWorkspace {
  readonly id: string;
  readonly name: string;
  readonly category: "Starter" | "Privacy & Audit" | "ZSwap & DeFi" | "ZK Cryptography" | "Advanced";
  readonly description: string;
  /** Primary file opened in Monaco on load. */
  readonly entry: string;
  /** Bundled compiled contract names to auto-register in the WASM simulator. */
  readonly contracts: readonly string[];
  /** Default contract to auto-deploy on workspace load. */
  readonly autoDeploy?: {
    readonly contract: string;
    readonly args?: readonly unknown[];
    readonly privateState?: unknown;
    readonly witnesses?: Readonly<Record<string, unknown>>;
  };
  /** Virtual workspace files (path -> UTF-8 source). */
  readonly files: Readonly<Record<string, string>>;
}

const COUNTER_SHAPE_TS = `// Generated contract shape matching \`moonproof codegen --lang ts\`
import type { ContractShape } from "@moonproof/wasm";

export interface CounterShape extends ContractShape {
  circuits: {
    increment: () => void;
  };
  ledger: {
    round: bigint;
  };
  witnesses: Record<string, never>;
  constructorArgs: undefined;
}
`;

const COUNTER_APP_TSX = `import React, { useEffect, useState } from "react";
import { connect, load, simulator, type Chain, type Contract } from "@moonproof/wasm";
import {
  ConnectButton,
  MoonproofProvider,
  useBalances,
  useWallet,
} from "@moonproof/react";
import { network } from "virtual:moonproof/network";
import type { CounterShape } from "./generated/counter";

interface TxEntry {
  id: number;
  circuit: string;
  round: string;
  block?: number;
  ms: number;
  ok: boolean;
  detail?: string;
}

function CounterDApp() {
  const {
    isConnected,
    isConnecting,
    transport,
    networkId,
    openConnectModal,
  } = useWallet();
  const { formattedNight, formattedDust } = useBalances();

  const [chain, setChain] = useState<Chain | null>(null);
  const [counter, setCounter] = useState<Contract<CounterShape> | null>(null);
  const [round, setRound] = useState<bigint | null>(null);
  const [joinAddr, setJoinAddr] = useState<string>("");
  const [copied, setCopied] = useState<string | null>(null);
  const [chainError, setChainError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [txs, setTxs] = useState<TxEntry[]>([]);

  const isSim = networkId === "simulator";

  const copyValue = (key: string, val: string) => {
    void navigator.clipboard?.writeText(val);
    setCopied(key);
    setTimeout(() => setCopied((cur) => (cur === key ? null : cur)), 1400);
  };

  useEffect(() => {
    let active = true;
    setChain(null);
    setCounter(null);
    setRound(null);
    setChainError(null);

    if (!isConnected || !transport) return;

    void (async () => {
      try {
        if (networkId === "simulator") {
          const t0 = performance.now();
          const sim = simulator();
          const artifact = await load<CounterShape>("/contracts/counter");
          const deployed = await sim.deploy(artifact);
          const initialRound = await deployed.ledger.round();
          if (!active) return;
          setChain(sim);
          setCounter(deployed);
          setRound(initialRound);
          setTxs([
            {
              id: Date.now(),
              circuit: "deploy()",
              round: initialRound.toString(),
              ms: Math.max(1, Math.round(performance.now() - t0)),
              ok: true,
              detail: \`0x\${deployed.address.slice(0, 10)}…\`,
            },
          ]);
        } else {
          const liveChain = await connect(transport);
          if (!active) return;
          setChain(liveChain);
        }
      } catch (err) {
        if (active) {
          setChainError(err instanceof Error ? err.message : String(err));
        }
      }
    })();

    return () => {
      active = false;
    };
  }, [isConnected, transport, networkId]);

  async function handleDeployLive() {
    if (!chain) return;
    setBusy(true);
    const t0 = performance.now();
    try {
      const artifact = await load<CounterShape>("/contracts/counter");
      const deployed = await chain.deploy(artifact);
      const current = await deployed.ledger.round();
      setCounter(deployed);
      setRound(current);
      setTxs((prev) => [
        {
          id: Date.now(),
          circuit: "deploy()",
          round: current.toString(),
          ms: Math.max(1, Math.round(performance.now() - t0)),
          ok: true,
          detail: \`0x\${deployed.address.slice(0, 10)}…\`,
        },
        ...prev.slice(0, 5),
      ]);
    } catch (err) {
      setTxs((prev) => [
        {
          id: Date.now(),
          circuit: "deploy()",
          round: "—",
          ms: Math.max(1, Math.round(performance.now() - t0)),
          ok: false,
          detail: err instanceof Error ? err.message : String(err),
        },
        ...prev.slice(0, 5),
      ]);
    } finally {
      setBusy(false);
    }
  }

  async function handleJoinLive() {
    if (!chain || !joinAddr.trim()) return;
    setBusy(true);
    const t0 = performance.now();
    try {
      const artifact = await load<CounterShape>("/contracts/counter");
      const joined = await chain.join(artifact, joinAddr.trim().replace(/^0x/i, ""));
      const current = await joined.ledger.round();
      setCounter(joined);
      setRound(current);
      setTxs((prev) => [
        {
          id: Date.now(),
          circuit: "join()",
          round: current.toString(),
          ms: Math.max(1, Math.round(performance.now() - t0)),
          ok: true,
          detail: \`0x\${joined.address.slice(0, 10)}…\`,
        },
        ...prev.slice(0, 5),
      ]);
    } catch (err) {
      setTxs((prev) => [
        {
          id: Date.now(),
          circuit: "join()",
          round: "—",
          ms: Math.max(1, Math.round(performance.now() - t0)),
          ok: false,
          detail: err instanceof Error ? err.message : String(err),
        },
        ...prev.slice(0, 5),
      ]);
    } finally {
      setBusy(false);
    }
  }

  async function handleIncrement() {
    if (!counter) return;
    setBusy(true);
    const t0 = performance.now();
    try {
      const receipt = await counter.tx.increment();
      const next = await counter.ledger.round();
      setRound(next);
      setTxs((prev) => [
        {
          id: Date.now(),
          circuit: "increment()",
          round: next.toString(),
          block: receipt.blockHeight,
          ms: Math.max(1, Math.round(performance.now() - t0)),
          ok: true,
        },
        ...prev.slice(0, 5),
      ]);
    } catch (err) {
      setTxs((prev) => [
        {
          id: Date.now(),
          circuit: "increment()",
          round: round?.toString() ?? "—",
          ms: Math.max(1, Math.round(performance.now() - t0)),
          ok: false,
          detail: err instanceof Error ? err.message : String(err),
        },
        ...prev.slice(0, 5),
      ]);
    } finally {
      setBusy(false);
    }
  }

  async function handleRefresh() {
    if (!counter) return;
    setRound(await counter.ledger.round());
  }

  return (
    <div style={{
      fontFamily: "system-ui, -apple-system, BlinkMacSystemFont, sans-serif",
      minHeight: "100%",
      padding: "20px",
      background: "var(--background, #0c0d14)",
      color: "var(--foreground, #e8eaf6)",
    }}>
      <div style={{ maxWidth: 460, margin: "0 auto", display: "flex", flexDirection: "column", gap: 14 }}>
        {/* Header Bar with drop-in @moonproof/react <ConnectButton /> */}
        <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 10, flexWrap: "wrap" }}>
          <div style={{ minWidth: 0 }}>
            <div style={{ display: "inline-flex", alignItems: "center", gap: 6, fontSize: 11, fontWeight: 600, color: "var(--muted-foreground, #94a3b8)" }}>
              <span style={{
                width: 7,
                height: 7,
                borderRadius: 999,
                background: !isConnected ? "#f59e0b" : "#22c55e",
                display: "inline-block",
              }} />
              <span>
                {!isConnected
                  ? isConnecting
                    ? \`Syncing \${networkId}…\`
                    : \`Disconnected · \${networkId}\`
                  : isSim
                    ? "Local Simulator"
                    : \`Live · \${networkId}\`}
              </span>
            </div>
            <h1 style={{ margin: "2px 0 0", fontSize: 19, fontWeight: 700, letterSpacing: "-0.02em" }}>
              Midnight Counter
            </h1>
          </div>

          <ConnectButton />
        </div>

        {/* Main Card */}
        {!isConnected ? (
          <div style={{
            padding: 22,
            borderRadius: 14,
            background: "var(--sunken, rgba(255,255,255,0.03))",
            border: "1px solid var(--border, rgba(255,255,255,0.1))",
            display: "flex",
            flexDirection: "column",
            gap: 12,
          }}>
            <div>
              <div style={{ fontSize: 15, fontWeight: 700 }}>
                Connect to {networkId}
              </div>
              <div style={{ fontSize: 12, opacity: 0.75, marginTop: 4, lineHeight: 1.5 }}>
                Choose Lace Midnight, Moonproof Desktop, or an In-App WASM Wallet using the standard Midnight DApp Connector protocol.
              </div>
            </div>
            <button
              type="button"
              onClick={openConnectModal}
              style={{
                padding: "11px 16px",
                borderRadius: 10,
                border: "none",
                background: "var(--primary, #6366f1)",
                color: "var(--primary-foreground, #fff)",
                fontWeight: 600,
                fontSize: 13,
                cursor: "pointer",
              }}
            >
              {isConnecting ? "Syncing Wallet…" : "Connect Midnight Wallet"}
            </button>
          </div>
        ) : chainError ? (
          <div style={{
            padding: 16,
            borderRadius: 12,
            border: "1px solid rgba(239,68,68,0.4)",
            background: "rgba(239,68,68,0.08)",
            fontSize: 13,
            lineHeight: 1.5,
          }}>
            <strong style={{ display: "block", marginBottom: 4 }}>Chain Connection Error</strong>
            <span style={{ opacity: 0.9 }}>{chainError}</span>
          </div>
        ) : !counter ? (
          <div style={{
            padding: 20,
            borderRadius: 14,
            background: "var(--sunken, rgba(255,255,255,0.03))",
            border: "1px solid var(--border, rgba(255,255,255,0.1))",
            display: "flex",
            flexDirection: "column",
            gap: 12,
          }}>
            <div style={{ display: "flex", justifyContent: "space-between", alignItems: "baseline", gap: 8 }}>
              <div>
                <div style={{ fontSize: 14, fontWeight: 600 }}>
                  {chain ? \`Deploy or Join Counter on \${networkId}\` : "Initializing @moonproof/wasm…"}
                </div>
                <div style={{ fontSize: 11, opacity: 0.7, marginTop: 2 }}>
                  {formattedNight} · {formattedDust}
                </div>
              </div>
            </div>
            {chain && (
              <>
                <button
                  type="button"
                  onClick={handleDeployLive}
                  disabled={busy}
                  style={{
                    padding: "10px 14px",
                    borderRadius: 9,
                    border: "none",
                    background: "var(--primary, #6366f1)",
                    color: "var(--primary-foreground, #fff)",
                    fontWeight: 600,
                    fontSize: 13,
                    cursor: busy ? "wait" : "pointer",
                  }}
                >
                  {busy ? "Proving & Deploying…" : \`Deploy Counter to \${networkId}\`}
                </button>
                <div style={{ display: "flex", gap: 8 }}>
                  <input
                    value={joinAddr}
                    onChange={(e) => setJoinAddr(e.target.value)}
                    placeholder="Or paste deployed 0x… address"
                    style={{
                      flex: 1,
                      padding: "8px 10px",
                      borderRadius: 8,
                      border: "1px solid var(--border, #333)",
                      background: "var(--background, transparent)",
                      color: "inherit",
                      fontSize: 12,
                      fontFamily: "monospace",
                    }}
                  />
                  <button
                    type="button"
                    onClick={handleJoinLive}
                    disabled={busy || !joinAddr.trim()}
                    style={{
                      padding: "8px 12px",
                      borderRadius: 8,
                      border: "1px solid var(--border, #333)",
                      background: "transparent",
                      color: "inherit",
                      cursor: "pointer",
                      fontSize: 12,
                      fontWeight: 500,
                    }}
                  >
                    Join
                  </button>
                </div>
              </>
            )}
          </div>
        ) : (
          <>
            <div style={{
              padding: "26px 20px 20px",
              borderRadius: 14,
              background: "var(--sunken, rgba(255,255,255,0.03))",
              border: "1px solid var(--border, rgba(255,255,255,0.1))",
              textAlign: "center",
              display: "flex",
              flexDirection: "column",
              alignItems: "center",
              gap: 6,
            }}>
              <span style={{ fontSize: 11, textTransform: "uppercase", letterSpacing: "0.08em", color: "var(--muted-foreground, #94a3b8)", fontWeight: 600 }}>
                counter.ledger.round()
              </span>
              <div style={{ fontSize: 56, fontWeight: 800, fontVariantNumeric: "tabular-nums", lineHeight: 1.05, letterSpacing: "-0.03em" }}>
                {round === null ? "—" : round.toString()}
              </div>
              <button
                type="button"
                onClick={() => copyValue("contract", \`0x\${counter.address}\`)}
                style={{
                  marginTop: 6,
                  padding: "3px 9px",
                  borderRadius: 999,
                  border: "1px solid var(--border, rgba(255,255,255,0.1))",
                  background: "var(--background, transparent)",
                  color: "var(--muted-foreground, #94a3b8)",
                  fontFamily: "ui-monospace, SFMono-Regular, Menlo, monospace",
                  fontSize: 11,
                  cursor: "pointer",
                }}
              >
                {copied === "contract"
                  ? "Copied contract address!"
                  : \`0x\${counter.address.slice(0, 12)}…\${counter.address.slice(-8)}\`}
              </button>
            </div>

            <div style={{ display: "flex", gap: 8 }}>
              <button
                type="button"
                onClick={handleIncrement}
                disabled={busy}
                style={{
                  flex: 1,
                  padding: "11px 16px",
                  borderRadius: 10,
                  border: "none",
                  background: "var(--primary, #6366f1)",
                  color: "var(--primary-foreground, #fff)",
                  fontWeight: 600,
                  fontSize: 13,
                  cursor: busy ? "wait" : "pointer",
                  opacity: busy ? 0.7 : 1,
                }}
              >
                {busy ? (isSim ? "Executing circuit…" : "Proving & Submitting…") : "+1 Increment (counter.tx.increment)"}
              </button>
              <button
                type="button"
                onClick={handleRefresh}
                disabled={busy}
                style={{
                  padding: "11px 14px",
                  borderRadius: 10,
                  border: "1px solid var(--border, rgba(255,255,255,0.16))",
                  background: "transparent",
                  color: "inherit",
                  fontWeight: 500,
                  fontSize: 13,
                  cursor: "pointer",
                }}
              >
                Sync
              </button>
            </div>
          </>
        )}

        {/* Recent Transaction Receipts */}
        {txs.length > 0 && (
          <div style={{
            padding: 12,
            borderRadius: 12,
            background: "var(--sunken, rgba(0,0,0,0.22))",
            border: "1px solid var(--border, rgba(255,255,255,0.08))",
            display: "flex",
            flexDirection: "column",
            gap: 6,
          }}>
            <div style={{ fontSize: 10, textTransform: "uppercase", letterSpacing: "0.08em", color: "var(--muted-foreground, #94a3b8)", fontWeight: 600 }}>
              Recent Receipts ({txs.length})
            </div>
            {txs.map((tx) => (
              <div
                key={tx.id}
                style={{
                  display: "flex",
                  justifyContent: "space-between",
                  alignItems: "center",
                  gap: 8,
                  fontSize: 11,
                  fontFamily: "ui-monospace, SFMono-Regular, Menlo, monospace",
                  color: tx.ok ? "inherit" : "var(--destructive, #f87171)",
                }}
              >
                <span style={{ overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>
                  {tx.ok ? "✓" : "✕"} {tx.circuit}
                  {tx.detail ? \` · \${tx.detail}\` : \` → round=\${tx.round}\`}
                </span>
                <span style={{ opacity: 0.65, flexShrink: 0 }}>
                  {tx.block ? \`#\${tx.block} · \` : ""}{tx.ms}ms
                </span>
              </div>
            ))}
          </div>
        )}
      </div>
    </div>
  );
}

export default function App() {
  return (
    <MoonproofProvider
      networkId={network.id}
      theme="midnight"
      branding={{ appName: "Midnight Counter" }}
    >
      <CounterDApp />
    </MoonproofProvider>
  );
}
`;

const COUNTER_MAIN_TSX = `import { createRoot } from "react-dom/client";
import App from "./App";

createRoot(document.getElementById("root")!).render(<App />);
`;

const COUNTER_INDEX_HTML = `<!doctype html>
<html lang="en">
  <head>
    <meta charset="utf-8" />
    <meta name="viewport" content="width=device-width, initial-scale=1" />
    <title>Midnight Counter</title>
    <style>
      html, body, #root { height: 100%; margin: 0; }
      body { background: #0c0d14; color: #e8eaf6; }
    </style>
  </head>
  <body>
    <div id="root"></div>
    <script type="module" src="/src/main.tsx"></script>
  </body>
</html>
`;

const COUNTER_PACKAGE_JSON = `{
  "name": "midnight-counter",
  "private": true,
  "type": "module",
  "dependencies": {
    "@moonproof/react": "^0.2.2",
    "@moonproof/wasm": "^0.2.2",
    "react": "^19.2.0",
    "react-dom": "^19.2.0"
  }
}
`;

const COUNTER_TEST_TS = `import { test, expect } from "@moonproof/test";

test("deploys counter at round 0 and increments state", async ({ deploy }) => {
  const counter = await deploy("counter");
  expect(await counter.ledger.round()).toBe(0n);

  await counter.increment();
  expect(await counter.ledger.round()).toBe(1n);

  await counter.increment();
  expect(await counter.ledger.round()).toBe(2n);
});

test("supports snapshots and state rollback on the simulator", async ({ deploy, chain }) => {
  const counter = await deploy("counter");
  const snap = await chain.snapshot();

  await counter.increment();
  expect(await counter.ledger.round()).toBe(1n);

  await chain.revert(snap);
  expect(await counter.ledger.round()).toBe(0n);
});
`;

const REGISTRY_TEST_TS = `import { test, expect } from "@moonproof/test";

test("advances ledger round and exposes witness return value (MP001)", async ({ deploy }) => {
  const secret = 987654n;
  const registry = await deploy("registry", {
    witnesses: {
      localCount: (ps: unknown) => ({ observed: secret, next: ps }),
    },
  });

  const receipt = await registry.tx.incrementBy(5);
  expect(await registry.ledger.round()).toBe(5n);
  expect(receipt.result).toBe(secret);

  // Real @moonproof/test privacy matcher: detects secret in public output
  await expect(receipt).toExpose(secret);
});
`;

const TIMELOCK_TEST_TS = `import { test, expect } from "@moonproof/test";

test("reverts before unlockAt and opens after chain.advance()", async ({ deploy, chain }) => {
  const unlockAt = (await chain.now()) + 3600;
  const timelock = await deploy("timelock", {
    args: unlockAt,
    witnesses: {
      nextNonce: (ps: unknown) => ({ observed: 42n, next: ps }),
    },
  });

  // Before unlockAt -> circuit assert fails with "still locked"
  await expect(timelock.open()).toRevert("still locked");

  // Advance simulator block clock by 2 hours
  await chain.advance(7200);
  await timelock.open();
  expect(await timelock.ledger.opened()).toBe(1n);
});
`;

const MEMBERS_TEST_TS = `import { test, expect } from "@moonproof/test";

test("inserts a member leaf into MerkleTree<10, Bytes<32>>", async ({ deploy }) => {
  const members = await deploy("members");
  const leaf = new Uint8Array(32).fill(0x11);

  const receipt = await members.tx.join(leaf);
  expect(receipt.blockHeight).toBeGreaterThan(0);

  const state = await members.state();
  expect(state.members).toBeDefined();
});
`;

const PREDICATE_TEST_TS = `import { test, expect } from "@moonproof/test";

test("deploys predicate_registry and attests age >= 18 without disclosing age", async ({ deploy }) => {
  const initialOwner = {
    is_left: true,
    left: new Uint8Array(32).fill(0x01),
    right: { bytes: new Uint8Array(32) },
  };
  const rootHash = new Uint8Array(32).fill(0xab);

  const registry = await deploy("predicate_registry", {
    args: initialOwner,
    witnesses: {
      ageValue: (ps: unknown) => ({ observed: 25n, next: ps }),
    },
  });

  expect(await registry.isPaused()).toBe(false);

  // Proves age >= 18 using private witness without revealing 25 on-chain
  await registry.attestAgeGte(rootHash, 18);
  expect(await registry.ledger.attestCount()).toBe(1n);

  // Threshold 30 fails assertion ("age below threshold")
  await expect(registry.attestAgeGte(rootHash, 30)).toRevert("age below threshold");
});
`;

export const EXAMPLES: readonly ExampleWorkspace[] = [
  {
    id: "counter",
    name: "Counter + Live React dApp",
    category: "Starter",
    description:
      "Stateful Compact contract with a real @moonproof/wasm + @moonproof/react dApp, @moonproof/test suite, and Halo2 ZKIR profiling.",
    entry: "contracts/counter.compact",
    contracts: ["counter"],
    autoDeploy: { contract: "counter" },
    files: {
      "contracts/counter.compact": BUNDLED_CONTRACTS.counter!.compactSource,
      "moonproof.toml": `[project]
name = "counter"
compact_version = "0.28"
ledger_era = "ledger9"

[contracts.counter]
source = "contracts/counter.compact"
`,
      "tests/counter.test.ts": COUNTER_TEST_TS,
      "src/generated/counter.ts": COUNTER_SHAPE_TS,
      "src/App.tsx": COUNTER_APP_TSX,
      "src/main.tsx": COUNTER_MAIN_TSX,
      "index.html": COUNTER_INDEX_HTML,
      "package.json": COUNTER_PACKAGE_JSON,
    },
  },
  {
    id: "privacy-audit",
    name: "Privacy Audit Lab (MP001)",
    category: "Privacy & Audit",
    description:
      "Real inter-procedural static (MP001–MP005) and dynamic toExpose() witness leak detection on a contract that discloses a witness directly.",
    entry: "contracts/registry.compact",
    contracts: ["registry"],
    autoDeploy: {
      contract: "registry",
      witnesses: { localCount: 987654 },
    },
    files: {
      "contracts/registry.compact": BUNDLED_CONTRACTS.registry!.compactSource,
      "moonproof.toml": `[project]
name = "privacy-audit-lab"
ledger_era = "ledger9"

[audit]
fail_on = "medium"

[contracts.registry]
source = "contracts/registry.compact"
`,
      "tests/registry.test.ts": REGISTRY_TEST_TS,
    },
  },
  {
    id: "timelock",
    name: "Timelock & Time Travel",
    category: "Starter",
    description:
      "Constructor arguments, witness initialization, and blockTimeGte assertions tested with chain.advance() and expect().toRevert().",
    entry: "contracts/timelock.compact",
    contracts: ["timelock"],
    autoDeploy: {
      contract: "timelock",
      args: [1_770_003_600],
      witnesses: { nextNonce: 42 },
    },
    files: {
      "contracts/timelock.compact": BUNDLED_CONTRACTS.timelock!.compactSource,
      "moonproof.toml": `[project]
name = "timelock"
ledger_era = "ledger9"

[contracts.timelock]
source = "contracts/timelock.compact"
`,
      "tests/timelock.test.ts": TIMELOCK_TEST_TS,
    },
  },
  {
    id: "predicate-registry",
    name: "ZK Predicate Registry (12 Circuits)",
    category: "ZK Cryptography",
    description:
      "Production-scale ZK identity attestation contract (age, KYC, nationality, residency, personhood) showcasing Halo2 ZKIR k/row profiling & 9-language codegen.",
    entry: "contracts/predicate_registry.compact",
    contracts: ["predicate_registry"],
    files: {
      "contracts/predicate_registry.compact": BUNDLED_CONTRACTS.predicate_registry!.compactSource,
      "moonproof.toml": `[project]
name = "predicate-registry"
ledger_era = "ledger9"

[contracts.predicate_registry]
source = "contracts/predicate_registry.compact"
`,
      "tests/predicate_registry.test.ts": PREDICATE_TEST_TS,
    },
  },
  {
    id: "members",
    name: "MerkleTree Membership",
    category: "ZK Cryptography",
    description:
      "Anonymous set membership using Midnight's native MerkleTree<10, Bytes<32>> ledger ADT and MerkleTreePath witness verification.",
    entry: "contracts/members.compact",
    contracts: ["members"],
    autoDeploy: { contract: "members" },
    files: {
      "contracts/members.compact": BUNDLED_CONTRACTS.members!.compactSource,
      "moonproof.toml": `[project]
name = "members"
ledger_era = "ledger9"

[contracts.members]
source = "contracts/members.compact"
`,
      "tests/members.test.ts": MEMBERS_TEST_TS,
    },
  },
  {
    id: "mint",
    name: "Shielded Token Mint (ZSwap)",
    category: "ZSwap & DeFi",
    description:
      "Mints shielded ZSwap coins with per-contract color derivation using mintShieldedToken and kernel shielded outputs.",
    entry: "contracts/mint.compact",
    contracts: ["mint"],
    autoDeploy: { contract: "mint" },
    files: {
      "contracts/mint.compact": BUNDLED_CONTRACTS.mint!.compactSource,
      "moonproof.toml": `[project]
name = "shielded-mint"
ledger_era = "ledger9"

[contracts.mint]
source = "contracts/mint.compact"
`,
    },
  },
  {
    id: "vault",
    name: "Shielded Coin Vault",
    category: "ZSwap & DeFi",
    description:
      "Contract-owned shielded coin custody using receiveShielded and sendShielded with QualifiedShieldedCoinInfo.",
    entry: "contracts/vault.compact",
    contracts: ["vault"],
    autoDeploy: { contract: "vault" },
    files: {
      "contracts/vault.compact": BUNDLED_CONTRACTS.vault!.compactSource,
      "moonproof.toml": `[project]
name = "shielded-vault"
ledger_era = "ledger9"

[contracts.vault]
source = "contracts/vault.compact"
`,
    },
  },
  {
    id: "composition",
    name: "Cross-Contract Composition",
    category: "Advanced",
    description:
      "Multi-contract workspace pairing adder.compact and adder_caller.compact to inspect cross-contract deployment and typed SDK surfaces.",
    entry: "contracts/adder_caller.compact",
    contracts: ["adder", "adder_caller"],
    autoDeploy: { contract: "adder" },
    files: {
      "contracts/adder_caller.compact": BUNDLED_CONTRACTS.adder_caller!.compactSource,
      "contracts/adder.compact": BUNDLED_CONTRACTS.adder!.compactSource,
      "moonproof.toml": `[project]
name = "composition"
ledger_era = "ledger9"

[contracts.adder]
source = "contracts/adder.compact"

[contracts.adder_caller]
source = "contracts/adder_caller.compact"
`,
    },
  },
  {
    id: "schnorr-gate",
    name: "Schnorr Signature Gate",
    category: "ZK Cryptography",
    description:
      "Verifies elliptic-curve Schnorr signatures inside a Compact ZK circuit before updating contract state.",
    entry: "contracts/schnorr_gate.compact",
    contracts: ["schnorr_gate"],
    files: {
      "contracts/schnorr_gate.compact": BUNDLED_CONTRACTS.schnorr_gate!.compactSource,
      "moonproof.toml": `[project]
name = "schnorr-gate"
ledger_era = "ledger9"

[contracts.schnorr_gate]
source = "contracts/schnorr_gate.compact"
`,
    },
  },
];

export const DEFAULT_EXAMPLE = EXAMPLES[0]!;
