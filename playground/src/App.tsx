import {
  ArcProvider,
  Button,
  type CommandMenuGroup,
  EmptyState,
  IconButton,
  SettingsView,
  ShareDialog,
  type SourceLocation,
  ThemeToggle,
  ToolbarSeparator,
  confirm,
  defineSettings,
  quickPick,
  toast,
  useCommands,
} from "@barqjs/arc";
import { languageLabel, languageOfPath, portTransport } from "@barqjs/arc-code";
import {
  MonacoEditor,
  type MonacoInlineAnnotation,
  defineMonacoLanguage,
  editorCommands,
  monacoLanguageClient,
} from "@barqjs/arc-monaco";
import {
  PREVIEW_COMPILER,
  PREVIEW_REFRESH,
  type PreviewConsole,
  PreviewConsoleView,
  PreviewFrame,
  type PreviewServer,
  previewConsole,
  previewServer,
} from "@barqjs/arc-playground";
import { place } from "@barqjs/arc/style";
import {
  ConsoleLogView,
  DocumentArea,
  type DocumentEditor,
  FileExplorer,
  type LogEntry,
  type OpenOptions,
  Pane,
  ProblemsPanel,
  Repl,
  type ReplHandle,
  RunLog,
  StatusBar,
  StatusBarItem,
  type StatusCursor,
  type TestNode,
  TestResults,
  type VirtualFsEntry,
  Workbench,
  type WorkbenchHandle,
  type WorkbenchPanel,
  type WorkbenchView,
  WorkspaceSearch,
  nameOf,
  openDocuments,
  problemCounts,
  runLogStore,
  syncDocuments,
  virtualFs,
  workspaceProblems,
} from "@barqjs/arc-workbench";
import {
  type Child,
  Show,
  createEffect,
  createMemo,
  createSignal,
  onCleanup,
  onSettled,
  untrack,
} from "@barqjs/core";
import { Box } from "@barqjs/lucide/icons/box";
import { Copy } from "@barqjs/lucide/icons/copy";
import { Download } from "@barqjs/lucide/icons/download";
import { Eraser } from "@barqjs/lucide/icons/eraser";
import { FileCode } from "@barqjs/lucide/icons/file-code";
import { FileCog } from "@barqjs/lucide/icons/file-cog";
import { FileText } from "@barqjs/lucide/icons/file-text";
import { Files } from "@barqjs/lucide/icons/files";
import { Flame } from "@barqjs/lucide/icons/flame";
import { FlaskConical } from "@barqjs/lucide/icons/flask-conical";
import { Folder } from "@barqjs/lucide/icons/folder";
import { FolderOpen } from "@barqjs/lucide/icons/folder-open";
import { Globe } from "@barqjs/lucide/icons/globe";
import { Play } from "@barqjs/lucide/icons/play";
import { Rocket } from "@barqjs/lucide/icons/rocket";
import { RotateCw } from "@barqjs/lucide/icons/rotate-cw";
import { Search } from "@barqjs/lucide/icons/search";
import { Settings as SettingsIcon } from "@barqjs/lucide/icons/settings";
import { Share2 } from "@barqjs/lucide/icons/share-2";
import { Wallet as WalletIcon } from "@barqjs/lucide/icons/wallet";
import { persisted, persistedSession } from "@barqjs/primitives/storage";
import { readUrlState } from "@barqjs/primitives/url-state";
import * as monaco from "monaco-editor";
import { ConnectDialog } from "@moonproof/wallet-ui";

import { CONSOLE_STARTERS, consoleCommands } from "./compact/console.ts";
import { COMPACT } from "./compact/language.ts";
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
} from "./compact/live-sdk.ts";
import type { MoonproofBridgeHost } from "./compact/moonproof-shim.ts";
import {
  type AuditResultBundle,
  type CallOutcome,
  type ContractProfileReport,
  type ContractSurface,
  type CoverageSummary,
  type DeployedSummary,
  type DevAccount,
  type DynamicLeakFinding,
  type Files as WorkspaceFiles,
  type NetworkStateInfo,
} from "./compact/protocol.ts";
import {
  type SavedProject,
  deleteSavedProject,
  exportProjectZip,
  listSavedProjects,
  saveProject,
} from "./compact/projects.ts";
import {
  NETWORK_PRESETS,
  discoverBrowserWallets,
  probeRemoteNetwork,
  type DiscoveredMidnightWallet,
  type NetworkTarget,
  type RemoteNetworkStatus,
} from "./compact/remote.ts";
import { startSession } from "./compact/session.ts";
import { discoverTsTestNode, runTsTestFile } from "./compact/ts-tests.ts";
import {
  TRANSACTION_KINDS,
  type Transaction,
  callTransaction,
  deployTransaction,
} from "./compact/transactions.ts";
import { createPlaygroundWalletRegistry } from "./compact/wallet-registry.ts";
import {
  ROOT_URI,
  SHARE_KEY,
  hasApp,
  contractNameFromPath,
  contractTabUri,
  filesToTree,
  isCompact,
  isContractTab,
  isTsTest,
  parseContractTab,
  pathOf,
  uriOf,
} from "./compact/workspace.ts";
import { BUNDLED_CONTRACTS } from "./examples/bundled-artifacts.ts";
import { DEFAULT_EXAMPLE, EXAMPLES, type ExampleWorkspace } from "./examples/index.ts";
import { moonproofPreviewAdapter } from "./preview/adapter.ts";
import { moonproofPackages } from "./preview/packages.ts";
import { THEME } from "./theme.ts";
import { type AccountChoice, AccountPicker, accountGroups, accountOf, accountValue } from "./views/AccountPicker.tsx";
import { AuditProfileView } from "./views/AuditProfileView.tsx";
import { ContractPage } from "./views/ContractPage.tsx";
import { ContractsView } from "./views/ContractsView.tsx";
import { DeployView } from "./views/DeployView.tsx";
import { NetworkPicker, networkGroups, networkMeta, networkOf, networkTone } from "./views/NetworkPicker.tsx";
import { ProjectDialog } from "./views/ProjectDialog.tsx";
import { TransactionDetail } from "./views/TransactionDetail.tsx";
import { WalletView } from "./views/WalletView.tsx";

