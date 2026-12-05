import { type Settings, confirm, quickPick, toast, useCommands } from "@barqjs/arc";
import type { LspCommandInvocation, MonacoInlineAnnotation, MonacoLanguageClient } from "@barqjs/arc-monaco";
import type { Playground, PlaygroundOpened } from "@barqjs/arc-playground";
import { type LogEntry, type OpenOptions, type Problem, runLogStore } from "@barqjs/arc-workbench";
import { createEffect, createMemo, createSignal, onCleanup, onSettled, untrack } from "@barqjs/core";
import { persisted, persistedSession } from "@barqjs/primitives/storage";

import { EXAMPLES, type ExampleWorkspace } from "../examples/index.ts";
import type { PreviewHost } from "../preview/adapter.ts";
import { accountGroups, accountOf, accountValue, type AccountChoice } from "../views/AccountPicker.tsx";
import { networkGroups, networkOf } from "../views/NetworkPicker.tsx";
import { consoleCommands } from "./console.ts";
import {
  LOCAL_PROOF_SERVER_URL,
  LiveWalletSession,
  WALLET_VAULT_KEY,
  cancelPendingWalletConnect,
  initialWalletVault,
  probeProofServer,
  randomSeedHex,
  remoteInstanceToSummary,
  type InAppWalletProfile,
  type LiveWalletSnapshot,
  type ProofServerMode,
  type ProofServerProbeResult,
  type RemoteDeployedInstance,
} from "./live-sdk.ts";
import type { MoonproofBridgeHost } from "./moonproof-shim.ts";
import type {
  AuditResultBundle,
  CallOutcome,
  ContractProfileReport,
  ContractSurface,
  CoverageSummary,
  DeployedSummary,
  DevAccount,
  DynamicLeakFinding,
  NetworkStateInfo,
} from "./protocol.ts";
import {
  NETWORK_PRESETS,
  discoverBrowserWallets,
  probeRemoteNetwork,
  type DiscoveredMidnightWallet,
  type NetworkTarget,
  type RemoteNetworkStatus,
} from "./remote.ts";
import { startSession } from "./session.ts";
import { SETTINGS, serverSettings } from "./settings.ts";
import type { CompactToolchain } from "./toolchain.ts";
import { type Transaction, callTransaction, deployTransaction } from "./transactions.ts";
import { createPlaygroundWalletRegistry } from "./wallet-registry.ts";
import { contractNameFromPath, contractTabUri, parseContractTab, uriOf } from "./workspace.ts";

/** Where the dApp preview runs, on an origin of its own; empty when this build has none. */
export const PREVIEW_ORIGIN = import.meta.env.VITE_PREVIEW_ORIGIN ?? "";

/** Where a contract's page is: its tab, and the member chosen in it. */
export interface ContractFocus {
  readonly section: string;
  readonly member?: string;
}

type AutoDeploy = ExampleWorkspace["autoDeploy"];

/**
 * The Midnight side of the playground: the simulator worker, the network and
 * wallet a call goes through, the contracts the project builds, the run log,
 * and the audit and profile of the contract in front. `App.tsx` lays it out
 * on the playground; this holds its state and its actions.
 */
