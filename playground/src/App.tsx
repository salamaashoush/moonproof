import {
  ArcProvider,
  Button,
  CommandMenu,
  type CommandMenuGroup,
  EmptyState,
  IconButton,
  ResponsiveTabs,
  ShareDialog,
  type SourceLocation,
  type TabItem,
  ThemeToggle,
  Toolbar,
  toast,
  useCommands,
} from "@barqjs/arc";
import { EditorTabs, portTransport } from "@barqjs/arc-code";
import {
  MonacoEditor,
  type MonacoInlineAnnotation,
  monacoLanguageClient,
} from "@barqjs/arc-monaco";
import { place } from "@barqjs/arc/style";
import {
  ConsoleLogView,
  FileExplorer,
  type LogEntry,
  type Problem,
  ProblemsPanel,
  type ReplHandle,
  type ReplOutput,
  StatusBar,
  StatusBarItem,
  type StatusCursor,
  type TestNode,
  TestResults,
  type VirtualFsEntry,
  Workbench,
  nameOf,
  problemCounts,
  virtualFs,
} from "@barqjs/arc-workbench";
import {
  type Child,
  For,
  Show,
  createEffect,
  createMemo,
  createSignal,
  onCleanup,
  onSettled,
  untrack,
} from "@barqjs/core";
import { Box } from "@barqjs/lucide/icons/box";
import { ChevronDown } from "@barqjs/lucide/icons/chevron-down";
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
import { Maximize2 } from "@barqjs/lucide/icons/maximize-2";
import { Minimize2 } from "@barqjs/lucide/icons/minimize-2";
import { Play } from "@barqjs/lucide/icons/play";
import { Rocket } from "@barqjs/lucide/icons/rocket";
import { RotateCw } from "@barqjs/lucide/icons/rotate-cw";
import { Search } from "@barqjs/lucide/icons/search";
import { Share2 } from "@barqjs/lucide/icons/share-2";
import { Wallet as WalletIcon } from "@barqjs/lucide/icons/wallet";
import { WandSparkles } from "@barqjs/lucide/icons/wand-sparkles";
import { X } from "@barqjs/lucide/icons/x";
import { readUrlState } from "@barqjs/primitives/url-state";
import {
  ResizableHandle,
  ResizablePanel,
  ResizablePanelGroup,
  type ResizablePanelHandle,
} from "@barqjs/ui/resizable";
import * as monaco from "monaco-editor";
import { ConnectDialog } from "@moonproof/wallet-ui";