/** Where a contract's page is: its tab, and the member chosen in it. */
interface ContractFocus {
  readonly section: string;
  readonly member?: string;
}

interface SharedWorkspacePayload {
  readonly name?: string;
  readonly entry?: string;
  readonly contracts?: readonly string[];
  readonly files: Record<string, string>;
}

/** Exact VirtualFsEntry icon mapper matching @barqjs/arc-workbench (`kind: "folder" | "file"`). */
function fileIcon(entry: VirtualFsEntry, expanded: boolean): Child {
  if (entry.kind === "folder") return expanded ? <FolderOpen /> : <Folder />;
  if (entry.path.endsWith(".compact")) return <FileCode />;
  if (entry.path.endsWith(".test.ts") || entry.path.endsWith(".test.tsx")) return <FlaskConical />;
  if (entry.path.endsWith(".toml") || entry.path.endsWith(".json")) return <FileCog />;
  if (entry.path.endsWith(".ts") || entry.path.endsWith(".tsx")) return <FileCode />;
  return <FileText />;
}

/** Whether the Compact server shows its lenses, kept between visits. */
const SETTINGS = {
  lenses: {
    label: "Circuit lenses",
    description: "Over each exported circuit: call it, and its size once profiled.",
    type: "boolean",
    default: true,
    commands: { on: "Show circuit lenses", off: "Hide circuit lenses" },
  },
} as const;

function serverSettings(settings: { lenses: boolean }): Record<string, unknown> {
  return { codeLens: { run: settings.lenses } };
}

function filesOf(fs: ReturnType<typeof virtualFs>): WorkspaceFiles {
  const out: Record<string, string> = {};
  for (const path of fs.files()) {
    out[path] = fs.read(path) ?? "";
  }
  return out;
}

/** Where the dApp preview runs, on an origin of its own; empty when this build has none. */
const PREVIEW_ORIGIN = import.meta.env.VITE_PREVIEW_ORIGIN ?? "";