export function moonproofDomain(
  playground: Playground,
  settings: Settings<typeof SETTINGS>,
  toolchain: CompactToolchain,
) {
  const { fs, documents: docs } = playground;
  const client = playground.client as MonacoLanguageClient;

  const log = (level: LogEntry["level"], text: string) => playground.log("Moonproof", level, text);

  const session = startSession(() => build());

  const [target, setTarget] = createSignal<NetworkTarget>(NETWORK_PRESETS[0]!);
  const [remoteStatus, setRemoteStatus] = createSignal<RemoteNetworkStatus | undefined>();
  const [discoveredWallets, setDiscoveredWallets] = createSignal<DiscoveredMidnightWallet[]>([]);
  const [walletPickerOpen, setWalletPickerOpen] = createSignal(false);
  const [vault, setVault] = persisted<readonly InAppWalletProfile[]>(
    WALLET_VAULT_KEY,
    initialWalletVault(),
  );
  const [blockfrostKeys, setBlockfrostKeys] = persistedSession<Readonly<Record<string, string>>>(
    "moonproof.blockfrost",
    {},
  );
  const blockfrostKey = (networkId: string): string => untrack(blockfrostKeys)[networkId] ?? "";
  const [proofServerMode, setProofServerMode] = createSignal<ProofServerMode>("local");
  const [proofServerUrl, setProofServerUrl] = createSignal(LOCAL_PROOF_SERVER_URL);
  const [proofServerStatus, setProofServerStatus] = createSignal<
    ProofServerProbeResult | undefined
  >();
  const [liveSession, setLiveSession] = createSignal<LiveWalletSession | undefined>();
  const [liveWallet, setLiveWallet] = createSignal<LiveWalletSnapshot | undefined>();
  const [walletBusy, setWalletBusy] = createSignal(false);
  const [remoteDeployed, setRemoteDeployed] = createSignal<RemoteDeployedInstance[]>([]);

  const [networkInfo, setNetworkInfo] = createSignal<NetworkStateInfo | undefined>();
  const [accounts, setAccounts] = createSignal<DevAccount[]>([]);
  const [activeAccount, setActiveAccount] = createSignal("alice");
  const [compiled, setCompiled] = createSignal<ContractSurface[]>([]);
  const [deployed, setDeployed] = createSignal<DeployedSummary[]>([]);
  const [simRevision, setSimRevision] = createSignal(0);
  const [busy, setBusy] = createSignal(false);
  const [buildProblems, setBuildProblems] = createSignal<readonly Problem[]>([]);

  const [focusedContract, setFocusedContract] = createSignal<string | undefined>();
  const [auditBundle, setAuditBundle] = createSignal<AuditResultBundle | undefined>();
  const [profileReport, setProfileReport] = createSignal<ContractProfileReport | undefined>();
  const [coverageSummary, setCoverageSummary] = createSignal<CoverageSummary | undefined>();
  const [dynamicLeaks, setDynamicLeaks] = createSignal<DynamicLeakFinding[]>([]);
  const [inlineAnnotations, setInlineAnnotations] = createSignal<
    ReadonlyMap<string, MonacoInlineAnnotation[]>
  >(new Map());
  /** The section and member each contract's page shows, kept while its tab is closed. */
  const [contractFocus, setContractFocus] = createSignal<ReadonlyMap<string, ContractFocus>>(
    new Map(),
  );

  const runs = runLogStore<Transaction>({ key: () => `moonproof-playground/${playground.project().key}` });
  const [run, setRun] = createSignal<string | undefined>();
  /** The run log entry each call outcome made, so a page holding the outcome can show its run. */
  const runOfOutcome = new WeakMap<CallOutcome, string>();

  let remoteProbeAbort: AbortController | undefined;

  // A changed setting reaches the server at once; a new server reads it on `initialize`.
  createEffect(
    () => serverSettings(settings.values()),
    (compact, before) => {
      if (before === undefined) return;
      client.notify("workspace/didChangeConfiguration", { settings: { compact } });
    },
  );

  // A contract's source in front is the one the audit and profile are about.
  createEffect(
    () => docs.active(),
    (active) => {
      const name = active === undefined ? undefined : contractNameFromPath(active);
      if (name !== undefined && untrack(compiled).some((c) => c.name === name)) {
        void runAnalysisFor(name);
      }
    },
  );

  onCleanup(() => {
    remoteProbeAbort?.abort();
    untrack(liveSession)?.dispose();
    session.dispose();
  });

  onSettled(() => {
    setDiscoveredWallets(discoverBrowserWallets());
  });

  const probeActiveRemote = async (
    next: NetworkTarget,
    key = next.kind === "remote" ? blockfrostKey(next.networkId) : "",
  ) => {
    remoteProbeAbort?.abort();
    if (next.kind === "local") {
      setRemoteStatus(undefined);
      return;
    }
    const ctrl = new AbortController();
    remoteProbeAbort = ctrl;
    setRemoteStatus({
      targetId: next.id,
      indexerUrl: next.indexerUrl,
      state: "connecting",
      checkedAt: Date.now(),
    });
    log("info", `POST ${next.indexerUrl} (GraphQL BlockQuery)…`);
    const result = await probeRemoteNetwork(next, key, ctrl.signal);
    if (ctrl.signal.aborted) return;
    setRemoteStatus(result);
    if (result.state === "connected") {
      log(
        "info",
        `Connected to ${next.label}: block #${result.blockHeight?.toLocaleString()} (${result.latencyMs}ms)`,
      );
      toast.success(`Connected to ${next.label} (#${result.blockHeight?.toLocaleString()})`);
    } else if (result.state === "needs-key") {
      log("info", `${next.label}: Blockfrost project_id required`);
    } else {
      log("error", `${next.label} indexer probe failed: ${result.error}`);
      toast.error(`${next.label}: ${result.error}`);
    }
  };

  // The probe is handed the key it was given: the kept keys show the write only once it flushes.
  const applyBlockfrostKey = (networkId: string, key: string) => {
    const clean = key.trim();
    const next = { ...untrack(blockfrostKeys) };
    if (clean === "") delete next[networkId];
    else next[networkId] = clean;
    setBlockfrostKeys(next);
    const current = untrack(target);
    if (current.kind === "remote" && current.networkId === networkId) {
      void probeActiveRemote(current, clean);
    }
  };

  const disconnectLiveWallet = () => {
    cancelPendingWalletConnect();
    setWalletBusy(false);
    untrack(liveSession)?.dispose();
    setLiveSession(undefined);
    setLiveWallet(undefined);
  };

  const probeActiveProofServer = async (urlOverride?: string) => {
    const url = (urlOverride ?? proofServerUrl()).trim();
    if (!url) {
      setProofServerStatus({ url: "", state: "offline", error: "Proof server URL is empty." });
      return;
    }
    setProofServerStatus({ url, state: "checking" });
    const res = await probeProofServer(url);
    setProofServerStatus(res);
    if (res.state === "online") {
      log("info", `Proof server online at ${res.url} (${res.version ?? "ok"}, ${res.latencyMs}ms)`);
    } else {
      log("warn", `Proof server offline at ${res.url}: ${res.error ?? "unreachable"}`);
    }
  };

  const changeProofServerMode = (mode: ProofServerMode) => {
    setProofServerMode(mode);
    const t = target();
    let nextUrl = proofServerUrl();
    if (mode === "local") {
      nextUrl = LOCAL_PROOF_SERVER_URL;
      setProofServerUrl(nextUrl);
    } else if (mode === "remote" && t.kind === "remote" && t.proofServerUrl) {
      nextUrl = t.proofServerUrl;
      setProofServerUrl(nextUrl);
    }
    void probeActiveProofServer(nextUrl);
  };

  const selectNetworkTarget = (next: NetworkTarget) => {
    setTarget(next);
    setDiscoveredWallets(discoverBrowserWallets());
    disconnectLiveWallet();
    if (next.kind === "remote") {
      const hasDistinctRemoteProver =
        Boolean(next.proofServerUrl) && next.proofServerUrl !== LOCAL_PROOF_SERVER_URL;
      const defaultMode: ProofServerMode = hasDistinctRemoteProver ? "remote" : "local";
      const defaultUrl = next.proofServerUrl ?? LOCAL_PROOF_SERVER_URL;
      setProofServerMode(defaultMode);
      setProofServerUrl(defaultUrl);
      void probeActiveRemote(next);
      void probeActiveProofServer(defaultUrl);
    } else {
      remoteProbeAbort?.abort();
      setRemoteStatus(undefined);
      setProofServerStatus(undefined);
      toast.info("Switched to Local WASM Simulator");
    }
  };

  const connectInAppWallet = async (profile: InAppWalletProfile): Promise<LiveWalletSession> => {
    const t = target();
    if (t.kind !== "remote") {
      throw new Error(
        "Switch to a remote Midnight network (Local Dev Harness, Preview, etc.) to sync an in-app wallet.",
      );
    }
    disconnectLiveWallet();
    setWalletBusy(true);
    try {
      log("info", `Opening In-App Moonproof Wallet "${profile.name}" on ${t.label} (syncing in Web Worker)…`);
      const sess = await LiveWalletSession.openInApp(
        profile,
        t,
        blockfrostKey(t.networkId),
        proofServerUrl(),
      );
      const snap = await sess.snapshot();
      setLiveSession(sess);
      setLiveWallet(snap);
      log(
        "info",
        `Synced ${snap.name}: ${snap.nightBalance.toLocaleString()} NIGHT · ${snap.dustBalance.toLocaleString()} DUST (${snap.unshieldedAddress.slice(0, 18)}…)`,
      );
      toast.success(`Synced ${snap.name} on ${t.label}`);
      return sess;
    } catch (err) {
      const msg = err instanceof Error ? err.message : String(err);
      log("error", `In-app wallet sync failed: ${msg}`);
      toast.error(msg);
      throw err;
    } finally {
      setWalletBusy(false);
    }
  };

  const createInAppWallet = async (
    name: string,
    kind: "seed" | "mnemonic",
    secret?: string,
    autoConnect = true,
  ): Promise<InAppWalletProfile> => {
    let resolvedSecret = secret?.trim();
    if (!resolvedSecret) {
      resolvedSecret =
        kind === "mnemonic" ? await session.call("generateMnemonic", [24]) : randomSeedHex();
    }
    const profile: InAppWalletProfile = {
      id: `wallet-${Date.now()}-${Math.random().toString(36).slice(2, 6)}`,
      name,
      kind,
      secret: resolvedSecret,
      createdAt: Date.now(),
    };
    setVault([...vault(), profile]);
    toast.success(`Saved in-app wallet "${name}"`);
    if (autoConnect && target().kind === "remote") {
      await connectInAppWallet(profile).catch(() => {});
    }
    return profile;
  };

  const deleteInAppWallet = (id: string) => {
    if (liveWallet()?.walletId === id) {
      disconnectLiveWallet();
    }
    setVault(vault().filter((p) => p.id !== id));
    toast.info("Removed wallet from vault");
  };

  const connectExtensionWallet = async (key: string): Promise<LiveWalletSession> => {
    const t = target();
    if (t.kind !== "remote") {
      throw new Error("Switch to a live Midnight network to connect a browser extension wallet.");
    }
    disconnectLiveWallet();
    setWalletBusy(true);
    try {
      const sess = await LiveWalletSession.openExtension(
        key,
        t,
        blockfrostKey(t.networkId),
        proofServerUrl(),
      );
      const snap = await sess.snapshot();
      setLiveSession(sess);
      setLiveWallet(snap);
      log(
        "info",
        `Connected extension ${snap.name} (${snap.unshieldedAddress.slice(0, 16)}…) on ${t.label}`,
      );
      toast.success(`Connected ${snap.name}`);
      return sess;
    } catch (err) {
      const msg = err instanceof Error ? err.message : String(err);
      log("error", `Extension wallet connect failed: ${msg}`);
      toast.error(msg);
      throw err;
    } finally {
      setWalletBusy(false);
    }
  };

  // Unified Midnight Wallet Registry (`@moonproof/sdk/wallet`) bridging In-App Worker Wallet,
  // Local Simulator, CAIP-372 browser extensions (`window.midnight`), and Moonproof Desktop.
  const playgroundWallet = createPlaygroundWalletRegistry({
    getTarget: () => untrack(target),
    getRemoteStatus: () => untrack(remoteStatus),
    getSimulatorAccounts: () => untrack(accounts),
    getActiveSimulatorAccount: () => untrack(activeAccount),
    selectSimulatorAccount: (name) => setActiveAccount(name),
    createSimulatorAccount: async () => {
      const name = `wallet-${untrack(accounts).length + 1}`;
      const acct = await session.call("createWalletAccount", [name]);
      await syncSimulatorState();
      setActiveAccount(acct.name);
      return acct;
    },
    getVault: () => untrack(vault),
    createVaultWallet: (label) =>
      createInAppWallet(label ?? `Wallet ${untrack(vault).length + 1}`, "seed", undefined, false),
    getLiveSession: () => untrack(liveSession),
    getLiveWallet: () => untrack(liveWallet),
    connectInAppWallet: (profile) => connectInAppWallet(profile),
    connectExtensionWallet: (key) => connectExtensionWallet(key),
    disconnectLiveWallet,
  });

  onCleanup(() => {
    playgroundWallet.dispose();
  });

  createEffect(
    () => [target(), accounts(), activeAccount(), liveSession(), liveWallet(), vault()] as const,
    () => {
      playgroundWallet.syncFromHost();
    },
  );

  const syncLiveWallet = async () => {
    const sess = liveSession();
    if (!sess) return;
    setWalletBusy(true);
    try {
      const snap = await sess.sync();
      setLiveWallet(snap);
      log(
        "info",
        `Synced ${snap.name}: ${snap.nightBalance.toLocaleString()} NIGHT · ${snap.dustBalance.toLocaleString()} DUST`,
      );
      toast.success(`Synced ${snap.name}`);
    } catch (err) {
      const msg = err instanceof Error ? err.message : String(err);
      log("error", `Wallet sync failed: ${msg}`);
      toast.error(msg);
    } finally {
      setWalletBusy(false);
    }
  };

  const sendLiveTransfer = async (kind: "unshielded" | "shielded", recipient: string, amount: bigint) => {
    const sess = liveSession();
    if (!sess) {
      toast.error("Connect a wallet first");
      return;
    }
    try {
      log("info", `Proving & submitting ${kind} transfer of ${amount.toLocaleString()} → ${recipient.slice(0, 18)}…`);
      const txPrefix = await sess.sendTransfer({ kind, recipient, amount });
      const snap = await sess.snapshot();
      setLiveWallet(snap);
      log("info", `Transfer submitted (${txPrefix.slice(0, 16)}…)`);
      toast.success(`Submitted ${kind} transfer of ${amount.toLocaleString()}`);
    } catch (err) {
      const msg = err instanceof Error ? err.message : String(err);
      log("error", `Transfer failed: ${msg}`);
      toast.error(msg);
      throw err;
    }
  };

  const recordCall = (
    outcome: CallOutcome,
    args: readonly unknown[],
    witnesses: Readonly<Record<string, unknown>> | undefined,
    network: string,
  ) => {
    const entry = callTransaction(outcome, args, witnesses, network);
    runOfOutcome.set(outcome, entry.id);
    runs.record(entry);
  };

  const showRun = (id: string | undefined) => {
    setRun(id);
    playground.layout()?.showPanel("transactions");
  };

  const deployRemoteContract = async (
    contractName: string,
    args: readonly unknown[] = [],
    privateState: unknown = null,
    witnesses: Record<string, unknown> = {},
  ): Promise<RemoteDeployedInstance> => {
    const sess = liveSession();
    const surf = compiled().find((c) => c.name === contractName);
    if (!sess) {
      throw new Error("Connect your In-App Moonproof Wallet or browser extension first.");
    }
    if (!surf) {
      throw new Error(`Contract "${contractName}" is not compiled.`);
    }
    setBusy(true);
    try {
      log("info", `[REMOTE ${sess.target.label}] Deploying ${contractName} via @moonproof/node (proving at ${sess.proofServerUrl})…`);
      const inst = await sess.deployContract(surf, { args, privateState, witnesses });
      setRemoteDeployed((prev) => [inst, ...prev]);
      const snap = await sess.snapshot();
      setLiveWallet(snap);
      runs.record(
        deployTransaction({
          contractName: inst.contractName,
          address: inst.address,
          sender: sess.name,
          blockHeight: inst.deployedAtBlock,
          ledger: inst.ledger,
          args,
          witnesses,
          network: sess.target.label,
        }),
      );
      log("info", `[REMOTE ${sess.target.label}] Deployed ${inst.contractName} at 0x${inst.address}`);
      return inst;
    } catch (err) {
      const msg = err instanceof Error ? err.message : String(err);
      log("error", `[REMOTE] Deploy failed: ${msg}`);
      toast.error(`Remote deploy failed: ${msg}`);
      throw err;
    } finally {
      setBusy(false);
    }
  };

  const joinRemoteContract = async (
    contractName: string,
    address: string,
    privateState: unknown = null,
    witnesses: Record<string, unknown> = {},
  ): Promise<RemoteDeployedInstance> => {
    const sess = liveSession();
    const surf = compiled().find((c) => c.name === contractName);
    if (!sess) throw new Error("Connect a wallet first.");
    if (!surf) throw new Error(`Contract "${contractName}" is not compiled.`);
    setBusy(true);
    try {
      log("info", `[REMOTE ${sess.target.label}] Joining ${contractName} at ${address}…`);
      const inst = await sess.joinContract(surf, address, { privateState, witnesses });
      setRemoteDeployed((prev) => [
        inst,
        ...prev.filter((p) => !(p.address === inst.address && p.networkId === inst.networkId)),
      ]);
      log("info", `[REMOTE ${sess.target.label}] Joined ${inst.contractName} at 0x${inst.address}`);
      return inst;
    } catch (err) {
      const msg = err instanceof Error ? err.message : String(err);
      log("error", `[REMOTE] Join failed: ${msg}`);
      toast.error(`Join failed: ${msg}`);
      throw err;
    } finally {
      setBusy(false);
    }
  };

  const callRemoteContractCircuit = async (
    address: string,
    circuitName: string,
    args: readonly unknown[] = [],
  ): Promise<CallOutcome> => {
    const sess = liveSession();
    const inst = remoteDeployed().find(
      (d) => d.address === address && d.networkId === target().networkId,
    );
    if (!sess || !inst) {
      throw new Error("Remote contract or connected wallet not found.");
    }
    log("info", `[REMOTE ${sess.target.label}] Proving & calling ${inst.contractName}.${circuitName}()…`);
    const { outcome, updated } = await sess.callCircuit(inst, circuitName, args);
    setRemoteDeployed((prev) =>
      prev.map((d) =>
        d.address === updated.address && d.networkId === updated.networkId ? updated : d,
      ),
    );
    const snap = await sess.snapshot().catch(() => undefined);
    if (snap) setLiveWallet(snap);
    recordCall(outcome, args, undefined, sess.target.label);
    log(
      outcome.ok ? "info" : "error",
      `[REMOTE ${sess.target.label}] ${outcome.contractName}.${outcome.circuit}() → ${
        outcome.ok ? `OK (block #${outcome.blockHeight})` : `FAILED: ${outcome.error}`
      }`,
    );
    return outcome;
  };

  const remoteDeployedForActiveTarget = createMemo(() => {
    const t = target();
    if (t.kind !== "remote") return [] as DeployedSummary[];
    return remoteDeployed()
      .filter((d) => d.networkId === t.networkId)
      .map(remoteInstanceToSummary);
  });

  /** The contracts deployed where calls go now: the simulator, or the live network. */
  const shownDeployed = (): readonly DeployedSummary[] =>
    target().kind === "remote" ? remoteDeployedForActiveTarget() : deployed();

  const syncSimulatorState = async () => {
    const [net, accts, comp, dep] = await Promise.all([
      session.call("networkInfo", []),
      session.call("devAccounts", []),
      session.call("listCompiled", []),
      session.call("listDeployed", []),
    ]);
    setNetworkInfo(net);
    setAccounts(accts);
    setCompiled(comp);
    setDeployed(dep);
    setSimRevision((n) => n + 1);
  };

  // Push ZKIR inline annotations & audit findings into Monaco + LSP
  const runAnalysisFor = async (contractName: string) => {
    setFocusedContract(contractName);
    try {
      const [aud, prof] = await Promise.all([
        session.call("audit", [contractName]),
        session.call("profile", [contractName]),
      ]);
      setAuditBundle(aud);
      setProfileReport(prof);

      const inst = untrack(deployed).find((d) => d.contractName === contractName);
      if (inst) {
        setCoverageSummary(await session.call("coverage", [inst.address]));
      } else {
        setCoverageSummary(undefined);
      }

      const compactPath = fs.files().find((p) => contractNameFromPath(p) === contractName);
      if (compactPath) {
        const docUri = uriOf(compactPath);
        client.notify("moonproof/setAuditFindings", {
          uri: docUri,
          findings: aud.report.findings.map((f) => ({
            rule: f.rule_id ?? f.rule,
            severity: f.severity,
            circuit: f.circuit,
            message: f.message,
            remediation: f.remediation ?? "",
          })),
        });
        client.notify("moonproof/setProfiles", {
          uri: docUri,
          circuits: prof.circuits.map((c) => ({
            circuit: c.circuit,
            k: c.k,
            rows: c.rows,
            utilizationPct: c.utilizationPct,
            nearCliff: c.nearCliff,
          })),
        });

        const src = fs.read(compactPath) ?? "";
        const lines = src.split("\n");
        const annots: MonacoInlineAnnotation[] = [];
        for (const c of prof.circuits) {
          const lineIdx = lines.findIndex((l) =>
            new RegExp(`\\bcircuit\\s+${c.circuit}\\b`).test(l),
          );
          if (lineIdx !== -1) {
            annots.push({
              line: lineIdx + 1,
              text: `  // ZKIR v${c.zkirMajor} · k=${c.k} · ${c.rows.toLocaleString()} rows (${c.utilizationPct.toFixed(1)}%)${c.nearCliff ? " ⚠ CLIFF" : ""}`,
              hover: `Halo2 k=${c.k} · ${c.rows.toLocaleString()} / ${c.capacity.toLocaleString()} rows · est. ${c.budget.estimatedDustSpecks.toLocaleString()} DUST specks`,
            });
          }
        }
        setInlineAnnotations((prev) => {
          const next = new Map(prev);
          next.set(compactPath, annots);
          return next;
        });
      }
    } catch (err) {
      log(
        "warn",
        `Analysis skipped for ${contractName}: ${err instanceof Error ? err.message : String(err)}`,
      );
    }
  };

  let builds = 0;

  /**
   * Builds the project's contracts with the toolchain and loads them into a
   * fresh simulator, then deploys an example's own contract when it has one.
   */
  async function build(autoDeploy?: AutoDeploy): Promise<void> {
    const mine = ++builds;
    setBusy(true);
    try {
      const result = await toolchain.build(fs);
      if (mine !== builds) return;
      setBuildProblems(result.problems);
      await session.call("clearAll", []);
      for (const contract of result.contracts) {
        await session.call("registerCborBase64", [contract.name, contract.mpir, contract.zkir]);
        log(
          "info",
          `Loaded ${contract.name} contract.mpir + ${Object.keys(contract.zkir).length} ZKIR circuit(s)`,
        );
      }
      if (autoDeploy && result.contracts.some((one) => one.name === autoDeploy.contract)) {
        const dep = await session.call("deploy", [
          autoDeploy.contract,
          untrack(activeAccount),
          autoDeploy.args ?? [],
          autoDeploy.privateState ?? null,
          autoDeploy.witnesses ?? {},
        ]);
        log(
          "info",
          `Auto-deployed ${dep.contractName} at 0x${dep.address.slice(0, 12)}… (block #${dep.deployedAtBlock})`,
        );
      }
      await syncSimulatorState();
      const first = result.contracts[0]?.name;
      if (first !== undefined) await runAnalysisFor(first);
    } catch (err) {
      const msg = err instanceof Error ? err.message : String(err);
      log("error", `Build failed: ${msg}`);
      toast.error(msg);
    } finally {
      if (mine === builds) setBusy(false);
    }
  }

  /** A project came in front: build it, and deploy an example's contract as the example asks. */
  function opened(project: PlaygroundOpened): void {
    setRun(undefined);
    setDynamicLeaks([]);
    setInlineAnnotations(new Map());
    setFocusedContract(undefined);
    setAuditBundle(undefined);
    setProfileReport(undefined);
    setCoverageSummary(undefined);
    playground.repl()?.clear();
    const example =
      project.how === "example" ? EXAMPLES.find((one) => one.id === project.template) : undefined;
    void build(example?.autoDeploy);
  }

  const openContractInspector = (
    contractName: string,
    address?: string,
    focus?: ContractFocus,
    how?: OpenOptions,
  ) => {
    const resolvedAddr =
      address ?? deployed().find((d) => d.contractName === contractName)?.address;
    const id = contractTabUri(contractName, resolvedAddr);
    docs.close(
      docs.list().filter((open) => open !== id && parseContractTab(open)?.contractName === contractName),
    );
    if (focus !== undefined) {
      setContractFocus((before) => new Map(before).set(contractName, focus));
    }
    docs.open(id, how);
    void runAnalysisFor(contractName);
  };

  const deployContract = async (
    contractName: string,
    args: readonly unknown[] = [],
    privateState: unknown = null,
    witnesses: Record<string, unknown> = {},
    senderOverride?: string,
  ): Promise<DeployedSummary> => {
    setBusy(true);
    try {
      const dep = await session.call("deploy", [
        contractName,
        senderOverride ?? activeAccount(),
        args,
        privateState,
        witnesses,
      ]);
      await syncSimulatorState();
      runs.record(
        deployTransaction({
          contractName: dep.contractName,
          address: dep.address,
          sender: dep.deployer,
          blockHeight: dep.deployedAtBlock,
          ledger: dep.ledger,
          args,
          witnesses,
          network: untrack(target).label,
        }),
      );
      log("info", `Deployed ${dep.contractName} at 0x${dep.address.slice(0, 12)}…`);
      void runAnalysisFor(dep.contractName);
      return dep;
    } catch (err) {
      const msg = err instanceof Error ? err.message : String(err);
      log("error", msg);
      throw err;
    } finally {
      setBusy(false);
    }
  };

  const callContractCircuit = async (
    address: string,
    circuitName: string,
    args: readonly unknown[] = [],
    options: {
      sender?: string;
      witnesses?: Record<string, unknown>;
      privateState?: unknown;
      simulate?: boolean;
    } = {},
  ): Promise<CallOutcome> => {
    const out = await session.call("callCircuit", [
      address,
      circuitName,
      options.sender ?? activeAccount(),
      args,
      {
        witnesses: options.witnesses ?? null,
        privateState: options.privateState,
        simulate: Boolean(options.simulate),
      },
    ]);
    await syncSimulatorState();
    setCoverageSummary(out.coverage);
    if (out.dynamicLeaks.length > 0) {
      setDynamicLeaks((prev) => [...out.dynamicLeaks, ...prev.slice(0, 19)]);
    }
    recordCall(out, args, options.witnesses, untrack(target).label);
    log(
      out.ok ? "info" : "error",
      `${out.simulated ? "SIM" : "CALL"} ${out.contractName}.${out.circuit}() → ${
        out.ok ? "OK" : `REVERT: ${out.error}`
      }`,
    );
    return out;
  };

  /** A call from a contract's page or the run log, to the network calls go to now. */
  const callOn = (
    address: string,
    circuit: string,
    args: readonly unknown[],
    options?: { witnesses?: Record<string, unknown>; privateState?: unknown; simulate?: boolean },
  ): Promise<CallOutcome> =>
    target().kind === "remote"
      ? callRemoteContractCircuit(address, circuit, args)
      : callContractCircuit(address, circuit, args, options);

  /** Deploys to the network calls go to now, and opens the contract's page. */
  const deployOn = async (
    name: string,
    args: readonly unknown[] = [],
    privateState: unknown = null,
    witnesses: Record<string, unknown> = {},
  ): Promise<DeployedSummary> => {
    const dep =
      target().kind === "remote"
        ? remoteInstanceToSummary(await deployRemoteContract(name, args, privateState, witnesses))
        : await deployContract(name, args, privateState, witnesses);
    toast.success(
      `Deployed ${dep.contractName}${target().kind === "remote" ? ` to ${target().label}` : ""} at 0x${dep.address.slice(0, 8)}…`,
    );
    openContractInspector(dep.contractName, dep.address);
    return dep;
  };

  /** The simulator, as the preview's `@moonproof/wasm` and its tests reach it. */
  const simulator: MoonproofBridgeHost = {
    getActiveAccount: () => untrack(activeAccount),
    getAccounts: () => untrack(accounts),
    getNetwork: () => untrack(networkInfo),
    getCompiled: () => untrack(compiled),
    deploy: (contractName, sender, args, privateState, witnesses) =>
      deployContract(contractName, args, privateState, witnesses, sender),
    callCircuit: (address, circuitName, sender, args, options) =>
      callContractCircuit(address, circuitName, args, { ...options, sender }),
    readLedger: (address) => session.call("readLedger", [address]),
    readPrivateState: (address, account) => session.call("readPrivateState", [address, account]),
    fundAccount: async (name, night, dust) => {
      const res = await session.call("fundAccount", [name, night, dust]);
      await syncSimulatorState();
      return res;
    },
    warp: async (deltaSecs) => {
      const res = await session.call("warp", [deltaSecs]);
      await syncSimulatorState();
      return res;
    },
    snapshot: async (label) => {
      const s = await session.call("snapshot", [label]);
      await syncSimulatorState();
      return s;
    },
    revertSnapshot: async (id) => {
      const net = await session.call("revertSnapshot", [id]);
      await syncSimulatorState();
      return net;
    },
  };

  const previewHost: PreviewHost = {
    simulator,
    state: () => ({
      kind: target().kind,
      activeAccount: activeAccount(),
      accounts: accounts(),
      network: networkInfo(),
      compiled: compiled(),
    }),
    network: () => {
      const t = target();
      return { id: t.kind === "local" ? "simulator" : t.networkId, label: t.label };
    },
    deployLive: async (request) =>
      remoteInstanceToSummary(
        await deployRemoteContract(
          request.contractName,
          request.args,
          request.privateState,
          request.witnesses,
        ),
      ),
    callLive: (request) => callRemoteContractCircuit(request.address, request.circuitName, request.args),
    ledgerLive: async (address) => {
      const found = remoteDeployed().find(
        (one) => one.address === address && one.networkId === untrack(target).networkId,
      );
      if (found === undefined) throw new Error(`No contract at 0x${address} on this network.`);
      return found.ledger;
    },
    wallet: async (networkId) => {
      const wallet = playgroundWallet.registry.get("moonproof-in-app");
      if (wallet === undefined) throw new Error("The playground has no wallet.");
      return wallet.connect(networkId);
    },
    walletName: () =>
      untrack(target).kind === "local"
        ? untrack(activeAccount)
        : (untrack(liveWallet)?.name ?? "the wallet"),
    origin: PREVIEW_ORIGIN,
    artifact: (path) =>
      fetch(new URL(`${import.meta.env.BASE_URL}${path.slice(1)}`, globalThis.location.href)),
  };

  const replCommands = consoleCommands({
    session,
    activeAccount: () => untrack(activeAccount),
    accounts: () => untrack(accounts),
    compiled: () => untrack(compiled),
    deployed: () => untrack(deployed),
    network: () => untrack(networkInfo),
    focusedContract: () => untrack(focusedContract),
    deploy: (contract, args) => deployContract(contract, args),
    call: (address, circuit, args, simulate) =>
      callContractCircuit(address, circuit, args, { simulate }),
    sync: syncSimulatorState,
    showAudit: setAuditBundle,
    showProfile: setProfileReport,
    showCoverage: setCoverageSummary,
    runTests: async () => {
      await playground.tests.run();
      return playground.tests.tests();
    },
  });

  /** The contract an action without one is about: the one in front, else the first compiled. */
  const currentContract = (): string | undefined => focusedContract() ?? compiled()[0]?.name;

  const showAnalysis = () => {
    const name = currentContract();
    if (name) void runAnalysisFor(name);
    playground.layout()?.showPanel("audit");
  };

  const inspectCurrent = () => {
    const name = currentContract();
    if (name) openContractInspector(name);
  };

  /** A lens or code action of the Compact server. */
  function lensCommand(invocation: LspCommandInvocation): boolean {
    if (
      invocation.command === "moonproof.callCircuit" ||
      invocation.command === "moonproof.inspectContract"
    ) {
      const [uri, circuit] = (invocation.arguments ?? []) as unknown[];
      const name =
        (typeof uri === "string" ? contractNameFromPath(playground.pathOf(uri)) : undefined) ??
        untrack(currentContract);
      if (name) {
        openContractInspector(
          name,
          undefined,
          typeof circuit === "string" ? { section: "circuits", member: circuit } : undefined,
        );
      }
      return true;
    }
    if (invocation.command === "moonproof.openProfile" || invocation.command === "moonproof.runAudit") {
      untrack(showAnalysis);
      return true;
    }
    return false;
  }

  const networkChoices = () => ({
    target: target(),
    localInfo: networkInfo(),
    remoteStatus: remoteStatus(),
  });

  const accountChoices = () => ({
    target: target(),
    accounts: accounts(),
    activeAccount: activeAccount(),
    vault: vault(),
    discoveredWallets: discoveredWallets(),
    liveWallet: liveWallet(),
    walletBusy: walletBusy(),
  });

  const chooseAccountOption = (choice: AccountChoice) => {
    if (choice.kind === "account") setActiveAccount(choice.name);
    else if (choice.kind === "vault") void connectInAppWallet(choice.profile).catch(() => {});
    else void connectExtensionWallet(choice.key).catch(() => {});
  };

  const fundAccount = async (name: string) => {
    await session.call("fundAccount", [name, 100_000, 5_000]);
    await syncSimulatorState();
    toast.success(`Funded ${name} with 100,000 NIGHT and 5,000 DUST`);
  };

  async function chooseNetwork(): Promise<void> {
    const id = await quickPick({
      title: "Choose network",
      placeholder: "Where to deploy and call",
      value: target().id,
      groups: networkGroups(target()),
    });
    const next = id === undefined ? undefined : networkOf(id, target());
    if (next !== undefined) selectNetworkTarget(next);
  }

  async function chooseAccount(): Promise<void> {
    const choices = accountChoices();
    const id = await quickPick({
      title: choices.target.kind === "local" ? "Choose account" : "Connect a wallet",
      value: accountValue(choices),
      groups: accountGroups(choices),
    });
    const choice = id === undefined ? undefined : accountOf(id, choices);
    if (choice !== undefined) chooseAccountOption(choice);
  }

  async function chooseCustomIndexer(): Promise<void> {
    const current = target();
    const answer = await confirm({
      title: "An indexer by its URL",
      description: "A Midnight indexer's GraphQL endpoint; its node is the same host over WebSocket.",
      confirmLabel: "Use this indexer",
      field: {
        kind: "text",
        label: "GraphQL URL",
        placeholder: "http://127.0.0.1:8088/api/v4/graphql",
        defaultValue: current.kind === "remote" && current.id === "custom" ? current.indexerUrl : "",
      },
    });
    const url = answer?.value.trim() ?? "";
    if (url === "") return;
    let host: string;
    try {
      host = new URL(url).host;
    } catch {
      toast.error(`Not a URL: ${url}`);
      return;
    }
    selectNetworkTarget({
      kind: "remote",
      id: "custom",
      label: host,
      networkId: "undeployed",
      indexerUrl: url,
      nodeWsUrl: url.replace(/^http/, "ws"),
    });
  }

  async function askBlockfrostKey(): Promise<void> {
    const current = target();
    if (current.kind !== "remote") return;
    const answer = await confirm({
      title: `Blockfrost key for ${current.label}`,
      description: "Kept for this session only, and sent with each request to the indexer.",
      confirmLabel: "Use this key",
      field: {
        kind: "text",
        label: "Project id",
        secret: true,
        optional: true,
        placeholder: `midnight_${current.networkId}_…`,
      },
    });
    if (answer !== null) applyBlockfrostKey(current.networkId, answer.value);
  }

  async function takeSnapshot(): Promise<void> {
    const answer = await confirm({
      title: "Snapshot the simulator",
      description: "Revert to it later from the Deploy view or with :revert.",
      confirmLabel: "Snapshot",
      field: { kind: "text", label: "Label", optional: true },
    });
    if (answer === null) return;
    const snap = await session.call("snapshot", [answer.value.trim() || undefined]);
    await syncSimulatorState();
    toast.success(`Snapshot #${String(snap.id)}, ${snap.label}`);
  }

  const deployFocused = () => {
    if (target().kind === "remote" && !liveSession()) {
      setWalletPickerOpen(true);
      return;
    }
    const name = currentContract();
    if (name) void deployOn(name);
  };

  useCommands(() => [
    {
      heading: "Midnight",
      actions: [
        { label: "Build contracts", keys: "mod+shift+b", onSelect: () => void build() },
        { label: "Deploy active contract", onSelect: deployFocused },
        { label: "Open contract inspector", onSelect: inspectCurrent },
        { label: "Run privacy audit and ZKIR profile", onSelect: showAnalysis },
        { label: "Choose network…", onSelect: () => void chooseNetwork() },
        { label: "Choose account…", onSelect: () => void chooseAccount() },
        { label: "Watch an indexer by its URL…", onSelect: () => void chooseCustomIndexer() },
        { label: "Snapshot the simulator…", onSelect: () => void takeSnapshot() },
      ],
    },
  ]);

  const warp = async (secs: number) => {
    await session.call("warp", [secs]);
    await syncSimulatorState();
    toast.success(`Warped the clock ${String(secs)}s on`);
  };

  const resetNetwork = async () => {
    await session.call("resetNetwork", []);
    await syncSimulatorState();
    toast.info("The simulator starts again");
  };

  return {
    session,
    wallet: playgroundWallet,
    runs,
    run,
    setRun,
    runOfOutcome,
    target,
    remoteStatus,
    discoveredWallets,
    walletPickerOpen,
    setWalletPickerOpen,
    vault,
    blockfrostKey,
    proofServerMode,
    proofServerUrl,
    setProofServerUrl,
    proofServerStatus,
    liveWallet,
    walletBusy,
    remoteDeployed,
    networkInfo,
    accounts,
    activeAccount,
    setActiveAccount,
    compiled,
    shownDeployed,
    simRevision,
    busy,
    setBusy,
    buildProblems,
    focusedContract,
    auditBundle,
    profileReport,
    coverageSummary,
    dynamicLeaks,
    inlineAnnotations,
    contractFocus,
    setContractFocus,
    networkChoices,
    accountChoices,
    replCommands,
    previewHost,
    opened,
    build,
    lensCommand,
    syncSimulatorState,
    runAnalysisFor,
    showAnalysis,
    inspectCurrent,
    currentContract,
    openContractInspector,
    showRun,
    deployOn,
    deployFocused,
    callOn,
    callContractCircuit,
    joinRemoteContract,
    selectNetworkTarget,
    probeActiveRemote,
    changeProofServerMode,
    probeActiveProofServer,
    connectInAppWallet,
    createInAppWallet,
    deleteInAppWallet,
    connectExtensionWallet,
    disconnectLiveWallet,
    syncLiveWallet,
    sendLiveTransfer,
    chooseAccountOption,
    fundAccount,
    chooseNetwork,
    chooseAccount,
    chooseCustomIndexer,
    askBlockfrostKey,
    takeSnapshot,
    warp,
    resetNetwork,
  };
}

export type MoonproofDomain = ReturnType<typeof moonproofDomain>;