import { registerCompactLanguages } from "./compact/language.ts";
import {
  LOCAL_PROOF_SERVER_URL,
  LiveWalletSession,
  cancelPendingWalletConnect,
  loadWalletVault,
  probeProofServer,
  randomSeedHex,
  remoteInstanceToSummary,
  saveWalletVault,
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
  type CodegenLangId,
  type ContractProfileReport,
  type ContractSurface,
  type CoverageSummary,
  type DeployedSummary,
  type DevAccount,
  type DynamicLeakFinding,
  type Files as WorkspaceFiles,
  type NetworkStateInfo,
  type TraceLine,
  type TxRecord,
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
import { PlaygroundSession } from "./compact/session.ts";
import { discoverTsTestNode, runTsTestFile } from "./compact/ts-tests.ts";
import { createPlaygroundWalletRegistry } from "./compact/wallet-registry.ts";
import {
  ROOT_URI,
  SHARE_KEY,
  appEntryOf,
  contractNameFromPath,
  contractTabUri,
  filesToTree,
  isCompact,
  isContractTab,
  isTsTest,
  languageOf,
  parseContractTab,
  pathOf,
  uriOf,
} from "./compact/workspace.ts";
import { BUNDLED_CONTRACTS } from "./examples/bundled-artifacts.ts";
import { DEFAULT_EXAMPLE, EXAMPLES, type ExampleWorkspace } from "./examples/index.ts";
import { shell, viewHeader } from "./shell.ts";
import { THEME } from "./theme.ts";
import { AccountSwitcher } from "./views/AccountSwitcher.tsx";
import { AuditProfileView } from "./views/AuditProfileView.tsx";
import { ContractPage } from "./views/ContractPage.tsx";
import { ContractsView } from "./views/ContractsView.tsx";
import { DeployView } from "./views/DeployView.tsx";
import { MoonproofConsole, ansi, formatConsoleHelp } from "./views/MoonproofConsole.tsx";
import { NetworkSwitcher } from "./views/NetworkSwitcher.tsx";
import { PreviewPane } from "./views/PreviewPane.tsx";
import { ProjectDialog } from "./views/ProjectDialog.tsx";
import { SearchView } from "./views/SearchView.tsx";
import { TracePanel } from "./views/TracePanel.tsx";
import { TransactionsPanel } from "./views/TransactionsPanel.tsx";
import { WalletView } from "./views/WalletView.tsx";

type ViewId = "explorer" | "contracts" | "deploy" | "tests" | "wallet" | "search";
type BottomId = "console" | "audit" | "trace" | "transactions" | "problems" | "output";

interface SharedWorkspacePayload {
  readonly name?: string;
  readonly entry?: string;
  readonly contracts?: readonly string[];
  readonly files: Record<string, string>;
}

const VIEWS: readonly {
  id: ViewId;
  label: string;
  keys?: string;
  shortcut?: string;
  icon: Child;
}[] = [
  { id: "explorer", label: "Explorer", keys: "mod+shift+e", shortcut: "⇧⌘E", icon: <Files /> },
  { id: "contracts", label: "Contracts", keys: "mod+shift+m", shortcut: "⇧⌘M", icon: <Box /> },
  { id: "deploy", label: "Deploy & Network", keys: "mod+shift+d", shortcut: "⇧⌘D", icon: <Rocket /> },
  { id: "tests", label: "Tests", icon: <FlaskConical /> },
  { id: "wallet", label: "Midnight Wallet", keys: "mod+shift+k", shortcut: "⇧⌘K", icon: <WalletIcon /> },
  { id: "search", label: "Search", keys: "mod+shift+f", shortcut: "⇧⌘F", icon: <Search /> },
];

/** Exact VirtualFsEntry icon mapper matching @barqjs/arc-workbench (`kind: "folder" | "file"`). */
function fileIcon(entry: VirtualFsEntry, expanded: boolean): Child {
  if (entry.kind === "folder") return expanded ? <FolderOpen /> : <Folder />;
  if (entry.path.endsWith(".compact")) return <FileCode />;
  if (entry.path.endsWith(".test.ts") || entry.path.endsWith(".test.tsx")) return <FlaskConical />;
  if (entry.path.endsWith(".toml") || entry.path.endsWith(".json")) return <FileCog />;
  if (entry.path.endsWith(".ts") || entry.path.endsWith(".tsx")) return <FileCode />;
  return <FileText />;
}

function tabIcon(path: string): Child {
  if (path.endsWith(".compact")) return <FileCode />;
  if (path.endsWith(".test.ts") || path.endsWith(".test.tsx")) return <FlaskConical />;
  if (path.endsWith(".toml") || path.endsWith(".json")) return <FileCog />;
  if (path.endsWith(".ts") || path.endsWith(".tsx")) return <FileCode />;
  return <FileText />;
}

function languageDisplayName(path: string | undefined): string {
  if (!path) return "Plain text";
  if (isContractTab(path)) return "Compact Inspector";
  switch (languageOf(path)) {
    case "compact":
      return "Compact";
    case "typescript":
      return "TypeScript";
    case "javascript":
      return "JavaScript";
    case "toml":
      return "TOML";
    case "json":
      return "JSON";
    case "markdown":
      return "Markdown";
    case "rust":
      return "Rust";
    case "python":
      return "Python";
    default:
      return "Plain text";
  }
}

function filesOf(fs: ReturnType<typeof virtualFs>): WorkspaceFiles {
  const out: Record<string, string> = {};
  for (const path of fs.files()) {
    out[path] = fs.read(path) ?? "";
  }
  return out;
}

function PlaygroundWorkbench() {
  registerCompactLanguages();

  const initialExample = DEFAULT_EXAMPLE;
  const initialFiles = initialExample.files;
  const initialName = initialExample.name;
  const initialEntry = initialExample.entry;
  const initialContracts = initialExample.contracts;

  const fs = virtualFs(filesToTree(initialFiles));
  const session = new PlaygroundSession();

  // Layout & navigation state
  const [view, setView] = createSignal<ViewId>("explorer");
  const [sideOpen, setSideOpen] = createSignal(true);
  const [bottom, setBottom] = createSignal<BottomId>("audit");
  const [panelOpen, setPanelOpen] = createSignal(true);
  const [maximised, setMaximised] = createSignal(false);
  const [previewOpen, setPreviewOpen] = createSignal(Boolean(appEntryOf(initialFiles)));

  const [projectId, setProjectId] = createSignal<string>(initialExample.id);
  const [projectName, setProjectName] = createSignal<string>(initialName);
  const [activeContracts, setActiveContracts] = createSignal<readonly string[]>(initialContracts);
  const [openTabs, setOpenTabs] = createSignal<readonly string[]>(
    initialEntry ? [initialEntry] : [],
  );
  const [activeTab, setActiveTab] = createSignal<string | undefined>(initialEntry || undefined);
  const [revision, setRevision] = createSignal(0);
  const [cursor, setCursor] = createSignal<StatusCursor | undefined>();

  // Dialogs
  const [projectsOpen, setProjectsOpen] = createSignal(false);
  const [shareOpen, setShareOpen] = createSignal(false);
  const [commandsOpen, setCommandsOpen] = createSignal(false);
  const [walletPickerOpen, setWalletPickerOpen] = createSignal(false);
  const [savedProjects, setSavedProjects] = createSignal<SavedProject[]>([]);

  // Network, wallet & simulator state
  const [target, setTarget] = createSignal<NetworkTarget>(NETWORK_PRESETS[0]!);
  const [remoteStatus, setRemoteStatus] = createSignal<RemoteNetworkStatus | undefined>();
  const [discoveredWallets, setDiscoveredWallets] = createSignal<DiscoveredMidnightWallet[]>([]);
  const [vault, setVault] = createSignal<InAppWalletProfile[]>(loadWalletVault());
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

  const [traceTitle, setTraceTitle] = createSignal<string | undefined>();
  const [traceText, setTraceText] = createSignal("");
  const [traceEvents, setTraceEvents] = createSignal<readonly TraceLine[]>([]);
  const [transactions, setTransactions] = createSignal<TxRecord[]>([]);
  const [tests, setTests] = createSignal<TestNode[]>([]);
  const [testsRunning, setTestsRunning] = createSignal(false);
  const [outputLog, setOutputLog] = createSignal<LogEntry[]>([]);

  let sideHandle: ResizablePanelHandle | null = null;
  let editorHandle: ResizablePanelHandle | null = null;
  let bottomHandle: ResizablePanelHandle | null = null;
  let replHandle: ReplHandle | undefined;
  let remoteProbeAbort: AbortController | undefined;
  const editors = new Map<string, monaco.editor.IStandaloneCodeEditor>();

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
    onNavigate: (uri, range) => {
      const path = pathOf(uri);
      jumpToLocation(path, (range?.start.line ?? 0) + 1);
    },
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
        const name = untrack(focusedContract) ?? untrack(compiled)[0]?.name;
        if (name) openContractInspector(name);
        return true;
      }
      if (inv.command === "moonproof.openProfile" || inv.command === "moonproof.runAudit") {
        const name = untrack(focusedContract) ?? untrack(compiled)[0]?.name;
        if (name) void runAnalysisFor(name);
        showBottomPanel("audit");
        return true;
      }
      return false;
    },
  });

  const syncLspDocs = () => {
    for (const path of fs.files().filter(isCompact)) {
      lsp.open(uriOf(path), fs.read(path) ?? "", "compact");
    }
  };

  const stopWatchingFs = fs.onChange((change) => {
    setRevision((n) => n + 1);
    if (change.kind === "write" || change.kind === "create") {
      const text = fs.read(change.path);
      if (text !== undefined && isCompact(change.path)) {
        lsp.update(uriOf(change.path), text);
      }
    } else if (change.kind === "remove") {
      if (isCompact(change.path)) {
        lsp.close(uriOf(change.path));
      }
    } else {
      syncLspDocs();
    }
  });

  onCleanup(() => {
    stopWatchingFs();
    remoteProbeAbort?.abort();
    untrack(liveSession)?.dispose();
    lsp.dispose();
    session.dispose();
  });

  const appEntry = createMemo(() => {
    void revision();
    return appEntryOf(filesOf(fs));
  });

  const testFiles = createMemo(() => {
    void revision();
    return fs.files().filter(isTsTest);
  });

  // Discover test suites whenever workspace files change
  createEffect(testFiles, (paths) => {
    setTests((prev) =>
      paths.map((p) => {
        const existing = prev.find((n) => n.id === p);
        if (existing && existing.status !== "queued") return existing;
        return discoverTsTestNode(p, fs.read(p) ?? "");
      }),
    );
  });

  // Real remote Midnight Indexer GraphQL probe whenever a remote network is selected
  const probeActiveRemote = async (next: NetworkTarget) => {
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
    const result = await probeRemoteNetwork(next, ctrl.signal);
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
      const sess = await LiveWalletSession.openInApp(profile, t, proofServerUrl());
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
        kind === "mnemonic" ? await session.generateMnemonic(24) : randomSeedHex();
    }
    const profile: InAppWalletProfile = {
      id: `wallet-${Date.now()}-${Math.random().toString(36).slice(2, 6)}`,
      name,
      kind,
      secret: resolvedSecret,
      createdAt: Date.now(),
    };
    const next = [...vault(), profile];
    setVault(next);
    saveWalletVault(next);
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
    const next = vault().filter((p) => p.id !== id);
    setVault(next);
    saveWalletVault(next);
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
      const sess = await LiveWalletSession.openExtension(key, t, proofServerUrl());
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
      const acct = await session.createWalletAccount(name);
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
      setTransactions((prev) => [
        {
          id: `rtx-${Date.now()}-${Math.random()}`,
          timestamp: Date.now(),
          kind: "deploy",
          ok: true,
          contractName: inst.contractName,
          address: inst.address,
          circuit: "constructor",
          sender: sess.name,
          args,
          witnesses,
          blockHeight: inst.deployedAtBlock,
          durationMs: 1,
          ledgerAfter: inst.ledger,
        },
        ...prev,
      ]);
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
    setTraceTitle(`${outcome.contractName}.${outcome.circuit}() [${sess.target.label}]`);
    setTraceText(outcome.traceText);
    setTraceEvents(outcome.traceEvents);
    setTransactions((prev) => [
      {
        id: `rtx-${Date.now()}-${Math.random()}`,
        timestamp: Date.now(),
        kind: "call",
        ok: outcome.ok,
        contractName: outcome.contractName,
        address: outcome.address,
        circuit: outcome.circuit,
        sender: outcome.sender,
        args,
        blockHeight: outcome.blockHeight,
        durationMs: outcome.durationMs,
        result: outcome.result,
        error: outcome.error,
        ledgerBefore: outcome.ledgerBefore,
        ledgerAfter: outcome.ledgerAfter,
        traceText: outcome.traceText,
        traceEvents: outcome.traceEvents,
      },
      ...prev,
    ]);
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
      session.networkInfo(),
      session.devAccounts(),
      session.listCompiled(),
      session.listDeployed(),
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
        session.audit(contractName),
        session.profile(contractName),
      ]);
      setAuditBundle(aud);
      setProfileReport(prof);

      const inst = untrack(deployed).find((d) => d.contractName === contractName);
      if (inst) {
        setCoverageSummary(await session.coverage(inst.address));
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
      await session.clearAll();
      for (const name of contractNames) {
        const art = BUNDLED_CONTRACTS[name];
        if (!art) continue;
        await session.registerCborBase64(name, art.cborBase64, art.zkir);
        log(
          "info",
          `Loaded ${name} runtime-ir.cbor + ${Object.keys(art.zkir).length} ZKIR circuit(s)`,
        );
      }

      if (autoDeploy) {
        const dep = await session.deploy(
          autoDeploy.contract,
          untrack(activeAccount),
          autoDeploy.args ?? [],
          autoDeploy.privateState ?? null,
          autoDeploy.witnesses ?? {},
        );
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
    syncLspDocs();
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
        setOpenTabs(entry ? [entry] : []);
        setActiveTab(entry);
        setPreviewOpen(Boolean(appEntryOf(shared.files)));
        setRevision((n) => n + 1);
        void loadWorkspaceContracts(contracts);
      } else {
        void loadWorkspaceContracts(initialContracts, initialExample.autoDeploy);
      }
    });
  });

  // Switch active example workspace
  const switchToExample = async (ex: ExampleWorkspace) => {
    const prevCompact = fs.files().filter(isCompact);
    fs.load(filesToTree(ex.files));
    for (const p of prevCompact) lsp.close(uriOf(p));
    syncLspDocs();
    setProjectId(ex.id);
    setProjectName(ex.name);
    setActiveContracts(ex.contracts);
    setOpenTabs([ex.entry]);
    setActiveTab(ex.entry);
    setPreviewOpen(Boolean(ex.appEntry));
    setTransactions([]);
    setDynamicLeaks([]);
    setTraceText("");
    setTraceEvents([]);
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
    setOpenTabs(entry ? [entry] : []);
    setActiveTab(entry);
    setPreviewOpen(Boolean(appEntryOf(proj.files)));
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
      entry: untrack(activeTab) ?? fs.files()[0] ?? "",
      contracts: untrack(activeContracts),
      files: filesOf(fs),
    };
    await saveProject(proj);
    setSavedProjects(await listSavedProjects());
  };

  // Tab & navigation helpers
  const openFile = (path: string) => {
    setOpenTabs((prev) => (prev.includes(path) ? prev : [...prev, path]));
    setActiveTab(path);
    const cname = contractNameFromPath(path);
    if (cname && compiled().some((c) => c.name === cname)) {
      void runAnalysisFor(cname);
    }
  };

  const retargetMoved = (from: string, to: string) => {
    setOpenTabs((prev) =>
      prev.map((tab) => {
        if (tab === from) return to;
        if (tab.startsWith(`${from}/`)) return `${to}${tab.slice(from.length)}`;
        return tab;
      }),
    );
    const cur = activeTab();
    if (cur === from) setActiveTab(to);
    else if (cur?.startsWith(`${from}/`)) setActiveTab(`${to}${cur.slice(from.length)}`);
    setRevision((n) => n + 1);
  };

  const openContractInspector = (contractName: string, address?: string) => {
    const resolvedAddr =
      address ?? deployed().find((d) => d.contractName === contractName)?.address;
    const id = contractTabUri(contractName, resolvedAddr);
    setOpenTabs((prev) => {
      const filtered = prev.filter((t) => {
        const parsed = parseContractTab(t);
        return !(parsed && parsed.contractName === contractName);
      });
      return [...filtered, id];
    });
    setActiveTab(id);
    void runAnalysisFor(contractName);
  };

  const closeTabs = (ids: readonly string[]) => {
    const set = new Set(ids);
    setOpenTabs((prev) => {
      const next = prev.filter((t) => !set.has(t));
      if (activeTab() && set.has(activeTab()!)) {
        setActiveTab(next[next.length - 1]);
      }
      return next;
    });
  };

  const jumpToLocation = (path: string, line: number) => {
    openFile(path);
    setTimeout(() => {
      const ed = editors.get(path);
      if (ed) {
        ed.revealLineInCenter(line);
        ed.setPosition({ lineNumber: line, column: 1 });
        ed.focus();
      }
    }, 60);
  };

  const showBottomPanel = (id: BottomId) => {
    setBottom(id);
    if (!panelOpen()) {
      bottomHandle?.expand();
      setPanelOpen(true);
    }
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
      const dep = await session.deploy(
        contractName,
        senderOverride ?? activeAccount(),
        args,
        privateState,
        witnesses,
      );
      await syncSimulatorState();
      setTransactions((prev) => [
        {
          id: `tx-${Date.now()}-${Math.random()}`,
          timestamp: Date.now(),
          kind: "deploy",
          ok: true,
          contractName: dep.contractName,
          address: dep.address,
          circuit: "constructor",
          sender: dep.deployer,
          args,
          witnesses,
          blockHeight: dep.deployedAtBlock,
          durationMs: 1,
          ledgerAfter: dep.ledger,
        },
        ...prev,
      ]);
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
    const out = await session.callCircuit(
      address,
      circuitName,
      options.sender ?? activeAccount(),
      args,
      {
        witnesses: options.witnesses ?? null,
        privateState: options.privateState,
        simulate: Boolean(options.simulate),
      },
    );
    await syncSimulatorState();
    setTraceTitle(`${out.contractName}.${out.circuit}()`);
    setTraceText(out.traceText);
    setTraceEvents(out.traceEvents);
    setCoverageSummary(out.coverage);
    if (out.dynamicLeaks.length > 0) {
      setDynamicLeaks((prev) => [...out.dynamicLeaks, ...prev.slice(0, 19)]);
    }
    setTransactions((prev) => [
      {
        id: `tx-${Date.now()}-${Math.random()}`,
        timestamp: Date.now(),
        kind: out.simulated ? "simulate" : "call",
        ok: out.ok,
        contractName: out.contractName,
        address: out.address,
        circuit: out.circuit,
        sender: out.sender,
        args,
        witnesses: options.witnesses,
        blockHeight: out.blockHeight,
        durationMs: out.durationMs,
        result: out.result,
        error: out.error,
        ledgerBefore: out.ledgerBefore,
        ledgerAfter: out.ledgerAfter,
        traceText: out.traceText,
        traceEvents: out.traceEvents,
        dynamicLeaks: out.dynamicLeaks,
        circuitProfile: out.circuitProfile,
      },
      ...prev,
    ]);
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
    getTransactions: () => untrack(transactions),
    deploy: (contractName, sender, args, privateState, witnesses) =>
      deployContract(contractName, args, privateState, witnesses, sender),
    callCircuit: (address, circuitName, sender, args, options) =>
      callContractCircuit(address, circuitName, args, { ...options, sender }),
    readLedger: (address) => session.readLedger(address),
    readPrivateState: (address, account) => session.readPrivateState(address, account),
    fundAccount: async (name, night, dust) => {
      const res = await session.fundAccount(name, night, dust);
      await syncSimulatorState();
      return res;
    },
    warp: async (deltaSecs) => {
      const res = await session.warp(deltaSecs);
      await syncSimulatorState();
      return res;
    },
    snapshot: async (label) => {
      const s = await session.snapshot(label);
      await syncSimulatorState();
      return s;
    },
    revertSnapshot: async (id) => {
      const net = await session.revertSnapshot(id);
      await syncSimulatorState();
      return net;
    },
  };

  const runAllTests = async (paths = testFiles()) => {
    if (paths.length === 0) {
      toast.info("No *.test.ts files in this workspace.");
      return;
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
    } finally {
      setTestsRunning(false);
    }
  };

  const formatActiveCompact = async () => {
    const p = activeTab();
    if (!p || !isCompact(p)) return;
    const src = fs.read(p);
    if (src === undefined) return;
    const formatted = await session.formatCompact(src);
    if (formatted !== src) {
      fs.write(p, formatted);
      setRevision((n) => n + 1);
      toast.success(`Formatted ${nameOf(p)}`);
    }
  };

  // Interactive moonproof> REPL Console handler
  const handleConsoleSubmit = async (raw: string): Promise<ReplOutput[]> => {
    const trimmed = raw.trim();
    if (!trimmed) return [];
    const parts = trimmed.split(/\s+/);
    const cmd = parts[0]!.toLowerCase();
    const rest = parts.slice(1);
    const defaultName =
      focusedContract() ?? deployed()[0]?.contractName ?? compiled()[0]?.name;

    try {
      if (cmd === ":help" || cmd === "help") {
        return [{ kind: "stdout", text: formatConsoleHelp() }];
      }

      if (cmd === ":accounts") {
        const accts = await session.devAccounts();
        const lines = accts.map(
          (a) =>
            `${a.name === activeAccount() ? ansi.green("●") : " "} ${ansi.bold(a.name.padEnd(10))} ${String(a.nightBalance).padStart(10)} NIGHT  ${String(a.dustBalance).padStart(7)} DUST  ${ansi.dim(a.coinPublicKey.slice(0, 18) + "…")}`,
        );
        return [{ kind: "stdout", text: lines.join("\n") }];
      }

      if (cmd === ":faucet") {
        const acct = rest[0] ?? activeAccount();
        const res = await session.fundAccount(acct, 100_000, 5_000);
        await syncSimulatorState();
        return [
          {
            kind: "result",
            text: ansi.green(
              `Funded ${res.name}: ${res.nightBalance.toLocaleString()} NIGHT, ${res.dustBalance.toLocaleString()} DUST`,
            ),
          },
        ];
      }

      if (cmd === ":deploy") {
        const targetContract = rest[0] ?? defaultName;
        if (!targetContract) return [{ kind: "error", text: "No compiled contract available." }];
        const args = rest[1] ? (JSON.parse(rest.slice(1).join(" ")) as unknown[]) : [];
        const dep = await deployContract(targetContract, args);
        return [
          {
            kind: "result",
            text: ansi.green(
              `Deployed ${dep.contractName} at 0x${dep.address} (block #${dep.deployedAtBlock})`,
            ),
          },
        ];
      }

      if (cmd === ":call" || cmd === ":simulate") {
        const circuit = rest[0];
        if (!circuit) return [{ kind: "error", text: `Usage: ${cmd} <circuit> [argsJson]` }];
        const inst = deployed().find((d) => d.contractName === defaultName) ?? deployed()[0];
        if (!inst) return [{ kind: "error", text: "No deployed contract. Run :deploy first." }];
        const args = rest[1] ? (JSON.parse(rest.slice(1).join(" ")) as unknown[]) : [];
        const out = await callContractCircuit(inst.address, circuit, args, {
          simulate: cmd === ":simulate",
        });
        if (!out.ok) {
          return [{ kind: "error", text: `REVERT: ${out.error}` }];
        }
        const kTag = out.circuitProfile
          ? ansi.cyan(` [k=${out.circuitProfile.k}, ${out.circuitProfile.rows} rows]`)
          : "";
        return [
          {
            kind: "result",
            text: `${ansi.green("OK")} ${out.contractName}.${out.circuit}()${kTag}\nreturn: ${JSON.stringify(out.result ?? null)}\nledger: ${JSON.stringify(out.ledgerAfter)}`,
          },
        ];
      }

      if (cmd === ":ledger") {
        const name = rest[0] ?? defaultName;
        const inst = deployed().find((d) => d.contractName === name) ?? deployed()[0];
        if (!inst) return [{ kind: "error", text: "No deployed contract found." }];
        const state = await session.readLedger(inst.address);
        return [{ kind: "result", text: JSON.stringify(state, null, 2) }];
      }

      if (cmd === ":audit") {
        const name = rest[0] ?? defaultName;
        if (!name) return [{ kind: "error", text: "No compiled contract found." }];
        const aud = await session.audit(name);
        setAuditBundle(aud);
        if (aud.report.findings.length === 0) {
          return [
            {
              kind: "result",
              text: ansi.green(`PASS — 0 MP001–MP005 privacy findings in ${name}`),
            },
          ];
        }
        const lines = aud.report.findings.map(
          (f) =>
            `${ansi.red(`[${f.rule_id ?? f.rule}]`)} ${ansi.bold(f.circuit)}: ${f.message}${f.remediation ? `\n  Fix: ${f.remediation}` : ""}`,
        );
        return [{ kind: "stdout", text: lines.join("\n") }];
      }

      if (cmd === ":profile") {
        const name = rest[0] ?? defaultName;
        if (!name) return [{ kind: "error", text: "No compiled contract found." }];
        const prof = await session.profile(name);
        setProfileReport(prof);
        const header = ansi.bold(
          `${prof.contract} (${prof.ledgerEra}) — max k=${prof.maxK}, total ${prof.totalRows.toLocaleString()} rows`,
        );
        const rows = prof.circuits.map(
          (c) =>
            `  ${c.circuit.padEnd(22)} k=${String(c.k).padEnd(3)} ${String(c.rows).padStart(7)} / ${String(c.capacity).padEnd(7)} (${c.utilizationPct.toFixed(1)}%)${c.nearCliff ? ansi.red(" ⚠ CLIFF") : ""}`,
        );
        return [{ kind: "stdout", text: [header, ...rows].join("\n") }];
      }

      if (cmd === ":coverage") {
        const inst = deployed().find((d) => d.contractName === defaultName) ?? deployed()[0];
        if (!inst) return [{ kind: "error", text: "No deployed contract found." }];
        const cov = await session.coverage(inst.address);
        setCoverageSummary(cov);
        return [
          {
            kind: "result",
            text: `circuits: ${cov.circuitsHit}/${cov.circuitsTotal} · branches: ${cov.branchesHit}/${cov.branchesTotal} · asserts: ${cov.assertsPassed}✓/${cov.assertsReverted}✗ (${cov.assertsTotal}) · ledger ops: ${cov.ledgerOpsHit}/${cov.ledgerOpsTotal}`,
          },
        ];
      }

      if (cmd === ":codegen") {
        const lang = (rest[0] ?? "typescript") as CodegenLangId;
        const name = rest[1] ?? defaultName;
        if (!name) return [{ kind: "error", text: "No compiled contract found." }];
        const gen = await session.codegen(name, lang);
        const preview = gen.source.split("\n").slice(0, 28).join("\n");
        return [
          {
            kind: "stdout",
            text: `${ansi.cyan(`// ${gen.filename} (${gen.source.split("\n").length} lines)`)}\n${preview}\n${ansi.dim("… open the Contract Inspector → 9-Lang SDK tab to view/download the full file.")}`,
          },
        ];
      }

      if (cmd === ":snapshot") {
        const snap = await session.snapshot(rest.join(" ") || undefined);
        await syncSimulatorState();
        return [{ kind: "result", text: ansi.cyan(`Saved snapshot #${snap.id} (${snap.label})`) }];
      }

      if (cmd === ":revert") {
        const id = Number(rest[0]);
        if (!Number.isFinite(id)) return [{ kind: "error", text: "Usage: :revert <snapshotId>" }];
        const net = await session.revertSnapshot(id);
        await syncSimulatorState();
        return [
          { kind: "result", text: ansi.yellow(`Reverted to snapshot #${id} (block #${net.blockHeight})`) },
        ];
      }

      if (cmd === ":warp") {
        const secs = Number(rest[0] ?? 3600);
        const net = await session.warp(secs);
        await syncSimulatorState();
        return [
          {
            kind: "result",
            text: ansi.cyan(
              `Warped +${secs}s → block #${net.blockHeight} (${new Date(net.blockTimeSecs * 1000).toISOString()})`,
            ),
          },
        ];
      }

      if (cmd === ":mine") {
        const n = Number(rest[0] ?? 1);
        const net = await session.mineBlocks(n);
        await syncSimulatorState();
        return [{ kind: "result", text: `Mined ${n} block(s) → block #${net.blockHeight}` }];
      }

      if (cmd === ":test") {
        await runAllTests();
        const total = tests().reduce((acc, s) => acc + (s.children?.length ?? 0), 0);
        const failed = tests().reduce(
          (acc, s) => acc + (s.children?.filter((c) => c.status === "failed").length ?? 0),
          0,
        );
        return [
          {
            kind: failed === 0 ? "result" : "error",
            text:
              failed === 0
                ? ansi.green(`PASS — ${total} test(s) passed`)
                : ansi.red(`FAIL — ${failed}/${total} test(s) failed`),
          },
        ];
      }

      if (cmd === ":reset") {
        await session.resetNetwork();
        await syncSimulatorState();
        return [{ kind: "result", text: ansi.yellow("Reset simulator deployments & clock.") }];
      }

      return [
        {
          kind: "error",
          text: `Unknown command "${cmd}". Type :help for all Moonproof console commands.`,
        },
      ];
    } catch (err) {
      return [{ kind: "error", text: err instanceof Error ? err.message : String(err) }];
    }
  };

  // Diagnostics from Monaco LSP
  const problems = createMemo<Problem[]>(() => {
    const list: Problem[] = [];
    const all = lsp.diagnostics();
    for (const published of all) {
      const path = pathOf(published.uri);
      for (let i = 0; i < published.diagnostics.length; i++) {
        const d = published.diagnostics[i]!;
        const severity: Problem["severity"] =
          d.severity === 1 ? "error" : d.severity === 2 ? "warning" : "info";
        list.push({
          id: `${published.uri}:${i}`,
          severity,
          message: typeof d.message === "string" ? d.message : d.message.value,
          source: d.source ?? "compact-lsp",
          code: d.code !== undefined ? String(d.code) : undefined,
          location: {
            uri: path,
            line: d.range.start.line + 1,
            column: d.range.start.character + 1,
          },
        });
      }
    }
    return list;
  });

  // Editor tab descriptors
  const editorTabs = createMemo<TabItem[]>(() =>
    openTabs().map((id) => {
      const parsed = parseContractTab(id);
      if (parsed) {
        return {
          id,
          label: `${parsed.contractName} (Inspector)`,
          icon: <Box />,
        };
      }
      return {
        id,
        label: nameOf(id),
        title: id,
        icon: tabIcon(id),
      };
    }),
  );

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
            showBottomPanel("audit");
          },
        },
        {
          label: "Run all workspace tests",
          onSelect: () => {
            setView("tests");
            if (!sideOpen()) {
              sideHandle?.expand();
              setSideOpen(true);
            }
            void runAllTests();
          },
        },
        {
          label: "Format & Save active Compact file",
          keys: "mod+s",
          onSelect: () => {
            void formatActiveCompact();
            void persistCurrentWorkspace();
          },
        },
        {
          label: "Toggle Bottom Panel",
          keys: "mod+j",
          onSelect: () => {
            if (panelOpen()) {
              bottomHandle?.collapse();
              setPanelOpen(false);
            } else {
              bottomHandle?.expand();
              setPanelOpen(true);
            }
          },
        },
        ...VIEWS.filter((v) => v.keys).map((v) => ({
          label: `View: ${v.label}`,
          keys: v.keys,
          onSelect: () => pressView(v.id),
        })),
      ],
    },
    {
      heading: "Switch Network",
      actions: NETWORK_PRESETS.map((preset) => ({
        label: `Network: ${preset.label}`,
        onSelect: () => selectNetworkTarget(preset),
      })),
    },
    {
      heading: "Switch Example Workspace",
      actions: EXAMPLES.map((ex) => ({
        label: `Example: ${ex.name}`,
        onSelect: () => void switchToExample(ex),
      })),
    },
  ]);

  useCommands(commandGroups);

  const pressView = (id: ViewId) => {
    if (sideOpen() && view() === id) {
      sideHandle?.collapse();
      setSideOpen(false);
    } else {
      setView(id);
      if (!sideOpen()) {
        sideHandle?.expand();
        setSideOpen(true);
      }
    }
  };

  const toggleMaximised = () => {
    if (maximised()) {
      editorHandle?.expand();
      setMaximised(false);
    } else {
      editorHandle?.collapse();
      setMaximised(true);
    }
  };

  const statusBarNetworkLabel = () => {
    const t = target();
    if (t.kind === "local") {
      return `Local Simulator · #${networkInfo()?.blockHeight ?? 1} · ${networkInfo()?.ledgerEra ?? "ledger9"}`;
    }
    const st = remoteStatus();
    if (!st || st.state === "connecting") return `${t.label} · connecting…`;
    if (st.state === "needs-key") return `${t.label} · API key needed`;
    if (st.state === "connected") {
      return `${t.label} · #${st.blockHeight?.toLocaleString()} · ${st.latencyMs}ms`;
    }
    return `${t.label} · unreachable`;
  };

  return (
    <>
      <CommandMenu
        bindKeys
        open={commandsOpen()}
        onOpenChange={setCommandsOpen}
        placeholder="Search Midnight commands, networks, or examples…"
      />
      <ConnectDialog
        registry={playgroundWallet.registry}
        networkId={target().kind === "local" ? "simulator" : target().networkId}
        open={walletPickerOpen()}
        onOpenChange={setWalletPickerOpen}
      />
      <Workbench
        fill="viewport"
        aria-label="Moonproof Midnight Playground"
        classes={{ bar: shell.topBar }}
        bar={
          <>
            <div class={shell.topGroup}>
              <div class={shell.brand}>
                <span class={shell.brandMark} aria-hidden="true">
                  <svg width="14" height="14" viewBox="0 0 24 24" fill="none">
                    <path
                      d="M15.5 4.5a7.5 7.5 0 1 0 4 13.8A8.5 8.5 0 0 1 15.5 4.5z"
                      fill="currentColor"
                    />
                  </svg>
                </span>
                <span class={shell.brandTitle}>Moonproof</span>
              </div>

              <span class={shell.slash}>/</span>

              <button
                type="button"
                class={shell.pillButton}
                style="max-width:13.5rem;"
                onClick={() => setProjectsOpen(true)}
                data-testid="workspace-picker"
              >
                <span style="overflow:hidden;text-overflow:ellipsis;">{projectName()}</span>
                <ChevronDown class={shell.pillChevron} />
              </button>

              <span class={shell.divider} />

              <Button
                size="sm"
                variant="outline"
                disabled={busy()}
                onPress={() => {
                  const name = focusedContract() ?? compiled()[0]?.name;
                  if (target().kind === "remote") {
                    if (!liveSession()) {
                      setWalletPickerOpen(true);
                      return;
                    }
                    if (name) {
                      void deployRemoteContract(name).then((d) => {
                        toast.success(
                          `Deployed ${d.contractName} to ${target().label} at 0x${d.address.slice(0, 8)}…`,
                        );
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
                }}
                data-testid="topbar-deploy"
              >
                <Rocket size={13} /> Deploy
              </Button>

              <Show when={appEntry() !== undefined}>
                <Button
                  size="sm"
                  variant={previewOpen() ? "default" : "ghost"}
                  onPress={() => setPreviewOpen((v) => !v)}
                  data-testid="topbar-preview"
                >
                  <Globe size={13} /> Preview
                </Button>
              </Show>
            </div>

            <div class={shell.topGroup}>
              <button
                type="button"
                class={shell.cmdTrigger}
                onClick={() => setCommandsOpen(true)}
                aria-label="Open command palette"
                data-testid="command-palette-trigger"
              >
                <Search size={12} />
                <span class={shell.kbdHint}>⌘K</span>
              </button>

              <NetworkSwitcher
                target={target()}
                localInfo={networkInfo()}
                remoteStatus={remoteStatus()}
                onSelect={selectNetworkTarget}
                onRefreshRemote={() => void probeActiveRemote(target())}
                onWarp={(secs) => {
                  void session.warp(secs).then(async () => {
                    await syncSimulatorState();
                    toast.success(`Warped clock +${secs}s`);
                  });
                }}
                onReset={() => {
                  void session.resetNetwork().then(async () => {
                    await syncSimulatorState();
                    toast.info("Reset local Midnight simulator");
                  });
                }}
              />

              <AccountSwitcher
                target={target()}
                accounts={accounts()}
                activeAccount={activeAccount()}
                vault={vault()}
                discoveredWallets={discoveredWallets()}
                liveWallet={liveWallet()}
                walletBusy={walletBusy()}
                onSelect={(acct) => setActiveAccount(acct)}
                onFaucet={(acct) => {
                  void session.fundAccount(acct, 100_000, 5_000).then(async () => {
                    await syncSimulatorState();
                    toast.success(`Credited ${acct} +100,000 NIGHT / +5,000 DUST`);
                  });
                }}
                onConnectInAppWallet={(profile) => void handleConnectInAppWallet(profile).catch(() => {})}
                onConnectExtensionWallet={(key) => void handleConnectExtensionWallet(key).catch(() => {})}
                onSyncLiveWallet={() => void handleSyncLiveWallet()}
                onDisconnectLiveWallet={() => {
                  disconnectLiveWallet();
                  toast.info("Disconnected wallet");
                }}
                onOpenWallet={() => {
                  setView("wallet");
                  if (!sideOpen()) {
                    sideHandle?.expand();
                    setSideOpen(true);
                  }
                }}
              />

              <span class={shell.divider} aria-hidden="true" />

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
                  entry: activeTab(),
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
            </div>
          </>
        }
        status={
          <StatusBar
            start={
              <>
                <StatusBarItem onPress={() => pressView("deploy")}>
                  {statusBarNetworkLabel()}
                </StatusBarItem>
                <Show when={profileReport()}>
                  {(p) => (
                    <StatusBarItem onPress={() => showBottomPanel("audit")}>
                      ZKIR max k={p().maxK} · {p().totalRows.toLocaleString()} rows
                    </StatusBarItem>
                  )}
                </Show>
                <Show when={auditBundle()}>
                  {(a) => (
                    <StatusBarItem onPress={() => showBottomPanel("audit")}>
                      Privacy:{" "}
                      {a().report.findings.length === 0
                        ? "MP001–MP005 PASS"
                        : `${a().report.findings.length} finding(s)`}
                    </StatusBarItem>
                  )}
                </Show>
                <Show when={lsp.status() !== "ready"}>
                  <StatusBarItem>
                    {lsp.status() === "failed" ? "LSP offline" : "LSP starting…"}
                  </StatusBarItem>
                </Show>
              </>
            }
            language={languageDisplayName(activeTab())}
            cursor={cursor()}
            problems={problemCounts(problems())}
            onProblemsClick={() => showBottomPanel("problems")}
            tasks={[
              ...(busy() ? [{ id: "wasm", label: "Running WASM engine" }] : []),
              ...(testsRunning() ? [{ id: "tests", label: "Running tests" }] : []),
              ...(remoteStatus()?.state === "connecting"
                ? [{ id: "net", label: `Connecting to ${target().label}` }]
                : []),
            ]}
          />
        }
      >
        <div class={shell.frame}>
          <Toolbar aria-label="Views" orientation="vertical" class={shell.activity}>
            <For each={VIEWS}>
              {(v) => (
                <IconButton
                  label={v.label}
                  shortcut={v.shortcut}
                  tooltipSide="right"
                  isPressed={sideOpen() && view() === v.id}
                  onPress={() => pressView(v.id)}
                >
                  {v.icon}
                </IconButton>
              )}
            </For>
          </Toolbar>

          <ResizablePanelGroup
            orientation="horizontal"
            autoSaveId="moonproof-playground-shell"
            class={shell.panels}
          >
            <ResizablePanel
              id="side-bar"
              defaultSize={21}
              minSize="13rem"
              collapsible
              panelRef={(h) => {
                sideHandle = h;
              }}
              onCollapse={() => setSideOpen(false)}
              onExpand={() => setSideOpen(true)}
            >
              <div
                class={shell.view}
                hidden={view() !== "explorer"}
                role="region"
                aria-label="Explorer"
              >
                <FileExplorer
                  fs={fs}
                  title="Explorer"
                  icon={fileIcon}
                  activePath={activeTab()}
                  onOpen={openFile}
                  onMove={retargetMoved}
                  onDelete={(p) => closeTabs([p])}
                />
              </div>

              <div
                class={shell.view}
                hidden={view() !== "contracts"}
                role="region"
                aria-label="Contracts"
              >
                <ContractsView
                  compiled={compiled()}
                  deployed={deployed()}
                  remoteDeployed={remoteDeployedForActiveTarget()}
                  isRemote={target().kind === "remote"}
                  networkLabel={target().label}
                  hasLiveWallet={Boolean(liveWallet())}
                  onInspectContract={openContractInspector}
                  onQuickDeploy={(name) => {
                    if (target().kind === "remote") {
                      void deployRemoteContract(name).then((d) => {
                        toast.success(
                          `Deployed ${d.contractName} to ${target().label} at 0x${d.address.slice(0, 8)}…`,
                        );
                        openContractInspector(d.contractName, d.address);
                      });
                      return;
                    }
                    void deployContract(name).then((d) => {
                      toast.success(`Deployed ${d.contractName} at 0x${d.address.slice(0, 8)}…`);
                      openContractInspector(d.contractName, d.address);
                    });
                  }}
                  onAuditContract={(name) => {
                    void runAnalysisFor(name);
                    showBottomPanel("audit");
                  }}
                  onOpenRemoteDeploy={() => {
                    setView("deploy");
                    if (!sideOpen()) {
                      sideHandle?.expand();
                      setSideOpen(true);
                    }
                  }}
                />
              </div>

              <div
                class={shell.view}
                hidden={view() !== "deploy"}
                role="region"
                aria-label="Deploy and Network"
              >
                <DeployView
                  target={target()}
                  remoteStatus={remoteStatus()}
                  liveWallet={liveWallet()}
                  walletBusy={walletBusy()}
                  proofServerMode={proofServerMode()}
                  proofServerUrl={proofServerUrl()}
                  proofServerStatus={proofServerStatus()}
                  compiled={compiled()}
                  deployed={deployed()}
                  remoteDeployed={remoteDeployedForActiveTarget()}
                  network={networkInfo()}
                  activeAccount={activeAccount()}
                  busy={busy()}
                  onChangeProofServerMode={handleChangeProofServerMode}
                  onChangeProofServerUrl={setProofServerUrl}
                  onProbeProofServer={() => void probeActiveProofServer()}
                  onRefreshRemote={() => void probeActiveRemote(target())}
                  onOpenWallet={() => setWalletPickerOpen(true)}
                  onQuickConnectGenesis={async () => {
                    const genesis = vault().find((p) => p.isGenesis) ?? vault()[0];
                    if (genesis) {
                      await handleConnectInAppWallet(genesis);
                    }
                  }}
                  onDeploy={async (name, args, priv, wit) => {
                    const dep = await deployContract(name, args, priv, wit);
                    toast.success(`Deployed ${dep.contractName} at 0x${dep.address.slice(0, 8)}…`);
                    openContractInspector(dep.contractName, dep.address);
                  }}
                  onDeployRemote={async (name, args, priv, wit) => {
                    const dep = await deployRemoteContract(name, args, priv, wit);
                    toast.success(
                      `Deployed ${dep.contractName} to ${target().label} at 0x${dep.address.slice(0, 8)}…`,
                    );
                    openContractInspector(dep.contractName, dep.address);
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
                      await session.registerCborBase64(name, b64, zkirMap);
                      await syncSimulatorState();
                      toast.success(`Registered compiled runtime-ir.cbor: ${name}`);
                      openContractInspector(name);
                    } finally {
                      setBusy(false);
                    }
                  }}
                  onLiftStock={async (name, indexJs, infoJson, zkirMap) => {
                    setBusy(true);
                    try {
                      await session.registerLifted(name, indexJs, infoJson, zkirMap);
                      await syncSimulatorState();
                      toast.success(`Lifted stock compactc index.js in WASM: ${name}`);
                      openContractInspector(name);
                    } finally {
                      setBusy(false);
                    }
                  }}
                  onWarp={async (secs) => {
                    await session.warp(secs);
                    await syncSimulatorState();
                    toast.success(`Warped clock +${secs}s`);
                  }}
                  onMine={async (n) => {
                    await session.mineBlocks(n);
                    await syncSimulatorState();
                  }}
                  onSnapshot={async (label: string | undefined) => {
                    const s = await session.snapshot(label);
                    await syncSimulatorState();
                    toast.success(`Created snapshot #${s.id} (${s.label})`);
                  }}
                  onRevertSnapshot={async (id) => {
                    await session.revertSnapshot(id);
                    await syncSimulatorState();
                    toast.info(`Reverted to snapshot #${id}`);
                  }}
                />
              </div>

              <div
                class={shell.view}
                hidden={view() !== "tests"}
                role="region"
                aria-label="Tests"
              >
                <div class={viewHeader.header}>
                  <span class={viewHeader.title}>Tests</span>
                </div>
                <TestResults
                  flush
                  class={shell.scroll}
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
                  onSelect={(loc: SourceLocation) => jumpToLocation(loc.uri, loc.line ?? 1)}
                  empty={
                    <EmptyState
                      placement="section"
                      icon={<FlaskConical />}
                      heading="No test files found"
                      description="Create a tests/*.test.ts file using @moonproof/node/test to test contracts in the browser."
                    />
                  }
                />
              </div>

              <div
                class={shell.view}
                hidden={view() !== "wallet"}
                role="region"
                aria-label="Midnight Wallet"
              >
                <WalletView
                  target={target()}
                  accounts={accounts()}
                  activeAccount={activeAccount()}
                  vault={vault()}
                  liveWallet={liveWallet()}
                  walletBusy={walletBusy()}
                  proofServerMode={proofServerMode()}
                  proofServerUrl={proofServerUrl()}
                  proofServerStatus={proofServerStatus()}
                  discoveredWallets={discoveredWallets()}
                  onChangeProofServerMode={handleChangeProofServerMode}
                  onChangeProofServerUrl={setProofServerUrl}
                  onProbeProofServer={() => void probeActiveProofServer()}
                  onCancelWalletSync={() => {
                    cancelPendingWalletConnect();
                    setWalletBusy(false);
                    toast.info("Cancelled wallet sync");
                  }}
                  onSelectAccount={setActiveAccount}
                  onFaucet={async (name) => {
                    await session.fundAccount(name, 100_000, 5_000);
                    await syncSimulatorState();
                    toast.success(`Funded ${name} with +100,000 NIGHT / +5,000 DUST`);
                  }}
                  onTransfer={async (from, to, amt) => {
                    await session.transferNight(from, to, amt);
                    await syncSimulatorState();
                    toast.success(`Transferred ${amt.toLocaleString()} NIGHT from ${from} to ${to}`);
                  }}
                  onCreateAccount={async (name, phrase) => {
                    const acct = await session.createWalletAccount(name, phrase);
                    await syncSimulatorState();
                    setActiveAccount(acct.name);
                    toast.success(`Created Midnight account "${acct.name}"`);
                  }}
                  onGenerateMnemonic={() => session.generateMnemonic(24)}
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
              </div>

              <div
                class={shell.view}
                hidden={view() !== "search"}
                role="region"
                aria-label="Search"
              >
                <SearchView
                  files={() => fs.files()}
                  read={(p) => fs.read(p)}
                  onOpen={jumpToLocation}
                />
              </div>
            </ResizablePanel>

            <ResizableHandle />

            <ResizablePanel id="main-area" defaultSize={79}>
              <ResizablePanelGroup
                orientation="vertical"
                autoSaveId="moonproof-playground-main"
              >
                <ResizablePanel
                  id="editor-area"
                  defaultSize={62}
                  minSize={20}
                  collapsible
                  panelRef={(h) => {
                    editorHandle = h;
                  }}
                  onCollapse={() => setMaximised(true)}
                  onExpand={() => setMaximised(false)}
                >
                  <ResizablePanelGroup orientation="horizontal">
                    <ResizablePanel
                      id="code-pane"
                      defaultSize={previewOpen() && appEntry() ? 55 : 100}
                      minSize={25}
                    >
                      <EditorTabs
                        fill
                        aria-label="Open files"
                        items={editorTabs()}
                        selectedKey={activeTab()}
                        onSelectionChange={(k) => setActiveTab(String(k))}
                        onClose={closeTabs}
                        onReorder={setOpenTabs}
                        actions={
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
                                showBottomPanel("audit");
                              }}
                            >
                              <Flame />
                            </IconButton>
                            <IconButton
                              label="Format Compact document"
                              shortcut="⌘S"
                              size="sm"
                              tooltipSide="bottom"
                              isDisabled={!isCompact(activeTab() ?? "")}
                              onPress={() => void formatActiveCompact()}
                            >
                              <WandSparkles />
                            </IconButton>
                          </>
                        }
                        empty={
                          <EmptyState
                            placement="section"
                            icon={<FileCode />}
                            heading="No file open"
                            description="Open a .compact contract from Explorer or press ⌘K for all Midnight commands."
                          />
                        }
                      >
                        {(tab) => {
                          const parsed = parseContractTab(tab.id);
                          if (parsed) {
                            const targetName = parsed.contractName;
                            const targetAddr = parsed.address;
                            return (
                              <ContractPage
                                contractName={targetName}
                                surface={compiled().find((c) => c.name === targetName)}
                                deployed={
                                  target().kind === "remote"
                                    ? remoteDeployedForActiveTarget().find(
                                        (d) =>
                                          (targetAddr && d.address === targetAddr) ||
                                          d.contractName === targetName,
                                      )
                                    : deployed().find(
                                        (d) =>
                                          (targetAddr && d.address === targetAddr) ||
                                          d.contractName === targetName,
                                      )
                                }
                                activeAccount={
                                  target().kind === "remote"
                                    ? liveWallet()?.name ?? "wallet"
                                    : activeAccount()
                                }
                                isRemote={target().kind === "remote"}
                                hasLiveWallet={Boolean(liveWallet())}
                                networkLabel={target().label}
                                revision={simRevision()}
                                onDeploy={async (name) => {
                                  if (target().kind === "remote") {
                                    const d = await deployRemoteContract(name);
                                    toast.success(
                                      `Deployed ${d.contractName} to ${target().label} at 0x${d.address.slice(0, 8)}…`,
                                    );
                                    return;
                                  }
                                  const d = await deployContract(name);
                                  toast.success(
                                    `Deployed ${d.contractName} at 0x${d.address.slice(0, 8)}…`,
                                  );
                                }}
                                onCallCircuit={(addr, circuit, args, opts) =>
                                  target().kind === "remote"
                                    ? callRemoteContractCircuit(addr, circuit, args)
                                    : callContractCircuit(addr, circuit, args, opts)
                                }
                                onReadPrivateState={(addr, acct) =>
                                  session.readPrivateState(addr, acct)
                                }
                                onSavePrivateState={async (addr, acct, val) => {
                                  await session.setPrivateState(addr, acct, val);
                                }}
                                onCodegen={(name, lang) => session.codegen(name, lang)}
                                onAudit={(name) => session.audit(name)}
                                onProfile={(name) => session.profile(name)}
                                onCoverage={(addr) => session.coverage(addr)}
                                onOpenTrace={(out) => {
                                  setTraceTitle(`${out.contractName}.${out.circuit}()`);
                                  setTraceText(out.traceText);
                                  setTraceEvents(out.traceEvents);
                                  showBottomPanel("trace");
                                }}
                              />
                            );
                          }

                          return (
                            <MonacoEditor
                              label={tab.title ?? tab.label}
                              language={languageOf(tab.id)}
                              uri={uriOf(tab.id)}
                              lsp={isCompact(tab.id) ? lsp : undefined}
                              value={fs.read(tab.id) ?? ""}
                              inlineAnnotations={inlineAnnotations().get(tab.id)}
                              onChange={(text) => {
                                fs.write(tab.id, text);
                                setRevision((n) => n + 1);
                              }}
                              onCursorChange={setCursor}
                              onEditor={(ed) => {
                                editors.set(tab.id, ed);
                                return () => editors.delete(tab.id);
                              }}
                              class={place.fill}
                              flush
                              lineNumbers
                              folding
                              minHeight="100%"
                              maxHeight="100%"
                            />
                          );
                        }}
                      </EditorTabs>
                    </ResizablePanel>

                    <Show when={previewOpen() && appEntry() !== undefined}>
                      <ResizableHandle />
                      <ResizablePanel id="preview-pane" defaultSize={45} minSize={24}>
                        <PreviewPane
                          entry={appEntry()!}
                          files={() => filesOf(fs)}
                          revision={revision()}
                          account={activeAccount()}
                          simRevision={simRevision()}
                          isRemote={target().kind === "remote"}
                          networkId={target().kind === "local" ? "simulator" : target().networkId}
                          networkLabel={target().label}
                          remoteStatus={remoteStatus()}
                          liveSession={liveSession()}
                          registry={playgroundWallet.registry}
                          host={moonproofHost}
                        />
                      </ResizablePanel>
                    </Show>
                  </ResizablePanelGroup>
                </ResizablePanel>

                <ResizableHandle />

                <ResizablePanel
                  id="bottom-panel"
                  defaultSize={38}
                  minSize={15}
                  collapsible
                  panelRef={(h) => {
                    bottomHandle = h;
                  }}
                  onCollapse={() => setPanelOpen(false)}
                  onExpand={() => setPanelOpen(true)}
                >
                  <ResponsiveTabs
                    aria-label="Bottom panel"
                    keepMounted
                    fill
                    selectedKey={bottom()}
                    onSelectionChange={(k) => setBottom(k as BottomId)}
                    items={[
                      { id: "audit", label: "Audit & Profile" },
                      { id: "console", label: "Console" },
                      { id: "trace", label: "Trace (-vvv)" },
                      {
                        id: "transactions",
                        label: "Transactions",
                        count: transactions().length,
                      },
                      {
                        id: "problems",
                        label: "Problems",
                        count: problems().length,
                      },
                      { id: "output", label: "Output" },
                    ]}
                    actions={
                      <>
                        <Show when={bottom() === "console"}>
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
                          <IconButton
                            label="Reset simulator"
                            size="sm"
                            tooltipSide="bottom"
                            onPress={() => replHandle?.run(":reset")}
                          >
                            <RotateCw />
                          </IconButton>
                        </Show>
                        <IconButton
                          label={maximised() ? "Restore panel" : "Maximise panel"}
                          size="sm"
                          tooltipSide="bottom"
                          onPress={toggleMaximised}
                        >
                          {maximised() ? <Minimize2 /> : <Maximize2 />}
                        </IconButton>
                        <IconButton
                          label="Close panel"
                          shortcut="⌘J"
                          size="sm"
                          tooltipSide="bottom"
                          onPress={() => {
                            bottomHandle?.collapse();
                            setPanelOpen(false);
                          }}
                        >
                          <X />
                        </IconButton>
                      </>
                    }
                  >
                    {(tab) => {
                      if (tab.id === "audit") {
                        return (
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
                        );
                      }
                      if (tab.id === "console") {
                        return (
                          <MoonproofConsole
                            defaultContract={focusedContract()}
                            onSubmit={handleConsoleSubmit}
                            handle={(h) => {
                              replHandle = h;
                            }}
                          />
                        );
                      }
                      if (tab.id === "trace") {
                        return (
                          <TracePanel
                            title={traceTitle()}
                            traceText={traceText()}
                            traceEvents={traceEvents()}
                          />
                        );
                      }
                      if (tab.id === "transactions") {
                        return (
                          <TransactionsPanel
                            transactions={transactions()}
                            onSelectTrace={(tx) => {
                              setTraceTitle(`${tx.contractName}.${tx.circuit}()`);
                              setTraceText(tx.traceText ?? "");
                              setTraceEvents(tx.traceEvents ?? []);
                              showBottomPanel("trace");
                            }}
                            onRerun={(tx) => {
                              void callContractCircuit(tx.address, tx.circuit, tx.args, {
                                witnesses: tx.witnesses ? { ...tx.witnesses } : undefined,
                                simulate: tx.kind === "simulate",
                              });
                            }}
                            onClear={() => setTransactions([])}
                          />
                        );
                      }
                      if (tab.id === "problems") {
                        return (
                          <ProblemsPanel
                            flush
                            problems={problems()}
                            onSelect={(loc: SourceLocation) => {
                              jumpToLocation(loc.uri, loc.line ?? 1);
                            }}
                          />
                        );
                      }
                      return (
                        <ConsoleLogView
                          entries={outputLog()}
                          height="100%"
                          timestamps="auto"
                          defaultFollow
                        />
                      );
                    }}
                  </ResponsiveTabs>
                </ResizablePanel>
              </ResizablePanelGroup>
            </ResizablePanel>
          </ResizablePanelGroup>
        </div>
      </Workbench>

      <ProjectDialog
        open={projectsOpen()}
        onOpenChange={setProjectsOpen}
        examples={EXAMPLES}
        savedProjects={savedProjects()}
        currentName={projectName()}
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
    </>
  );
}

export function App() {
  return (
    <ArcProvider theme={THEME} density="compact">
      <PlaygroundWorkbench />
    </ArcProvider>
  );
}
