import { type Settings, confirm, quickPick, toast, useCommands } from "@barqjs/arc";
import type { LspCommandInvocation } from "@barqjs/arc-monaco";
import type { Playground, PlaygroundBuildContext, PlaygroundOpened } from "@barqjs/arc-playground";
import { type LogEntry, type OpenOptions, type Problem, runLogStore } from "@barqjs/arc-workbench";
import { createEffect, createMemo, createSignal, onCleanup, onSettled, untrack } from "@barqjs/core";
import { persisted, persistedSession } from "@barqjs/primitives/storage";
import { dustText, nightText } from "@moonproof/wallet";

import { EXAMPLES, type ExampleWorkspace } from "../examples/index.ts";
import type { PreviewHost } from "../preview/adapter.ts";
import { accountGroups, accountOf, accountValue, type AccountChoice } from "../views/AccountPicker.tsx";
import { networkGroups, networkOf } from "../views/NetworkPicker.tsx";
import { type ContractAnalysis, type ObservedLeak, allowKey, editorCoverage, plural } from "./analysis.ts";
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
  type DevWalletKey,
  type LiveWalletSnapshot,
  type ProofServerProbeResult,
  type RemoteDeployedInstance,
} from "./live-sdk.ts";
import type { MoonproofBridgeHost } from "./moonproof-shim.ts";
import type {
  AuditedFinding,
  CallOutcome,
  ContractSurface,
  CoverageSummary,
  DeployedSummary,
  DevAccount,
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
import { type PlaygroundSession, startSession } from "./session.ts";
import type { SETTINGS } from "./settings.ts";
import type { BuiltContract, CompactToolchain } from "./toolchain.ts";
import { type Transaction, callTransaction, deployTransaction } from "./transactions.ts";
import { createPlaygroundWalletRegistry } from "./wallet-registry.ts";
import { MANIFEST, analysisTabUri, contractNameFromPath, contractTabUri, parseContractTab } from "./workspace.ts";

/** Where the dApp preview runs on an origin of its own; empty when running in sandboxed `srcdoc` mode. */
export const PREVIEW_ORIGIN = import.meta.env.VITE_PREVIEW_ORIGIN ?? "";
/** Fallback origin label shown in wallet approval dialogs when `PREVIEW_ORIGIN` is empty. */
export const PREVIEW_REVIEW_ORIGIN = PREVIEW_ORIGIN || "dApp preview (sandboxed)";

/** Where a contract's page is: its tab, and the member chosen in it. */
export interface ContractFocus {
  readonly section: string;
  readonly member?: string;
}

type AutoDeploy = ExampleWorkspace["autoDeploy"];

/**
 * The Midnight side of the playground: the simulator worker, the network and
 * wallet a call goes through, the contracts the project builds, the run log,
 * and each compiled contract's audit, profile and coverage. `App.tsx` lays it
 * out on the playground; this holds its state and its actions.
 */
export function moonproofDomain(
  playground: Playground,
  settings: Settings<typeof SETTINGS>,
  toolchain: CompactToolchain,
) {
  const { fs, documents: docs } = playground;

  const log = (level: LogEntry["level"], text: string) => playground.log("Moonproof", level, text);

  /** What the last build made, loaded into the simulator again when its worker starts over. */
  let built: readonly BuiltContract[] = [];
  async function load(into: PlaygroundSession): Promise<void> {
    await into.call("clearAll", []);
    for (const contract of built) {
      await into.call("registerCborBase64", [contract.name, contract.mpir, contract.zkir]);
    }
  }
  const session = startSession(load);

  // The network survives a reload, as the project does; its wallet key is opened again by hand.
  const [target, setTarget] = persisted<NetworkTarget>("moonproof-playground:network", NETWORK_PRESETS[0]!);
  const [remoteStatus, setRemoteStatus] = createSignal<RemoteNetworkStatus | undefined>();
  const [discoveredWallets, setDiscoveredWallets] = createSignal<DiscoveredMidnightWallet[]>([]);
  const [walletPickerOpen, setWalletPickerOpen] = createSignal(false);
  const [vault, setVault] = persisted<readonly DevWalletKey[]>(
    WALLET_VAULT_KEY,
    initialWalletVault(),
  );
  const [blockfrostKeys, setBlockfrostKeys] = persistedSession<Readonly<Record<string, string>>>(
    "moonproof.blockfrost",
    {},
  );
  const blockfrostKey = (networkId: string): string => untrack(blockfrostKeys)[networkId] ?? "";
  const proofServerMode = () => settings.values().proofServer;
  const [customProofServer, setCustomProofServer] = persisted("moonproof-playground:proof-server", "");
  /** Where proofs are made: this machine's server, the network's, or the one given by its URL. */
  const proofServerUrl = (): string => {
    const mode = proofServerMode();
    const t = target();
    if (mode === "network" && t.kind === "remote" && t.proofServerUrl !== undefined) return t.proofServerUrl;
    if (mode === "custom" && customProofServer().trim() !== "") return customProofServer().trim();
    return LOCAL_PROOF_SERVER_URL;
  };
  const [proofServerStatus, setProofServerStatus] = createSignal<
    ProofServerProbeResult | undefined
  >();
  const [liveSession, setLiveSession] = createSignal<LiveWalletSession | undefined>();
  const [liveWallet, setLiveWallet] = createSignal<LiveWalletSnapshot | undefined>();
  const [walletBusy, setWalletBusy] = createSignal(false);
  const [remoteDeployed, setRemoteDeployed] = createSignal<RemoteDeployedInstance[]>([]);
  /**
   * The contracts deployed or joined on each network, kept across reloads:
   * a contract on a network outlives the page, and the wallet joins it again
   * when one of its keys opens there.
   */
  const [networkDeployments, setNetworkDeployments] = persisted<
    readonly { readonly networkId: string; readonly contractName: string; readonly address: string }[]
  >("moonproof-playground:network-deployments", []);

  function rememberDeployment(inst: RemoteDeployedInstance): void {
    setNetworkDeployments((prev) => [
      { networkId: inst.networkId, contractName: inst.contractName, address: inst.address },
      ...prev.filter((one) => !(one.address === inst.address && one.networkId === inst.networkId)),
    ]);
  }

  /** Joins the network's remembered contracts through `sess`, whose worker holds no handle to them yet. */
  async function rejoinDeployments(sess: LiveWalletSession, networkId: string): Promise<void> {
    setRemoteDeployed((prev) => prev.filter((one) => one.networkId !== networkId));
    for (const record of untrack(networkDeployments).filter((one) => one.networkId === networkId)) {
      const surf = untrack(compiled).find((c) => c.name === record.contractName);
      if (surf === undefined) continue;
      try {
        const inst = await sess.joinContract(surf, record.address);
        setRemoteDeployed((prev) => [...prev.filter((one) => one.address !== inst.address), inst]);
      } catch (err) {
        const why = err instanceof Error ? err.message : String(err);
        log("warn", `[REMOTE ${sess.target.label}] ${record.contractName} at 0x${record.address} is gone: ${why}`);
        setNetworkDeployments((prev) => prev.filter((one) => one !== record));
      }
    }
  }

  const [networkInfo, setNetworkInfo] = createSignal<NetworkStateInfo | undefined>();
  const [accounts, setAccounts] = createSignal<DevAccount[]>([]);
  const [activeAccount, setActiveAccount] = createSignal("alice");
  const [compiled, setCompiled] = createSignal<ContractSurface[]>([]);
  const [deployed, setDeployed] = createSignal<DeployedSummary[]>([]);
  const [simRevision, setSimRevision] = createSignal(0);
  const [busy, setBusy] = createSignal(false);

  const [focusedContract, setFocusedContract] = createSignal<string | undefined>();
  /** Each compiled contract's analysis, kept for all of them so no page waits on another. */
  const [analyses, setAnalyses] = createSignal<ReadonlyMap<string, ContractAnalysis>>(new Map());
  const [analysing, setAnalysing] = createSignal(false);
  const [analysisError, setAnalysisError] = createSignal<string | undefined>();
  /** Whether the gutter draws coverage. */
  const [showCoverage, setShowCoverage] = createSignal(false);
  /** The section and member each contract's page shows, kept while its tab is closed. */
  const [contractFocus, setContractFocus] = createSignal<ReadonlyMap<string, ContractFocus>>(
    new Map(),
  );

  const runs = runLogStore<Transaction>({ key: () => `moonproof-playground/${playground.project().key}` });
  const [run, setRun] = createSignal<string | undefined>();
  /** The run log entry each call outcome made, so a page holding the outcome can show its run. */
  const runOfOutcome = new WeakMap<CallOutcome, string>();

  let remoteProbeAbort: AbortController | undefined;

  // A contract's source in front is the one the Analysis panel is about.
  createEffect(
    () => docs.active(),
    (active) => {
      const name = active === undefined ? undefined : contractNameFromPath(active);
      if (name !== undefined && untrack(compiled).some((c) => c.name === name)) {
        setFocusedContract(name);
      }
    },
  );

  // As `moonproof watch` does: an edit to a contract or the manifest builds
  // the project again, so the bindings, the simulator and the analysis follow
  // it. The pause is an editor's, where every keystroke writes the file.
  let rebuild: ReturnType<typeof setTimeout> | undefined;
  const stopWatching = fs.onChange((change) => {
    if (change.kind === "load") return;
    const sources = [change.path, change.to].filter(
      (path): path is string => path !== undefined && (path.endsWith(".compact") || path === MANIFEST),
    );
    if (sources.length === 0) return;
    if (rebuild !== undefined) clearTimeout(rebuild);
    rebuild = setTimeout(() => void playground.build(), 1000);
  });

  onCleanup(() => {
    if (rebuild !== undefined) clearTimeout(rebuild);
    stopWatching();
    remoteProbeAbort?.abort();
    untrack(liveSession)?.dispose();
    session.dispose();
  });

  onSettled(() => {
    const restored = untrack(target);
    if (restored.kind === "remote") void probeActiveRemote(restored);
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

  // A remote network's proofs go where the settings say; probe that server when either changes.
  createEffect(
    () => (target().kind === "remote" ? proofServerUrl() : undefined),
    (url) => {
      if (url === undefined) setProofServerStatus(undefined);
      else void probeActiveProofServer(url);
    },
  );

  async function chooseProofServerUrl(): Promise<void> {
    const answer = await confirm({
      title: "A proof server by its URL",
      description: "Proofs for a Midnight network are made there; the Settings tab's Proof server switches to it.",
      confirmLabel: "Use this proof server",
      field: {
        kind: "text",
        label: "URL",
        placeholder: LOCAL_PROOF_SERVER_URL,
        defaultValue: untrack(customProofServer),
      },
    });
    const url = answer?.value.trim() ?? "";
    if (url === "") return;
    setCustomProofServer(url);
    settings.set("proofServer", "custom");
  }

  const selectNetworkTarget = (next: NetworkTarget) => {
    setTarget(next);
    setDiscoveredWallets(discoverBrowserWallets());
    disconnectLiveWallet();
    if (next.kind === "remote") {
      void probeActiveRemote(next);
    } else {
      remoteProbeAbort?.abort();
      setRemoteStatus(undefined);
    }
  };

  /** A deployed contract's private state for `account`: the simulator's, or on a network the dev wallet's. */
  async function readPrivateStateOn(address: string, account: string): Promise<unknown> {
    const t = untrack(target);
    if (t.kind === "local") return session.call("readPrivateState", [address, account]);
    const inst = untrack(remoteDeployed).find((one) => one.address === address && one.networkId === t.networkId);
    const live = untrack(liveSession);
    if (inst === undefined || live === undefined) {
      throw new Error(`Open the dev wallet key that deployed 0x${address} on ${t.label} to read its private state.`);
    }
    return live.readPrivateState(inst);
  }

  const connectDevWallet = async (profile: DevWalletKey): Promise<LiveWalletSession> => {
    const t = target();
    if (t.kind !== "remote") {
      throw new Error(
        "Switch to a remote Midnight network (Local Dev Harness, Preview, etc.) to sync a dev wallet key.",
      );
    }
    disconnectLiveWallet();
    setWalletBusy(true);
    try {
      log("info", `Opening Playground Dev Wallet "${profile.name}" on ${t.label} (syncing in Web Worker)…`);
      const sess = await LiveWalletSession.openDevWallet(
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
        `Synced ${snap.name}: ${nightText(snap.nightBalance)} NIGHT · ${dustText(snap.dustBalance)} DUST (${snap.unshieldedAddress.slice(0, 18)}…)`,
      );
      toast.success(`Synced ${snap.name} on ${t.label}`);
      await rejoinDeployments(sess, t.networkId);
      return sess;
    } catch (err) {
      const msg = err instanceof Error ? err.message : String(err);
      log("error", `Dev wallet sync failed: ${msg}`);
      toast.error(msg);
      throw err;
    } finally {
      setWalletBusy(false);
    }
  };

  const createDevWalletKey = async (
    name: string,
    kind: "seed" | "mnemonic",
    secret?: string,
    autoConnect = true,
  ): Promise<DevWalletKey> => {
    let resolvedSecret = secret?.trim();
    if (!resolvedSecret) {
      resolvedSecret =
        kind === "mnemonic" ? await session.call("generateMnemonic", [24]) : randomSeedHex();
    }
    const profile: DevWalletKey = {
      id: `wallet-${Date.now()}-${Math.random().toString(36).slice(2, 6)}`,
      name,
      kind,
      secret: resolvedSecret,
      createdAt: Date.now(),
    };
    setVault([...vault(), profile]);
    toast.success(`Saved dev wallet key "${name}"`);
    if (autoConnect && target().kind === "remote") {
      await connectDevWallet(profile).catch(() => {});
    }
    return profile;
  };

  const deleteDevWalletKey = (id: string) => {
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

  // Unified Midnight Wallet Registry (`@moonproof/sdk/wallet`) bridging the dev wallet,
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
      createDevWalletKey(label ?? `Wallet ${untrack(vault).length + 1}`, "seed", undefined, false),
    getLiveSession: () => untrack(liveSession),
    getLiveWallet: () => untrack(liveWallet),
    connectDevWallet: (profile) => connectDevWallet(profile),
    connectExtensionWallet: (key) => connectExtensionWallet(key),
    disconnectLiveWallet,
  });

  onCleanup(() => {
    playgroundWallet.dispose();
  });

  createEffect(
    () => [target(), accounts(), activeAccount(), liveSession(), liveWallet(), vault()] as const,
    () => untrack(() => playgroundWallet.syncFromHost()),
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
      throw new Error("Connect your Playground Dev Wallet or browser extension first.");
    }
    if (!surf) {
      throw new Error(`Contract "${contractName}" is not compiled.`);
    }
    setBusy(true);
    try {
      log("info", `[REMOTE ${sess.target.label}] Deploying ${contractName} via @moonproof/node (proving at ${sess.proofServerUrl})…`);
      const inst = await sess.deployContract(surf, { args, privateState, witnesses });
      setRemoteDeployed((prev) => [inst, ...prev]);
      rememberDeployment(inst);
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
      rememberDeployment(inst);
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

  function keep(contract: string, change: (before: ContractAnalysis) => ContractAnalysis): void {
    setAnalyses((before) => {
      const held = before.get(contract);
      return held === undefined ? before : new Map(before).set(contract, change(held));
    });
  }

  /** The project's `moonproof.toml`, whose `[audit] allow` the audit honours. */
  const manifest = (): string | undefined => fs.read(MANIFEST);

  /** Audits and profiles a compiled contract, keeping what calls already observed and covered. */
  async function analyse(contract: string): Promise<ContractAnalysis> {
    const [audit, profile] = await Promise.all([
      session.call("audit", [contract, manifest()]),
      session.call("profile", [contract]),
    ]);
    const instance = untrack(deployed).find((d) => d.contractName === contract);
    const coverage = instance === undefined ? undefined : await session.call("coverage", [instance.address]);
    const held = untrack(analyses).get(contract);
    const next: ContractAnalysis = {
      contract,
      audit,
      profile,
      at: Date.now(),
      observed: held?.observed ?? [],
      coverage: coverage ?? held?.coverage,
    };
    setAnalyses((before) => new Map(before).set(contract, next));
    return next;
  }

  /** Analyses every compiled contract; a failure is the panel's to show, the rest still analysed. */
  async function analyseAll(): Promise<void> {
    setAnalysing(true);
    setAnalysisError(undefined);
    try {
      const names = untrack(compiled).map((c) => c.name);
      const failed: string[] = [];
      for (const name of names) {
        try {
          await analyse(name);
        } catch (err) {
          failed.push(`${name}: ${err instanceof Error ? err.message : String(err)}`);
        }
      }
      setAnalyses((before) => new Map([...before].filter(([name]) => names.includes(name))));
      if (failed.length > 0) {
        const reason = failed.join("; ");
        setAnalysisError(reason);
        log("error", `The analysis failed: ${reason}`);
      }
    } finally {
      setAnalysing(false);
    }
  }

  async function coverageOf(contract: string, address: string): Promise<CoverageSummary> {
    const summary = await session.call("coverage", [address]);
    keep(contract, (before) => ({ ...before, coverage: summary }));
    return summary;
  }

  /**
   * Lets a finding through, as `moonproof.toml`'s `[audit] allow`, after
   * showing the change; the analysis then shows it as allowed.
   */
  async function allow(finding: AuditedFinding): Promise<void> {
    const key = allowKey(finding);
    const before = manifest() ?? "";
    const after = await session.call("allowInManifest", [before, key]);
    const ok = await confirm({
      title: `Allow ${finding.rule_id} in ${finding.circuit}?`,
      description: `Adds "${key}" to [audit] allow in ${MANIFEST}, so the audit lets this disclosure through.`,
      confirmLabel: "Allow",
    });
    if (!ok) return;
    fs.write(MANIFEST, after);
    log("info", `Allowed ${key} in ${MANIFEST}`);
    await analyseAll();
  }

  /** Takes an entry out of `[audit] allow`. */
  async function disallow(key: string): Promise<void> {
    const before = manifest();
    if (before === undefined) return;
    fs.write(MANIFEST, await session.call("disallowInManifest", [before, key]));
    log("info", `Removed ${key} from ${MANIFEST}`);
    await analyseAll();
  }

  /**
   * Builds the project's contracts with the toolchain and loads them into a
   * fresh simulator, then analyses each: the playground's build task.
   */
  async function buildContracts(context: PlaygroundBuildContext): Promise<readonly Problem[]> {
    context.progress("Compiling with compactc");
    const result = await toolchain.build(context.fs);
    if (context.signal.aborted) return result.problems;
    for (const [path, content] of result.generated) {
      context.fs.write(path, content);
      context.log("info", `Generated ${path}`);
    }
    built = result.contracts;
    context.progress("Loading the simulator");
    await load(session);
    for (const contract of result.contracts) {
      context.log(
        "info",
        `Loaded ${contract.name}: contract.mpir and ${plural(Object.keys(contract.zkir).length, "circuit")}`,
      );
    }
    await syncSimulatorState();
    context.progress("Analysing");
    const first = result.contracts[0]?.name;
    if (first !== undefined && !result.contracts.some((c) => c.name === untrack(focusedContract))) {
      setFocusedContract(first);
    }
    await analyseAll();
    return result.problems;
  }

  /** A project came in front: build it, and deploy an example's contract as the example asks. */
  function opened(project: PlaygroundOpened): void {
    setRun(undefined);
    setAnalyses(new Map());
    setAnalysisError(undefined);
    setFocusedContract(undefined);
    setShowCoverage(false);
    built = [];
    playground.repl()?.clear();
    const example =
      project.how === "example" ? EXAMPLES.find((one) => one.id === project.template) : undefined;
    void playground.build().then(async (problems) => {
      const autoDeploy = example?.autoDeploy;
      if (problems === undefined || autoDeploy === undefined) return;
      if (!untrack(compiled).some((one) => one.name === autoDeploy.contract)) return;
      await deployContract(
        autoDeploy.contract,
        autoDeploy.args ?? [],
        autoDeploy.privateState ?? null,
        autoDeploy.witnesses ?? {},
      );
    });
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
    setFocusedContract(contractName);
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
      await coverageOf(dep.contractName, dep.address);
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
    recordCall(out, args, options.witnesses, untrack(target).label);
    const run = runOfOutcome.get(out);
    const seen: ObservedLeak[] = out.dynamicLeaks.map((leak, at) => ({
      id: `${out.contractName}:observed:${run ?? String(Date.now())}:${String(at)}`,
      circuit: out.circuit,
      leak,
      run,
    }));
    if (!out.simulated) {
      keep(out.contractName, (before) => ({
        ...before,
        coverage: out.coverage,
        observed: [...seen, ...before.observed],
      }));
    } else if (seen.length > 0) {
      keep(out.contractName, (before) => ({ ...before, observed: [...seen, ...before.observed] }));
    }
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
      const wallet = playgroundWallet.registry.get("moonproof-dev-wallet");
      if (wallet === undefined) throw new Error("The playground has no wallet.");
      return wallet.connect(networkId);
    },
    walletName: () =>
      untrack(target).kind === "local"
        ? untrack(activeAccount)
        : (untrack(liveWallet)?.name ?? "No dev wallet key open"),
    origin: PREVIEW_REVIEW_ORIGIN,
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
    analyse,
    coverage: coverageOf,
    runTests: async () => {
      await playground.tests.run();
      return playground.tests.tests();
    },
  });

  /** The contract an action without one is about: the one in front, else the first compiled. */
  const currentContract = (): string | undefined => focusedContract() ?? compiled()[0]?.name;

  /** The row the Analysis panel is asked to choose: a finding, a circuit, a contract. */
  const [analysisSelection, setAnalysisSelection] = createSignal<string | undefined>();

  /** Shows the Analysis panel, on a contract and the row given. */
  const showAnalysis = (contract = untrack(currentContract), row?: string) => {
    if (contract !== undefined) setFocusedContract(contract);
    setAnalysisSelection(row ?? (contract === undefined ? undefined : `contract:${contract}`));
    playground.layout()?.showPanel("analysis");
  };

  /** Opens a contract's analysis as a report in the editor. */
  const openReport = (contract = untrack(currentContract)) => {
    if (contract !== undefined) docs.open(analysisTabUri(contract));
  };

  /** The gutter's coverage of a workspace file: its contract's, while coverage is shown. */
  const coverageFor = (path: string) => {
    if (!showCoverage()) return undefined;
    const name = contractNameFromPath(path);
    const summary = name === undefined ? undefined : analyses().get(name)?.coverage;
    return summary === undefined ? undefined : editorCoverage(summary);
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
    if (invocation.command === "moonproof.profile") {
      showAnalysis();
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
    else if (choice.kind === "vault") void connectDevWallet(choice.profile).catch(() => {});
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
      title: choices.target.kind === "local" ? "Choose account" : "Choose a dev wallet key",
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
        { label: "Deploy the contract", onSelect: deployFocused },
        { label: "Open the contract's page", onSelect: inspectCurrent },
        { label: "Show analysis", onSelect: () => showAnalysis() },
        { label: "Analyse again", onSelect: () => void analyseAll() },
        { label: "Open analysis report", onSelect: () => openReport() },
        showCoverage()
          ? { label: "Hide coverage", onSelect: () => setShowCoverage(false) }
          : { label: "Show coverage", onSelect: () => setShowCoverage(true) },
        { label: "Choose network…", onSelect: () => void chooseNetwork() },
        { label: "Choose account…", onSelect: () => void chooseAccount() },
        { label: "Watch an indexer by its URL…", onSelect: () => void chooseCustomIndexer() },
        { label: "Use a proof server by its URL…", onSelect: () => void chooseProofServerUrl() },
        { label: "Set the Blockfrost key…", onSelect: () => void askBlockfrostKey() },
        { label: "Mine a block", onSelect: () => void mine(1) },
        { label: "Snapshot the simulator…", onSelect: () => void takeSnapshot() },
        { label: "Revert to a snapshot…", onSelect: () => void chooseSnapshot() },
      ],
    },
  ]);

  const warp = async (secs: number) => {
    await session.call("warp", [secs]);
    await syncSimulatorState();
    toast.success(`Warped the clock ${String(secs)}s on`);
  };

  const mine = async (blocks: number) => {
    await session.call("mineBlocks", [blocks]);
    await syncSimulatorState();
  };

  async function chooseSnapshot(): Promise<void> {
    const snapshots = untrack(networkInfo)?.snapshots ?? [];
    if (snapshots.length === 0) {
      toast.info("No snapshot yet: take one with Snapshot the simulator.");
      return;
    }
    const id = await quickPick({
      title: "Revert to a snapshot",
      groups: [
        {
          id: "snapshots",
          label: "Snapshots",
          options: snapshots.map((snap) => ({
            id: String(snap.id),
            label: snap.label,
            description: `#${String(snap.id)}, block ${String(snap.blockHeight)}`,
          })),
        },
      ],
    });
    if (id === undefined) return;
    await session.call("revertSnapshot", [Number(id)]);
    await syncSimulatorState();
    toast.success(`Reverted to snapshot #${id}`);
  }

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
    focusedContract,
    setFocusedContract,
    analyses,
    analysing,
    analysisError,
    analyse,
    analyseAll,
    analysisSelection,
    setAnalysisSelection,
    allow,
    disallow,
    showCoverage,
    setShowCoverage,
    coverageFor,
    openReport,
    buildContracts,
    mine,
    chooseSnapshot,
    chooseProofServerUrl,
    customProofServer,
    contractFocus,
    setContractFocus,
    networkChoices,
    accountChoices,
    replCommands,
    previewHost,
    opened,
    lensCommand,
    syncSimulatorState,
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
    probeActiveProofServer,
    connectDevWallet,
    readPrivateStateOn,
    createDevWalletKey,
    deleteDevWalletKey,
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