function PlaygroundWorkbench() {
  defineMonacoLanguage(monaco, COMPACT);

  const initialExample = DEFAULT_EXAMPLE;
  const initialFiles = initialExample.files;
  const initialName = initialExample.name;
  const initialEntry = initialExample.entry;
  const initialContracts = initialExample.contracts;

  const fs = virtualFs(filesToTree(initialFiles));
  const session = startSession(() => loadWorkspaceContracts(untrack(activeContracts)));

  const [projectId, setProjectId] = createSignal<string>(initialExample.id);
  const [projectName, setProjectName] = createSignal<string>(initialName);
  const [activeContracts, setActiveContracts] = createSignal<readonly string[]>(initialContracts);
  const docs = openDocuments({ fs, initial: initialEntry ? [initialEntry] : [] });
  const [revision, setRevision] = createSignal(0);
  const [cursor, setCursor] = createSignal<StatusCursor | undefined>();

  // Dialogs
  const [projectsOpen, setProjectsOpen] = createSignal(false);
  const [shareOpen, setShareOpen] = createSignal(false);
  const [walletPickerOpen, setWalletPickerOpen] = createSignal(false);
  const [savedProjects, setSavedProjects] = createSignal<SavedProject[]>([]);

  // Network, wallet & simulator state
  const [target, setTarget] = createSignal<NetworkTarget>(NETWORK_PRESETS[0]!);
  const [remoteStatus, setRemoteStatus] = createSignal<RemoteNetworkStatus | undefined>();
  const [discoveredWallets, setDiscoveredWallets] = createSignal<DiscoveredMidnightWallet[]>([]);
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

  // Audit, ZKIR profile, coverage, traces, transactions, tests, logs
  const [focusedContract, setFocusedContract] = createSignal<string | undefined>(
    initialContracts[0],
  );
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

  const runs = runLogStore<Transaction>({ key: () => `moonproof-playground/${projectId()}` });
  const [run, setRun] = createSignal<string | undefined>();
  /** The run log entry each call outcome made, so a page holding the outcome can show its run. */
  const runOfOutcome = new WeakMap<CallOutcome, string>();
  const [tests, setTests] = createSignal<TestNode[]>([]);
  const [testsRunning, setTestsRunning] = createSignal(false);
  const [outputLog, setOutputLog] = createSignal<LogEntry[]>([]);

  let layout: WorkbenchHandle | undefined;
  let replHandle: ReplHandle | undefined;
  let remoteProbeAbort: AbortController | undefined;
  const settings = defineSettings("moonproof-playground", SETTINGS);
  const [editorsByPath, setEditorsByPath] = createSignal<
    ReadonlyMap<string, monaco.editor.IStandaloneCodeEditor>
  >(new Map(), { ownedWrite: true });

  const log = (level: LogEntry["level"], text: string) => {
    setOutputLog((prev) => [
      ...prev.slice(-199),
      { id: `${Date.now()}-${Math.random()}`, level, text, time: Date.now() },
    ]);
  };

  // Dedicated Compact LSP Web Worker with full document sync, CodeLens, navigation & edits
  const lsp = monacoLanguageClient({
    monaco,
    transport: () => {
      const worker = new Worker(new URL("./worker/lsp.worker.ts", import.meta.url), {
        type: "module",
      });
      return Object.assign(portTransport(worker), {
        close: () => worker.terminate(),
      });
    },
    rootUri: ROOT_URI,
    languageId: "compact",
    initializationOptions: { compact: serverSettings(untrack(settings.values)) },
    onNavigate: (uri) => openFile(pathOf(uri)),
    onEdit: (uri, text) => {
      if (uri.startsWith(ROOT_URI)) {
        fs.write(pathOf(uri), text);
      }
    },
    onMessage: (msg) => {
      log(msg.type === "error" ? "error" : msg.type === "warning" ? "warn" : "info", msg.message);
    },
    onCommand: (inv) => {
      if (inv.command === "moonproof.callCircuit" || inv.command === "moonproof.inspectContract") {
        const [uri, circuit] = (inv.arguments ?? []) as unknown[];
        const name =
          (typeof uri === "string" ? contractNameFromPath(pathOf(uri)) : undefined) ??
          untrack(focusedContract) ??
          untrack(compiled)[0]?.name;
        if (name) {
          openContractInspector(
            name,
            undefined,
            typeof circuit === "string" ? { section: "circuits", member: circuit } : undefined,
          );
        }
        return true;
      }
      if (inv.command === "moonproof.openProfile" || inv.command === "moonproof.runAudit") {
        const name = untrack(focusedContract) ?? untrack(compiled)[0]?.name;
        if (name) void runAnalysisFor(name);
        layout?.showPanel("audit");
        return true;
      }
      return false;
    },
  });

  syncDocuments(lsp, fs, { root: ROOT_URI, languages: { compact: isCompact } });
  editorCommands(() => editorsByPath().get(docs.active() ?? ""));

  // A changed setting reaches the server at once; a new server reads it on `initialize`.
  createEffect(
    () => serverSettings(settings.values()),
    (compact, before) => {
      if (before === undefined) return;
      lsp.notify("workspace/didChangeConfiguration", { settings: { compact } });
    },
  );

  const stopWatchingFs = fs.onChange(() => setRevision((n) => n + 1));

  onCleanup(() => {
    stopWatchingFs();
    remoteProbeAbort?.abort();
    untrack(liveSession)?.dispose();
    lsp.dispose();
  });

  const appPresent = createMemo(() => hasApp(fs.files()));

  const testFiles = createMemo(() => {
    void revision();
    return fs.files().filter(isTsTest);
  });

  // Discover test suites whenever workspace files change
  createEffect(
    () => testFiles().map((p) => [p, fs.read(p) ?? ""] as const),
    (sources) => {
      setTests((prev) =>
        sources.map(([p, source]) => {
          const existing = prev.find((n) => n.id === p);
          if (existing && existing.status !== "queued") return existing;
          return discoverTsTestNode(p, source);
        }),
      );
    },
  );

  // Real remote Midnight Indexer GraphQL probe whenever a remote network is selected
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

  const handleChangeProofServerMode = (mode: ProofServerMode) => {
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

  const handleConnectInAppWallet = async (
    profile: InAppWalletProfile,
  ): Promise<LiveWalletSession> => {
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

  const handleCreateInAppWallet = async (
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
      await handleConnectInAppWallet(profile).catch(() => {});
    }
    return profile;
  };

  const handleDeleteInAppWallet = (id: string) => {
    if (liveWallet()?.walletId === id) {
      disconnectLiveWallet();
    }
    setVault(vault().filter((p) => p.id !== id));
    toast.info("Removed wallet from vault");
  };

  const handleConnectExtensionWallet = async (key: string): Promise<LiveWalletSession> => {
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
      handleCreateInAppWallet(
        label ?? `Wallet ${untrack(vault).length + 1}`,
        "seed",
        undefined,
        false,
      ),
    getLiveSession: () => untrack(liveSession),
    getLiveWallet: () => untrack(liveWallet),
    connectInAppWallet: (profile) => handleConnectInAppWallet(profile),
    connectExtensionWallet: (key) => handleConnectExtensionWallet(key),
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

  const handleSyncLiveWallet = async () => {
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

  const handleSendLiveTransfer = async (
    kind: "unshielded" | "shielded",
    recipient: string,
    amount: bigint,
  ) => {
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
    layout?.showPanel("transactions");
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

  // Sync simulator state helper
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
        lsp.notify("moonproof/setAuditFindings", {
          uri: docUri,
          findings: aud.report.findings.map((f) => ({
            rule: f.rule_id ?? f.rule,
            severity: f.severity,
            circuit: f.circuit,
            message: f.message,
            remediation: f.remediation ?? "",
          })),
        });
        lsp.notify("moonproof/setProfiles", {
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

  // Boot & load a workspace's bundled contracts into WASM
  const loadWorkspaceContracts = async (
    contractNames: readonly string[],
    autoDeploy?: ExampleWorkspace["autoDeploy"],
  ) => {
    setBusy(true);
    try {
      await session.call("clearAll", []);
      for (const name of contractNames) {
        const art = BUNDLED_CONTRACTS[name];
        if (!art) continue;
        await session.call("registerCborBase64", [name, art.cborBase64, art.zkir]);
        log(
          "info",
          `Loaded ${name} contract.mpir + ${Object.keys(art.zkir).length} ZKIR circuit(s)`,
        );
      }

      if (autoDeploy) {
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
      if (contractNames[0]) {
        await runAnalysisFor(contractNames[0]);
      }
    } catch (err) {
      const msg = err instanceof Error ? err.message : String(err);
      log("error", `WASM bootstrap error: ${msg}`);
      toast.error(msg);
    } finally {
      setBusy(false);
    }
  };

  // Initial boot once mounted
  onSettled(() => {
    setDiscoveredWallets(discoverBrowserWallets());
    void listSavedProjects().then(setSavedProjects);
    void readUrlState<SharedWorkspacePayload>({ key: SHARE_KEY }).then((shared) => {
      if (shared?.files && Object.keys(shared.files).length > 0) {
        fs.load(filesToTree(shared.files));
        setProjectId(`shared-${Date.now()}`);
        setProjectName(shared.name || "Shared Midnight Workspace");
        const contracts = shared.contracts ?? initialContracts;
        setActiveContracts(contracts);
        const entry =
          shared.entry && shared.files[shared.entry]
            ? shared.entry
            : Object.keys(shared.files).find(isCompact) ?? Object.keys(shared.files)[0];
        showWorkspace(entry, hasApp(Object.keys(shared.files)));
        setRevision((n) => n + 1);
        void loadWorkspaceContracts(contracts);
      } else {
        showWorkspace(initialEntry, hasApp(Object.keys(initialFiles)));
        void loadWorkspaceContracts(initialContracts, initialExample.autoDeploy);
      }
    });
  });

  // Switch active example workspace
  const switchToExample = async (ex: ExampleWorkspace) => {
    fs.load(filesToTree(ex.files));
    setProjectId(ex.id);
    setProjectName(ex.name);
    setActiveContracts(ex.contracts);
    showWorkspace(ex.entry, hasApp(Object.keys(ex.files)));
    setRun(undefined);
    setDynamicLeaks([]);
    setInlineAnnotations(new Map());
    replHandle?.clear();
    setRevision((n) => n + 1);
    await loadWorkspaceContracts(ex.contracts, ex.autoDeploy);
    toast.success(`Loaded "${ex.name}"`);
  };

  const switchToSaved = async (proj: SavedProject) => {
    fs.load(filesToTree(proj.files));
    setProjectId(proj.id);
    setProjectName(proj.name);
    setActiveContracts(proj.contracts);
    const entry = proj.entry && proj.files[proj.entry] ? proj.entry : Object.keys(proj.files)[0];
    showWorkspace(entry, hasApp(Object.keys(proj.files)));
    setRun(undefined);
    replHandle?.clear();
    setRevision((n) => n + 1);
    await loadWorkspaceContracts(proj.contracts);
    toast.success(`Opened saved workspace "${proj.name}"`);
  };

  const persistCurrentWorkspace = async () => {
    const proj: SavedProject = {
      id: untrack(projectId),
      name: untrack(projectName),
      updatedAt: Date.now(),
      entry: untrack(docs.active) ?? fs.files()[0] ?? "",
      contracts: untrack(activeContracts),
      files: filesOf(fs),
    };
    await saveProject(proj);
    setSavedProjects(await listSavedProjects());
  };

  const showWorkspace = (entry: string | undefined, hasApp: boolean) => {
    docs.close(docs.list());
    if (entry) docs.open(entry);
    layout?.toggleAside(hasApp);
  };

  const openFile = (path: string, options?: OpenOptions) => {
    docs.open(path, options);
    const cname = contractNameFromPath(path);
    if (cname && compiled().some((c) => c.name === cname)) {
      void runAnalysisFor(cname);
    }
  };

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

  const goTo = (location: SourceLocation) => {
    const { uri, ...at } = location;
    openFile(pathOf(uri), { at, focus: true });
  };

  // Core simulator actions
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

  // Live bridge host powering real `@moonproof/node`, `@moonproof/sdk`, and `@moonproof/node/test`!
  const moonproofHost: MoonproofBridgeHost = {
    getActiveAccount: () => untrack(activeAccount),
    getAccounts: () => untrack(accounts),
    getNetwork: () => untrack(networkInfo),
    getCompiled: () => untrack(compiled),
    getDeployed: () => untrack(deployed),
    getTransactions: () => untrack(runs.entries).toReversed(),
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

  const previewAdapter = moonproofPreviewAdapter({
    simulator: moonproofHost,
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
    callLive: (request) =>
      callRemoteContractCircuit(request.address, request.circuitName, request.args),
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
  });
  const [preview, setPreview] = createSignal<
    { server: PreviewServer; console: PreviewConsole } | undefined
  >();
  createEffect(appPresent, (present) => {
    if (!present || PREVIEW_ORIGIN === "" || untrack(preview) !== undefined) return;
    void moonproofPackages().then((packages) => {
      if (untrack(preview) !== undefined) return;
      const server = previewServer({
        fs,
        wasmURL: PREVIEW_ORIGIN + PREVIEW_COMPILER,
        refreshURL: PREVIEW_ORIGIN + PREVIEW_REFRESH,
        npm: { packages },
        adapter: previewAdapter,
      });
      setPreview({ server, console: previewConsole({ server, origin: PREVIEW_ORIGIN }) });
    });
  });
  onCleanup(() => {
    untrack(preview)?.console.dispose();
    untrack(preview)?.server.dispose();
  });

  const runAllTests = async (paths = testFiles()): Promise<readonly TestNode[]> => {
    if (paths.length === 0) {
      toast.info("No *.test.ts files in this workspace.");
      return [];
    }
    setTestsRunning(true);
    try {
      const currentFiles = filesOf(fs);
      const updated: TestNode[] = [];
      let passed = 0;
      let failed = 0;
      for (const p of paths) {
        const suite = await runTsTestFile(p, currentFiles, moonproofHost);
        updated.push(suite);
        for (const c of suite.children ?? []) {
          if (c.status === "passed") passed++;
          else if (c.status === "failed") failed++;
        }
      }
      setTests(updated);
      await syncSimulatorState();
      if (failed === 0) {
        toast.success(`All ${passed} test(s) passed`);
      } else {
        toast.error(`${failed} test(s) failed (${passed} passed)`);
      }
      return updated;
    } finally {
      setTestsRunning(false);
    }
  };

  const commands = consoleCommands({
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
    runTests: () => runAllTests(),
  });

  const problems = workspaceProblems(lsp, { root: ROOT_URI });

  // Command Menu (⌘K) + global keyboard shortcuts
  const commandGroups = createMemo<CommandMenuGroup[]>(() => [
    {
      heading: "Midnight Actions",
      actions: [
        {
          label: "Deploy active contract",
          onSelect: () => {
            const name = focusedContract() ?? compiled()[0]?.name;
            if (name) {
              void deployContract(name).then((d) => {
                toast.success(`Deployed ${d.contractName} at 0x${d.address.slice(0, 8)}…`);
                openContractInspector(d.contractName, d.address);
              });
            }
          },
        },
        {
          label: "Open Contract Inspector (Circuits, Ledger & 9-Lang SDK)",
          onSelect: () => {
            const name = focusedContract() ?? compiled()[0]?.name;
            if (name) openContractInspector(name);
          },
        },
        {
          label: "Run Privacy Audit (MP001–MP005) & Halo2 ZKIR Profiler",
          onSelect: () => {
            const name = focusedContract() ?? compiled()[0]?.name;
            if (name) void runAnalysisFor(name);
            layout?.showPanel("audit");
          },
        },
        {
          label: "Run all workspace tests",
          onSelect: () => {
            layout?.showView("tests");
            void runAllTests();
          },
        },
        {
          label: "Save workspace",
          keys: "mod+s",
          onSelect: () =>
            void persistCurrentWorkspace().then(() => toast.success(`Saved ${untrack(projectName)}`)),
        },
      ],
    },
    {
      heading: "Workspace",
      actions: [
        { label: "Choose network…", onSelect: () => void chooseNetwork() },
        { label: "Choose account…", onSelect: () => void chooseAccount() },
        { label: "Open example…", onSelect: () => void chooseExample() },
        { label: "Watch an indexer by its URL…", onSelect: () => void chooseCustomIndexer() },
      ],
    },
    { heading: "Settings", actions: settings.commands() },
  ]);

  useCommands(commandGroups);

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
    else if (choice.kind === "vault") void handleConnectInAppWallet(choice.profile).catch(() => {});
    else void handleConnectExtensionWallet(choice.key).catch(() => {});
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

  async function chooseExample(): Promise<void> {
    const id = await quickPick({
      title: "Open example",
      value: projectId(),
      groups: [
        {
          id: "examples",
          label: "Examples",
          options: EXAMPLES.map((ex) => ({ id: ex.id, label: ex.name, description: ex.description })),
        },
      ],
    });
    const example = EXAMPLES.find((ex) => ex.id === id);
    if (example !== undefined) void switchToExample(example);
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
    const name = focusedContract() ?? compiled()[0]?.name;
    if (target().kind === "remote") {
      if (!liveSession()) {
        setWalletPickerOpen(true);
        return;
      }
      if (name) {
        void deployRemoteContract(name).then((d) => {
          toast.success(`Deployed ${d.contractName} to ${target().label} at 0x${d.address.slice(0, 8)}…`);
          openContractInspector(d.contractName, d.address);
        });
      }
      return;
    }
    if (name) {
      void deployContract(name).then((d) => {
        toast.success(`Deployed ${d.contractName} at 0x${d.address.slice(0, 8)}…`);
        openContractInspector(d.contractName, d.address);
      });
    }
  };

  const views: readonly WorkbenchView[] = [
    {
      id: "explorer",
      label: "Explorer",
      icon: <Files />,
      keys: "mod+shift+e",
      content: () => (
        <FileExplorer
          fs={fs}
          title="Explorer"
          icon={fileIcon}
          activePath={docs.active()}
          onOpen={openFile}
        />
      ),
    },
    {
      id: "contracts",
      label: "Contracts",
      icon: <Box />,
      keys: "mod+shift+m",
      content: () => (
        <ContractsView
          compiled={compiled()}
          deployed={target().kind === "remote" ? remoteDeployedForActiveTarget() : deployed()}
          networkLabel={target().label}
          revision={`${target().id}/${String(simRevision())}/${String(remoteDeployed().length)}`}
          onOpen={(name, address, circuit, how) =>
            openContractInspector(name, address, circuit === undefined ? undefined : { section: "circuits", member: circuit }, how)
          }
          onShowDeploy={() => layout?.showView("deploy")}
        />
      ),
    },
    {
      id: "search",
      label: "Search",
      icon: <Search />,
      keys: "mod+shift+f",
      content: () => (
        <WorkspaceSearch
          fs={fs}
          onOpen={({ uri, ...at }) => openFile(uri, { at, focus: true, preview: true })}
        />
      ),
    },
    {
      id: "tests",
      label: "Tests",
      icon: <FlaskConical />,
      content: () => (
        <Pane title="Tests">
          <TestResults
            flush
            tests={tests()}
            running={testsRunning()}
            onRun={(id) => {
              const file = id.split("::")[0]!;
              void runAllTests([file]);
            }}
            onRunAll={() => void runAllTests()}
            onRerunFailed={(ids) => {
              const files = [...new Set(ids.map((id) => id.split("::")[0]!))];
              void runAllTests(files);
            }}
            onSelect={({ uri, ...at }: SourceLocation) => openFile(uri, { at, focus: true })}
            empty={
              <EmptyState
                placement="section"
                icon={<FlaskConical />}
                heading="No test files found"
                description="Create a tests/*.test.ts file using @moonproof/node/test to test contracts in the browser."
              />
            }
          />
        </Pane>
      ),
    },
    {
      id: "deploy",
      label: "Deploy & Network",
      icon: <Rocket />,
      keys: "mod+shift+d",
      content: () => (
        <DeployView
          target={target()}
          remoteStatus={remoteStatus()}
          liveWallet={liveWallet()}
          walletBusy={walletBusy()}
          proofServerMode={proofServerMode()}
          proofServerUrl={proofServerUrl()}
          proofServerStatus={proofServerStatus()}
          compiled={compiled()}
          deployed={target().kind === "remote" ? remoteDeployedForActiveTarget() : deployed()}
          network={networkInfo()}
          activeAccount={activeAccount()}
          onChangeProofServerMode={handleChangeProofServerMode}
          onChangeProofServerUrl={setProofServerUrl}
          onProbeProofServer={() => void probeActiveProofServer()}
          blockfrostKey={blockfrostKey}
          onBlockfrostKey={() => void askBlockfrostKey()}
          onOpenWallet={() => setWalletPickerOpen(true)}
          onQuickConnectGenesis={async () => {
            const genesis = vault().find((p) => p.isGenesis) ?? vault()[0];
            if (genesis) {
              await handleConnectInAppWallet(genesis);
            }
          }}
          onDeploy={async (name, args, priv, wit) => {
            const dep =
              target().kind === "remote"
                ? remoteInstanceToSummary(await deployRemoteContract(name, args, priv, wit))
                : await deployContract(name, args, priv, wit);
            openContractInspector(dep.contractName, dep.address);
            return dep;
          }}
          onJoinRemote={async (name, addr, priv, wit) => {
            const dep = await joinRemoteContract(name, addr, priv, wit);
            toast.success(`Joined ${dep.contractName} at 0x${dep.address.slice(0, 8)}…`);
            openContractInspector(dep.contractName, dep.address);
          }}
          onInspect={openContractInspector}
          onUploadCbor={async (name, b64, zkirMap) => {
            setBusy(true);
            try {
              await session.call("registerCborBase64", [name, b64, zkirMap]);
              await syncSimulatorState();
              toast.success(`Registered ${name}`);
              openContractInspector(name);
            } finally {
              setBusy(false);
            }
          }}
          onLiftStock={async (name, indexJs, infoJson, typedIr, zkirMap) => {
            setBusy(true);
            try {
              await session.call("registerLifted", [name, indexJs, infoJson, typedIr, zkirMap]);
              await syncSimulatorState();
              toast.success(`Lifted ${name} from compactc's output`);
              openContractInspector(name);
            } finally {
              setBusy(false);
            }
          }}
          onWarp={async (secs) => {
            await session.call("warp", [secs]);
            await syncSimulatorState();
            toast.success(`Warped the clock ${String(secs)}s on`);
          }}
          onMine={async (n) => {
            await session.call("mineBlocks", [n]);
            await syncSimulatorState();
          }}
          onSnapshot={takeSnapshot}
          onRevertSnapshot={async (id) => {
            await session.call("revertSnapshot", [id]);
            await syncSimulatorState();
            toast.info(`Reverted to snapshot #${String(id)}`);
          }}
        />
      ),
    },
    {
      id: "wallet",
      label: "Midnight Wallet",
      icon: <WalletIcon />,
      keys: "mod+shift+k",
      content: () => (
        <WalletView
          target={target()}
          accounts={accounts()}
          activeAccount={activeAccount()}
          vault={vault()}
          liveWallet={liveWallet()}
          walletBusy={walletBusy()}
          discoveredWallets={discoveredWallets()}
          onCancelWalletSync={() => {
            cancelPendingWalletConnect();
            setWalletBusy(false);
            toast.info("Cancelled wallet sync");
          }}
          onSelectAccount={setActiveAccount}
          onFaucet={fundAccount}
          onTransfer={async (from, to, amt) => {
            await session.call("transferNight", [from, to, amt]);
            await syncSimulatorState();
            toast.success(`Transferred ${amt.toLocaleString()} NIGHT from ${from} to ${to}`);
          }}
          onCreateAccount={async (name, phrase) => {
            const acct = await session.call("createWalletAccount", [name, phrase]);
            await syncSimulatorState();
            setActiveAccount(acct.name);
            toast.success(`Created Midnight account "${acct.name}"`);
          }}
          onGenerateMnemonic={() => session.call("generateMnemonic", [24])}
          onConnectInAppWallet={(p) => handleConnectInAppWallet(p).then(() => {}, () => {})}
          onCreateInAppWallet={(n, k, s, a) => handleCreateInAppWallet(n, k, s, a).then(() => {})}
          onDeleteInAppWallet={handleDeleteInAppWallet}
          onSyncLiveWallet={handleSyncLiveWallet}
          onSendLiveTransfer={handleSendLiveTransfer}
          onConnectExtensionWallet={(k) => handleConnectExtensionWallet(k).then(() => {}, () => {})}
          onDisconnectLiveWallet={() => {
            disconnectLiveWallet();
            toast.info("Disconnected wallet");
          }}
        />
      ),
    },
    {
      id: "settings",
      label: "Settings",
      icon: <SettingsIcon />,
      keys: "mod+,",
      content: () => (
        <Pane title="Settings">
          <SettingsView settings={settings} />
        </Pane>
      ),
    },
  ];

  function panels(): WorkbenchPanel[] {
    const running = preview();
    return [
      ...(running === undefined
        ? []
        : [
            {
              id: "console",
              label: "Console",
              count: running.console.counts().error,
              keys: "g c",
              content: () => (
                <PreviewConsoleView
                  console={running.console}
                  height="100%"
                  flush
                  onOpenLocation={goTo}
                />
              ),
            } satisfies WorkbenchPanel,
          ]),
      {
        id: "repl",
        label: "REPL",
        keys: "g r",
        actions: () => (
          <>
            <IconButton
              label="Reset simulator"
              size="sm"
              tooltipSide="bottom"
              onPress={() => replHandle?.run(":reset")}
            >
              <RotateCw />
            </IconButton>
            <IconButton
              label="Copy console transcript"
              size="sm"
              tooltipSide="bottom"
              onPress={() => {
                const txt = replHandle?.plainText() ?? "";
                if (!txt) return;
                void navigator.clipboard?.writeText(txt);
                toast.success("Copied console transcript");
              }}
            >
              <Copy />
            </IconButton>
            <IconButton
              label="Clear console"
              size="sm"
              tooltipSide="bottom"
              onPress={() => replHandle?.clear()}
            >
              <Eraser />
            </IconButton>
          </>
        ),
        content: () => (
          <Repl
            aria-label="Compact console"
            toolbar={false}
            fill
            flush
            prompt="moonproof>"
            storageKey="moonproof-playground-console"
            placeholder="Run a command against the simulator, or press one below."
            inputPlaceholder=":help lists the commands"
            inputHint="Tab completes · Enter runs"
            commands={commands}
            starters={CONSOLE_STARTERS}
            context={`${target().label} · ${
              target().kind === "local" ? activeAccount() : (liveWallet()?.name ?? "no wallet")
            } · ${focusedContract() ?? "no contract"}`}
            handle={(given) => {
              replHandle = given;
            }}
            onSubmit={() => ({
              kind: "error",
              text: "The console runs :commands. :help lists them.",
            })}
          />
        ),
      },
      {
        id: "problems",
        label: "Problems",
        count: problems().length,
        keys: "g p",
        content: () => (
          <ProblemsPanel
            flush
            problems={problems()}
            onSelect={goTo}
          />
        ),
      },
      {
        id: "output",
        label: "Output",
        keys: "g o",
        actions: () => (
          <IconButton
            label="Clear output"
            size="sm"
            tooltipSide="bottom"
            isDisabled={outputLog().length === 0}
            onPress={() => setOutputLog([])}
          >
            <Eraser />
          </IconButton>
        ),
        content: () => (
          <ConsoleLogView entries={outputLog()} height="100%" timestamps="auto" defaultFollow />
        ),
      },
      {
        id: "transactions",
        label: "Transactions",
        count: runs.entries().length,
        keys: "g t",
        content: () => (
          <RunLog
            flush
            aria-label="Transactions"
            entries={runs.entries()}
            selected={run()}
            onSelect={setRun}
            kinds={TRANSACTION_KINDS}
            detail={(t) => <TransactionDetail transaction={t} />}
            canRerun={(t) => t.kind !== "deploy" && target().kind === "local"}
            onRerun={(t) => {
              void callContractCircuit(t.address, t.circuit, t.args, {
                witnesses: t.witnesses ? { ...t.witnesses } : undefined,
                simulate: t.kind === "simulate",
              }).then((out) => setRun(runOfOutcome.get(out)));
            }}
            onClear={() => {
              runs.clear();
              setRun(undefined);
            }}
            empty="Deploys, calls and simulations are kept here with the workspace, each with its ledger change and trace."
          />
        ),
      },
      {
        id: "audit",
        label: "Audit & Profile",
        content: () => (
          <AuditProfileView
            contractName={focusedContract()}
            audit={auditBundle()}
            profile={profileReport()}
            coverage={coverageSummary()}
            dynamicLeaks={dynamicLeaks()}
            busy={busy()}
            onRefresh={() => {
              const name = focusedContract() ?? compiled()[0]?.name;
              if (name) void runAnalysisFor(name);
            }}
          />
        ),
      },
    ];
  }

  const editors: readonly DocumentEditor[] = [
    {
      id: "contract",
      matches: isContractTab,
      label: (id) => {
        const parsed = parseContractTab(id);
        const name = parsed?.contractName ?? id;
        return {
          label: name,
          title: parsed?.address ? `${name} at 0x${parsed.address}` : `${name}, not deployed`,
          icon: <Box />,
        };
      },
      render: (doc) => {
        const targetName = parseContractTab(doc.id)?.contractName ?? "";
        const targetAddr = parseContractTab(doc.id)?.address;
        const matching = (d: DeployedSummary) =>
          (targetAddr !== undefined && d.address === targetAddr) || d.contractName === targetName;
        const focus = () => contractFocus().get(targetName);
        const setFocus = (next: ContractFocus) =>
          setContractFocus((before) => new Map(before).set(targetName, next));
        return (
          <ContractPage
            contractName={targetName}
            surface={compiled().find((c) => c.name === targetName)}
            deployed={
              target().kind === "remote"
                ? remoteDeployedForActiveTarget().find(matching)
                : deployed().find(matching)
            }
            accounts={accounts()}
            signer={target().kind === "remote" ? (liveWallet()?.name ?? "wallet") : activeAccount()}
            isRemote={target().kind === "remote"}
            hasLiveWallet={Boolean(liveWallet())}
            networkLabel={target().label}
            revision={simRevision()}
            section={focus()?.section}
            onSectionChange={(section) => setFocus({ section })}
            member={focus()?.member}
            onMemberChange={(member) => setFocus({ section: focus()?.section ?? "circuits", member })}
            analysis={{
              audit: focusedContract() === targetName ? auditBundle() : undefined,
              profile: focusedContract() === targetName ? profileReport() : undefined,
              coverage: focusedContract() === targetName ? coverageSummary() : undefined,
              dynamicLeaks: focusedContract() === targetName ? dynamicLeaks() : [],
              busy: busy(),
              onRefresh: () => void runAnalysisFor(targetName),
            }}
            onDeploy={async (name) => {
              if (target().kind === "remote") {
                const d = await deployRemoteContract(name);
                toast.success(
                  `Deployed ${d.contractName} to ${target().label} at 0x${d.address.slice(0, 8)}…`,
                );
                return;
              }
              const d = await deployContract(name);
              toast.success(`Deployed ${d.contractName} at 0x${d.address.slice(0, 8)}…`);
            }}
            onCallCircuit={(addr, circuit, args, opts) =>
              target().kind === "remote"
                ? callRemoteContractCircuit(addr, circuit, args)
                : callContractCircuit(addr, circuit, args, opts)
            }
            runOf={(out) => runOfOutcome.get(out)}
            onShowRun={showRun}
            onReadPrivateState={(addr, acct) => session.call("readPrivateState", [addr, acct])}
            onSavePrivateState={async (addr, acct, val) => {
              await session.call("setPrivateState", [addr, acct, val]);
            }}
            onCodegen={(name, lang) => session.call("codegen", [name, lang])}
          />
        );
      },
    },
    {
      id: "code",
      matches: (id) => docs.isFile(id),
      label: (id) => {
        const entry = fs.entry(id);
        return {
          label: nameOf(id),
          title: id,
          icon: entry === undefined ? undefined : fileIcon(entry, false),
        };
      },
      actions: () => (
        <>
          <IconButton
            label="Inspect Contract (Circuits & 9-Lang SDK)"
            size="sm"
            tooltipSide="bottom"
            isDisabled={compiled().length === 0}
            onPress={() => {
              const name = focusedContract() ?? compiled()[0]?.name;
              if (name) openContractInspector(name);
            }}
          >
            <Play />
          </IconButton>
          <IconButton
            label="Audit & ZKIR Profile"
            size="sm"
            tooltipSide="bottom"
            isDisabled={compiled().length === 0}
            onPress={() => {
              const name = focusedContract() ?? compiled()[0]?.name;
              if (name) void runAnalysisFor(name);
              layout?.showPanel("audit");
            }}
          >
            <Flame />
          </IconButton>
        </>
      ),
      render: (doc) => (
        <MonacoEditor
          label={doc.id}
          uri={uriOf(doc.id)}
          reveal={doc.reveal()}
          lsp={isCompact(doc.id) ? lsp : undefined}
          value={fs.read(doc.id) ?? ""}
          inlineAnnotations={inlineAnnotations().get(doc.id)}
          onChange={(text) => fs.write(doc.id, text)}
          onCursorChange={setCursor}
          onEditor={(ed) => {
            setEditorsByPath((before) => new Map(before).set(doc.id, ed));
            return () =>
              setEditorsByPath((before) => {
                const next = new Map(before);
                next.delete(doc.id);
                return next;
              });
          }}
          class={place.fill}
          flush
          lineNumbers
          folding
          minHeight="100%"
          maxHeight="100%"
        />
      ),
    },
  ];

  return (
    <>
      <ConnectDialog
        registry={playgroundWallet.registry}
        networkId={target().kind === "local" ? "simulator" : target().networkId}
        open={walletPickerOpen()}
        onOpenChange={setWalletPickerOpen}
      />
      <ProjectDialog
        open={projectsOpen()}
        onOpenChange={setProjectsOpen}
        examples={EXAMPLES}
        savedProjects={savedProjects()}
        onSelectExample={(ex) => void switchToExample(ex)}
        onSelectSaved={(proj) => void switchToSaved(proj)}
        onDeleteSaved={(id) => {
          void deleteSavedProject(id).then(async () => {
            setSavedProjects(await listSavedProjects());
            toast.info("Deleted saved project");
          });
        }}
        onExportZip={() => exportProjectZip(projectName(), filesOf(fs))}
      />
      <Workbench
        fill="viewport"
        aria-label="Moonproof Midnight Playground"
        storageKey="moonproof-playground"
        handle={(given) => {
          layout = given;
        }}
        brand={{ mark: <MoonproofMark />, title: "Moonproof" }}
        project={{ label: projectName(), onPress: () => setProjectsOpen(true) }}
        palette
        barEnd={
          <>
            <Show when={appPresent()}>
              <Button
                size="sm"
                variant={layout?.asideOpen() === true ? "secondary" : "outline"}
                onPress={() => layout?.toggleAside()}
              >
                <Globe aria-hidden="true" />
                Preview
              </Button>
            </Show>
            <Button size="sm" variant="default" isDisabled={busy()} onPress={deployFocused}>
              <Rocket aria-hidden="true" />
              Deploy
            </Button>
            <ToolbarSeparator />
            <NetworkPicker
              {...networkChoices()}
              onSelect={selectNetworkTarget}
              onProbe={() => void probeActiveRemote(target())}
              onCustomIndexer={() => void chooseCustomIndexer()}
              onBlockfrostKey={() => void askBlockfrostKey()}
              onWarp={(secs) => {
                void session.call("warp", [secs]).then(async () => {
                  await syncSimulatorState();
                  toast.success(`Warped the clock ${String(secs)}s on`);
                });
              }}
              onReset={() => {
                void session.call("resetNetwork", []).then(async () => {
                  await syncSimulatorState();
                  toast.info("The simulator starts again");
                });
              }}
            />
            <AccountPicker
              {...accountChoices()}
              onChoose={chooseAccountOption}
              onFund={(name) => void fundAccount(name)}
              onSync={() => void handleSyncLiveWallet()}
              onDisconnect={() => {
                disconnectLiveWallet();
                toast.info("Disconnected wallet");
              }}
              onManage={() => layout?.showView("wallet")}
            />
            <ToolbarSeparator />
            <IconButton
              label="Export project as ZIP"
              size="sm"
              tooltipSide="bottom"
              onPress={() => {
                exportProjectZip(projectName(), filesOf(fs));
                toast.success(`Exported ${projectName()}.zip`);
              }}
            >
              <Download />
            </IconButton>
            <ShareDialog
              open={shareOpen()}
              onOpenChange={setShareOpen}
              stateKey={SHARE_KEY}
              state={{
                name: projectName(),
                entry: docs.active(),
                contracts: activeContracts(),
                files: filesOf(fs),
              }}
              trigger={
                <IconButton label="Share workspace" size="sm" tooltipSide="bottom">
                  <Share2 />
                </IconButton>
              }
            />
            <ThemeToggle size="icon-sm" />
          </>
        }
        status={
          <StatusBar
            start={
              <>
                <StatusBarItem
                  tone={networkTone(networkChoices())}
                  label={`Network ${target().label}, ${networkMeta(networkChoices())}: choose another`}
                  onPress={() => void chooseNetwork()}
                >
                  {target().label} · {networkMeta(networkChoices())}
                </StatusBarItem>
                <Show when={profileReport()}>
                  {(p) => (
                    <StatusBarItem onPress={() => layout?.showPanel("audit")}>
                      ZKIR max k={p().maxK} · {p().totalRows.toLocaleString()} rows
                    </StatusBarItem>
                  )}
                </Show>
                <Show when={auditBundle()}>
                  {(a) => (
                    <StatusBarItem onPress={() => layout?.showPanel("audit")}>
                      Privacy:{" "}
                      {a().report.findings.length === 0
                        ? "MP001–MP005 PASS"
                        : `${a().report.findings.length} finding(s)`}
                    </StatusBarItem>
                  )}
                </Show>
              </>
            }
            language={
              isContractTab(docs.active() ?? "")
                ? "Compact Inspector"
                : languageLabel(languageOfPath(docs.active() ?? ""))
            }
            server={lsp}
            serverName="Compact language server"
            cursor={cursor()}
            problems={problemCounts(problems())}
            onProblemsClick={() => layout?.showPanel("problems")}
            tasks={[
              ...(busy() ? [{ id: "wasm", label: "Running WASM engine" }] : []),
              ...(testsRunning() ? [{ id: "tests", label: "Running tests" }] : []),
              ...(remoteStatus()?.state === "connecting"
                ? [{ id: "net", label: `Connecting to ${target().label}` }]
                : []),
            ]}
          />
        }
        views={views}
        panels={panels()}
        aside={
          appPresent()
            ? {
                label: "Preview",
                content: () => (
                  <Show
                    when={preview()}
                    fallback={
                      <EmptyState
                        placement="section"
                        icon={<Globe />}
                        heading={PREVIEW_ORIGIN === "" ? "No preview origin" : "Starting the preview"}
                        description={
                          PREVIEW_ORIGIN === ""
                            ? "This build was made without PLAYGROUND_PREVIEW_ORIGIN, where the dApp preview runs."
                            : "Loading the compiler and the Moonproof packages."
                        }
                      />
                    }
                  >
                    {(running) => (
                      <PreviewFrame
                        server={running().server}
                        origin={PREVIEW_ORIGIN}
                        console={running().console}
                        onOpenLocation={goTo}
                      />
                    )}
                  </Show>
                ),
              }
            : undefined
        }
      >
        <DocumentArea
          aria-label="Open files"
          documents={docs}
          editors={editors}
          empty={
            <EmptyState
              placement="section"
              icon={<FileCode />}
              heading="No file open"
              description="Open a .compact contract from Explorer or press ⌘K for all Midnight commands."
            />
          }
        />
      </Workbench>
    </>
  );
}

function MoonproofMark() {
  return (
    <svg viewBox="0 0 24 24" fill="none">
      <path d="M15.5 4.5a7.5 7.5 0 1 0 4 13.8A8.5 8.5 0 0 1 15.5 4.5z" fill="currentColor" />
    </svg>
  );
}

export function App() {
  return (
    <ArcProvider theme={THEME} density="compact">
      <PlaygroundWorkbench />
    </ArcProvider>
  );
}
