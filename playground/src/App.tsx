import { ActionMenu, ArcProvider, EmptyState, IconButton, defineSettings } from "@barqjs/arc";
import { streamTransport } from "@barqjs/arc-code/language";
import { defineMonacoLanguage } from "@barqjs/arc-monaco";
import { createPlayground, isTestFile } from "@barqjs/arc-playground";
import { downloadFile } from "@barqjs/arc-playground/projects";
import {
  type CoverageNode,
  type DocumentEditor,
  RunLog,
  StatusBarItem,
  type VirtualFsEntry,
  type WorkbenchPanel,
  type WorkbenchView,
  resultTreeControls,
  treeOfPaths,
} from "@barqjs/arc-workbench";
import { type Child, Show, createEffect, createMemo, createSignal, onCleanup, untrack } from "@barqjs/core";
import { Box } from "@barqjs/lucide/icons/box";
import { Download } from "@barqjs/lucide/icons/download";
import { FileChartColumn } from "@barqjs/lucide/icons/file-chart-column";
import { FileCode } from "@barqjs/lucide/icons/file-code";
import { FileCog } from "@barqjs/lucide/icons/file-cog";
import { FileText } from "@barqjs/lucide/icons/file-text";
import { FlaskConical } from "@barqjs/lucide/icons/flask-conical";
import { Folder } from "@barqjs/lucide/icons/folder";
import { FolderOpen } from "@barqjs/lucide/icons/folder-open";
import { RefreshCw } from "@barqjs/lucide/icons/refresh-cw";
import { Rocket } from "@barqjs/lucide/icons/rocket";
import { RotateCw } from "@barqjs/lucide/icons/rotate-cw";
import { Shield } from "@barqjs/lucide/icons/shield";
import { SquareChartGantt } from "@barqjs/lucide/icons/square-chart-gantt";
import { Wallet as WalletIcon } from "@barqjs/lucide/icons/wallet";
import { ConnectDialog } from "@moonproof/wallet-ui";
import * as monaco from "monaco-editor";

import {
  contractPath,
  countsText,
  coverageNode,
  declarationOf,
  largestCircuit,
  severityCounts,
} from "./compact/analysis.ts";
import { CONSOLE_STARTERS } from "./compact/console.ts";
import { type MoonproofDomain, PREVIEW_ORIGIN, moonproofDomain } from "./compact/domain.ts";
import { COMPACT } from "./compact/language.ts";
import type { AuditRuleInfo, DeployedSummary } from "./compact/protocol.ts";
import { SETTINGS } from "./compact/settings.ts";
import { playgroundTemplates } from "./compact/toolchain.ts";
import { TRANSACTION_KINDS } from "./compact/transactions.ts";
import {
  MANIFEST,
  ROOT_URI,
  contractNameFromPath,
  isCompact,
  isContractTab,
  parseAnalysisTab,
  parseContractTab,
} from "./compact/workspace.ts";
import { EXAMPLES } from "./examples/index.ts";
import { httpImages } from "./linux/machine.ts";
import { linuxToolchain } from "./linux/toolchain.ts";
import { serveTypeScript } from "./compact/typescript.ts";
import { TEST_STATE, moonproofPreviewAdapter } from "./preview/adapter.ts";
import { moonproofPackages } from "./preview/packages.ts";
import { THEME } from "./theme.ts";
import { AccountPicker } from "./views/AccountPicker.tsx";
import { AnalysisPanel } from "./views/AnalysisPanel.tsx";
import { AnalysisReport } from "./views/AnalysisReport.tsx";
import { ContractPage } from "./views/ContractPage.tsx";
import { ContractsView } from "./views/ContractsView.tsx";
import { DeployView } from "./views/DeployView.tsx";
import { NetworkPicker, networkStatusText, networkTone } from "./views/NetworkPicker.tsx";
import { TerminalPanel } from "./views/TerminalPanel.tsx";
import { TransactionDetail } from "./views/TransactionDetail.tsx";
import { WalletView } from "./views/WalletView.tsx";

function MoonproofMark() {
  return (
    <svg viewBox="0 0 24 24" fill="none">
      <path d="M15.5 4.5a7.5 7.5 0 1 0 4 13.8A8.5 8.5 0 0 1 15.5 4.5z" fill="currentColor" />
    </svg>
  );
}

function fileIcon(entry: VirtualFsEntry, expanded: boolean): Child {
  if (entry.kind === "folder") return expanded ? <FolderOpen /> : <Folder />;
  if (isTestFile(entry.path)) return <FlaskConical />;
  if (entry.path.endsWith(".compact")) return <FileCode />;
  if (entry.path.endsWith(".toml") || entry.path.endsWith(".json")) return <FileCog />;
  if (entry.path.endsWith(".ts") || entry.path.endsWith(".tsx")) return <FileCode />;
  return <FileText />;
}

function Playground() {
  defineMonacoLanguage(monaco, COMPACT);
  const settings = defineSettings("moonproof-playground", SETTINGS);
  const toolchain = linuxToolchain(() => httpImages(new URL(`${import.meta.env.BASE_URL}linux/`, location.href)));
  // Assigned once the playground exists; the playground calls into it only after.
  let mp: MoonproofDomain;
  let tsService: ReturnType<typeof serveTypeScript> | undefined;
  const pendingDecls: Record<string, string> = {};
  const playground = createPlayground({
    id: "moonproof-playground",
    root: ROOT_URI,
    language: {
      monaco,
      id: "compact",
      matches: isCompact,
      // createPlayground starts the server while it is still being made, so
      // the workspace is read a microtask later, once `playground` exists.
      transport: async () =>
        streamTransport(await Promise.resolve().then(() => toolchain.languageStreams(playground.fs))),
      serverName: "moonproof lsp",
      onCommand: (command) => mp.lensCommand(command),
    },
    examples: EXAMPLES.map((one) => ({
      id: one.id,
      title: one.name,
      description: one.description,
      files: treeOfPaths(Object.entries(one.files)),
      entry: one.entry,
    })),
    templates: playgroundTemplates(toolchain),
    build: { label: "Build contracts", run: (context) => mp.buildContracts(context) },
    repl: {
      label: "Compact console",
      prompt: "moonproof>",
      placeholder: ":help lists the commands",
      hint: "Tab completes · Enter runs",
      evaluate: () => ({ kind: "error", text: "The console runs :commands. :help lists them." }),
      commands: () => mp.replCommands,
      starters: () => CONSOLE_STARTERS,
      context: () =>
        `${mp.target().label} · ${
          mp.target().kind === "local" ? mp.activeAccount() : (mp.liveWallet()?.name ?? "no wallet")
        } · ${mp.focusedContract() ?? "no contract"}`,
      actions: () => (
        <IconButton
          label="Reset simulator"
          size="xs"
          tooltipSide="bottom"
          onPress={() => playground.repl()?.run(":reset")}
        >
          <RotateCw />
        </IconButton>
      ),
    },
    preview: {
      origin: PREVIEW_ORIGIN,
      wasmURL: `${import.meta.env.BASE_URL}esbuild.wasm`,
      adapter: moonproofPreviewAdapter(() => mp.previewHost),
      npm: async () => ({ packages: await moonproofPackages() }),
      testServices: { [TEST_STATE]: () => untrack(mp.previewHost.state) },
      onDeclarations: (decls) => {
        if (tsService !== undefined) tsService.addDeclarations(decls);
        else Object.assign(pendingDecls, decls);
      },
    },
    terminal: {
      label: "Terminal",
      content: () => <TerminalPanel fs={playground.fs} playground={playground} toolchain={toolchain} />,
    },
    settings,
    onOpen: (project) => mp.opened(project),
  });
  mp = moonproofDomain(playground, settings, toolchain);
  tsService = serveTypeScript(playground.fs);
  if (Object.keys(pendingDecls).length > 0) tsService.addDeclarations(pendingDecls);
  onCleanup(() => tsService?.dispose());

  const [rules, setRules] = createSignal<readonly AuditRuleInfo[]>([]);
  void mp.session.call("auditRules", []).then(setRules);
  const files = createMemo(() => playground.fs.files());
  const controls = resultTreeControls({ defaultGroupBy: "circuit" });

  const focused = () => {
    const name = mp.focusedContract() ?? mp.compiled()[0]?.name;
    return name === undefined ? undefined : mp.analyses().get(name);
  };

  /** The entries of `[audit] allow`, read with the audit's own reader. */
  const [allowed, setAllowed] = createSignal<readonly string[]>([]);
  createEffect(
    () => playground.fs.read(MANIFEST),
    (manifest) => {
      if (manifest === undefined) setAllowed([]);
      else void mp.session.call("auditAllow", [manifest]).then(setAllowed, () => setAllowed([]));
    },
  );

  /** Where a contract's source declares a witness or a circuit, from the language server's symbols. */
  function declared(contract: string, kind: string, name: string) {
    const path = contractPath(files(), contract);
    return path === undefined ? undefined : declarationOf(path, playground.client?.symbols(playground.uriOf(path)), kind, name);
  }

  function exportSarif(contract: string) {
    const analysis = mp.analyses().get(contract);
    if (analysis === undefined) return;
    downloadFile(
      new Blob([JSON.stringify(analysis.audit.sarif, null, 2)], { type: "application/sarif+json" }),
      `${contract}.sarif.json`,
    );
  }

  function exportLcov(contract: string) {
    const coverage = mp.analyses().get(contract)?.coverage;
    if (coverage === undefined) return;
    downloadFile(new Blob([coverage.lcov], { type: "text/plain" }), `${contract}.lcov`);
  }

  const coverage = createMemo((): readonly CoverageNode[] =>
    [...mp.analyses().values()].flatMap((analysis) =>
      analysis.coverage === undefined ? [] : [coverageNode(files(), analysis.contract, analysis.coverage)],
    ),
  );

  const views: readonly WorkbenchView[] = [
    {
      id: "contracts",
      label: "Contracts",
      icon: <Box />,
      keys: "mod+shift+m",
      content: () => (
        <ContractsView
          compiled={mp.compiled()}
          deployed={mp.shownDeployed()}
          revision={`${mp.target().id}/${String(mp.simRevision())}/${String(mp.remoteDeployed().length)}`}
          onOpen={(name, address, circuit, how) =>
            mp.openContractInspector(
              name,
              address,
              circuit === undefined ? undefined : { section: "circuits", member: circuit },
              how,
            )
          }
          onShowDeploy={() => playground.layout()?.showView("deploy")}
        />
      ),
    },
    {
      id: "deploy",
      label: "Deploy",
      icon: <Rocket />,
      keys: "mod+shift+d",
      content: () => (
        <DeployView
          target={mp.target()}
          liveWallet={mp.liveWallet()}
          walletBusy={mp.walletBusy()}
          compiled={mp.compiled()}
          deployed={mp.shownDeployed()}
          activeAccount={mp.activeAccount()}
          onChangeTarget={() => void mp.chooseNetwork()}
          onOpenWallet={() => mp.setWalletPickerOpen(true)}
          onQuickConnectGenesis={async () => {
            const genesis = mp.vault().find((p) => p.isGenesis) ?? mp.vault()[0];
            if (genesis) await mp.connectDevWallet(genesis);
          }}
          onDeploy={(name, args, priv, wit) => mp.deployOn(name, args, priv, wit)}
          onJoinRemote={async (name, addr, priv, wit) => {
            const dep = await mp.joinRemoteContract(name, addr, priv, wit);
            mp.openContractInspector(dep.contractName, dep.address);
          }}
          blockfrostKey={mp.blockfrostKey}
          onInspect={mp.openContractInspector}
          onUploadCbor={async (name, b64, zkirMap) => {
            mp.setBusy(true);
            try {
              await mp.session.call("registerCborBase64", [name, b64, zkirMap]);
              await mp.syncSimulatorState();
              mp.openContractInspector(name);
            } finally {
              mp.setBusy(false);
            }
          }}
          onLiftStock={async (name, indexJs, infoJson, typedIr, sourceMap, zkirMap) => {
            mp.setBusy(true);
            try {
              await mp.session.call("registerLifted", [name, indexJs, infoJson, typedIr, sourceMap, zkirMap]);
              await mp.syncSimulatorState();
              mp.openContractInspector(name);
            } finally {
              mp.setBusy(false);
            }
          }}
        />
      ),
    },
    // Not ⇧⌘W: browsers close the window on it.
    {
      id: "wallet",
      label: "Wallet",
      icon: <WalletIcon />,
      keys: "mod+shift+k",
      content: () => (
        <WalletView
          target={mp.target()}
          accounts={mp.accounts()}
          activeAccount={mp.activeAccount()}
          vault={mp.vault()}
          liveWallet={mp.liveWallet()}
          walletBusy={mp.walletBusy()}
          discoveredWallets={mp.discoveredWallets()}
          onCancelWalletSync={mp.disconnectLiveWallet}
          onSelectAccount={mp.setActiveAccount}
          onFaucet={mp.fundAccount}
          onTransfer={async (from, to, amt) => {
            await mp.session.call("transferNight", [from, to, amt]);
            await mp.syncSimulatorState();
          }}
          onCreateAccount={async (name, phrase) => {
            const acct = await mp.session.call("createWalletAccount", [name, phrase]);
            await mp.syncSimulatorState();
            mp.setActiveAccount(acct.name);
          }}
          onGenerateMnemonic={() => mp.session.call("generateMnemonic", [24])}
          onConnectDevWallet={(p) => mp.connectDevWallet(p).then(() => {}, () => {})}
          onCreateDevWalletKey={(n, k, s, a) => mp.createDevWalletKey(n, k, s, a).then(() => {})}
          onDeleteDevWalletKey={mp.deleteDevWalletKey}
          onSyncLiveWallet={mp.syncLiveWallet}
          onSendLiveTransfer={mp.sendLiveTransfer}
          onConnectExtensionWallet={(k) => mp.connectExtensionWallet(k).then(() => {}, () => {})}
          onDisconnectLiveWallet={mp.disconnectLiveWallet}
        />
      ),
    },
  ];

  function panels(): WorkbenchPanel[] {
    const analysis = focused();
    const open = analysis === undefined ? 0 : analysis.audit.findings.filter((f) => !f.allowed).length;
    return [
      {
        id: "transactions",
        label: "Transactions",
        count: mp.runs.entries().length,
        keys: "g t",
        content: () => (
          <RunLog
            flush
            aria-label="Transactions"
            entries={mp.runs.entries()}
            selected={mp.run()}
            onSelect={mp.setRun}
            kinds={TRANSACTION_KINDS}
            detail={(t) => (
              <TransactionDetail
                transaction={t}
                onShowFindings={() => mp.showAnalysis(t.contractName)}
              />
            )}
            canRerun={(t) => t.kind !== "deploy" && mp.target().kind === "local"}
            onRerun={(t) => {
              void mp
                .callContractCircuit(t.address, t.circuit, t.args, {
                  ...(t.witnesses === undefined ? {} : { witnesses: { ...t.witnesses } }),
                  simulate: t.kind === "simulate",
                })
                .then((out) => mp.setRun(mp.runOfOutcome.get(out)));
            }}
            onClear={() => {
              mp.runs.clear();
              mp.setRun(undefined);
            }}
            empty="Deploys, calls and simulations are kept here with the project, each with its ledger change and trace."
          />
        ),
      },
      {
        id: "analysis",
        label: "Analysis",
        ...(open === 0 ? {} : { count: open }),
        actions: () => (
          <>
            <controls.Controls />
            <IconButton
              label="Analyse again"
              size="xs"
              tooltipSide="bottom"
              isDisabled={mp.compiled().length === 0 || mp.analysing()}
              onPress={() => void mp.analyseAll()}
            >
              <RefreshCw />
            </IconButton>
            <IconButton
              label="Open report"
              size="xs"
              tooltipSide="bottom"
              isDisabled={focused() === undefined}
              onPress={() => mp.openReport(focused()?.contract)}
            >
              <SquareChartGantt />
            </IconButton>
            <ActionMenu
              size="xs"
              actions={[
                {
                  id: "sarif",
                  label: "Export SARIF",
                  icon: <Download />,
                  isDisabled: focused() === undefined,
                  onAction: () => exportSarif(focused()?.contract ?? ""),
                },
                {
                  id: "lcov",
                  label: "Export LCOV",
                  icon: <Download />,
                  isDisabled: focused()?.coverage === undefined,
                  onAction: () => exportLcov(focused()?.contract ?? ""),
                },
              ]}
            />
          </>
        ),
        content: () => (
          <AnalysisPanel
            analysis={focused()}
            rules={rules()}
            files={files()}
            controls={controls}
            selected={mp.analysisSelection()}
            onSelectedChange={mp.setAnalysisSelection}
            analysing={mp.analysing()}
            error={mp.analysisError()}
            hasSources={files().some(isCompact) && mp.compiled().length === 0 && !playground.building()}
            witnessAt={(contract, witness) => declared(contract, "witness", witness)}
            circuitAt={(contract, circuit) => declared(contract, "circuit", circuit)}
            onGoTo={(location, how) => playground.goTo(location, how)}
            onAllow={(finding) => void mp.allow(finding)}
            onShowRun={mp.showRun}
            onAnalyse={() => void mp.analyseAll()}
            onBuild={() => void playground.build()}
            onShowProblems={() => playground.layout()?.showPanel("problems")}
            onShowOutput={() => playground.layout()?.showPanel("output")}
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
        const focus = () => mp.contractFocus().get(targetName);
        const setFocus = (section: string, member?: string) =>
          mp.setContractFocus((before) =>
            new Map(before).set(targetName, member === undefined ? { section } : { section, member }),
          );
        const source = () => contractPath(files(), targetName);
        return (
          <ContractPage
            contractName={targetName}
            surface={mp.compiled().find((c) => c.name === targetName)}
            deployed={mp.shownDeployed().find(matching)}
            analysis={mp.analyses().get(targetName)}
            runs={mp.runs.entries().filter((run) => run.contractName === targetName).slice(0, 5)}
            source={source() === undefined ? undefined : playground.fs.read(source() ?? "")}
            sourcePath={source()}
            accounts={mp.accounts()}
            signer={mp.target().kind === "remote" ? (mp.liveWallet()?.name ?? "wallet") : mp.activeAccount()}
            isRemote={mp.target().kind === "remote"}
            hasLiveWallet={Boolean(mp.liveWallet())}
            networkLabel={mp.target().label}
            revision={mp.simRevision()}
            section={focus()?.section}
            onSectionChange={(section) => setFocus(section)}
            member={focus()?.member}
            onMemberChange={(member) => setFocus(focus()?.section ?? "circuits", member)}
            onDeploy={async (name) => {
              await mp.deployOn(name);
            }}
            onCallCircuit={mp.callOn}
            runOf={(out) => mp.runOfOutcome.get(out)}
            onShowRun={mp.showRun}
            onShowAnalysis={() => mp.showAnalysis(targetName)}
            onOpenReport={() => mp.openReport(targetName)}
            onOpenSource={(path) => playground.show(path)}
            onReadPrivateState={mp.readPrivateStateOn}
            onSavePrivateState={async (addr, acct, val) => {
              await mp.session.call("setPrivateState", [addr, acct, val]);
            }}
            onCodegen={(name, lang) => mp.session.call("codegen", [name, lang])}
          />
        );
      },
    },
    {
      id: "analysis-report",
      matches: (id) => parseAnalysisTab(id) !== undefined,
      label: (id) => ({ label: `Analysis: ${parseAnalysisTab(id) ?? ""}`, icon: <Shield /> }),
      render: (doc) => {
        const contract = parseAnalysisTab(doc.id) ?? "";
        const [section, setSection] = createSignal<string | undefined>();
        return (
          <AnalysisReport
            contract={contract}
            analysis={mp.analyses().get(contract)}
            rules={rules()}
            allowlist={allowed()}
            files={files()}
            compilerVersion={mp.compiled().find((c) => c.name === contract)?.languageVersion}
            analysing={mp.analysing()}
            section={section()}
            onSectionChange={setSection}
            onGoTo={(location, how) => playground.goTo(location, how)}
            onAnalyse={() => void mp.analyseAll()}
            onExportSarif={() => exportSarif(contract)}
            onExportLcov={() => exportLcov(contract)}
            onDisallow={(key) => void mp.disallow(key)}
          />
        );
      },
    },
  ];

  /** The status bar's analysis: the focused contract's open findings. */
  function analysisStatus() {
    const analysis = focused();
    if (analysis === undefined) return undefined;
    const open = severityCounts(analysis.audit);
    const count = open.bySeverity.high + open.bySeverity.medium + open.bySeverity.low;
    const largest = largestCircuit(analysis.profile);
    return {
      count,
      label: `Privacy audit of ${analysis.contract}: ${countsText(analysis.audit)}.${
        largest === undefined ? "" : ` Largest circuit k=${String(largest.k)}.`
      } Show the Analysis panel.`,
    };
  }

  return (
    <>
      <ConnectDialog
        registry={mp.wallet.registry}
        networkId={mp.target().kind === "local" ? "simulator" : mp.target().networkId}
        open={mp.walletPickerOpen()}
        onOpenChange={mp.setWalletPickerOpen}
      />
      <playground.App
        brand={{ mark: <MoonproofMark />, title: "Moonproof" }}
        aria-label="Moonproof Midnight Playground"
        views={views}
        panels={panels()}
        editors={editors}
        fileIcon={fileIcon}
        tasks={[
          ...(mp.busy() ? [{ id: "wasm", label: "Running the simulator" }] : []),
          ...(mp.remoteStatus()?.state === "connecting"
            ? [{ id: "net", label: `Connecting to ${mp.target().label}` }]
            : []),
        ]}
        languageOf={(id) => (isContractTab(id) ? "Compact" : undefined)}
        testsEmpty={
          <EmptyState
            placement="section"
            icon={<FlaskConical />}
            heading="No tests"
            description="Add a tests/*.test.ts file importing @moonproof/test to test the contracts in the preview."
          />
        }
        coverage={coverage()}
        onShowCoverage={(node) => {
          mp.setShowCoverage(true);
          if (node.location !== undefined) playground.goTo(node.location);
        }}
        editor={{
          coverage: mp.coverageFor,
          actions: (path) => {
            const contract = contractNameFromPath(path);
            return (
              <Show when={contract !== undefined && mp.compiled().some((c) => c.name === contract)}>
                <IconButton
                  label="Deploy the contract"
                  size="xs"
                  tooltipSide="bottom"
                  isDisabled={mp.busy()}
                  onPress={() => void mp.deployOn(contract ?? "")}
                >
                  <Rocket />
                </IconButton>
                <IconButton
                  label="Open the contract's page"
                  size="xs"
                  tooltipSide="bottom"
                  onPress={() => mp.openContractInspector(contract ?? "")}
                >
                  <Box />
                </IconButton>
                <IconButton
                  label="Show coverage"
                  size="xs"
                  tooltipSide="bottom"
                  isPressed={mp.showCoverage()}
                  onPress={() => mp.setShowCoverage(!mp.showCoverage())}
                >
                  <FileChartColumn />
                </IconButton>
              </Show>
            );
          },
        }}
        barEnd={
          <>
            <NetworkPicker
              {...mp.networkChoices()}
              onSelect={mp.selectNetworkTarget}
              onProbe={() => void mp.probeActiveRemote(mp.target())}
              onCustomIndexer={() => void mp.chooseCustomIndexer()}
              onBlockfrostKey={() => void mp.askBlockfrostKey()}
              onWarp={(secs) => void mp.warp(secs)}
              onReset={() => void mp.resetNetwork()}
            />
            <AccountPicker
              {...mp.accountChoices()}
              onChoose={mp.chooseAccountOption}
              onFund={(name) => void mp.fundAccount(name)}
              onSync={() => void mp.syncLiveWallet()}
              onDisconnect={mp.disconnectLiveWallet}
              onManage={() => playground.layout()?.showView("wallet")}
            />
          </>
        }
        statusStart={
          <>
            <StatusBarItem
              tone={networkTone(mp.networkChoices())}
              label={`${mp.target().label}: ${networkStatusText(mp.networkChoices())}. Choose another network.`}
              onPress={() => void mp.chooseNetwork()}
            >
              {mp.target().label}
            </StatusBarItem>
            <Show when={mp.target().kind === "remote" && mp.proofServerStatus()?.state === "offline"}>
              <StatusBarItem
                tone="danger"
                label={`The proof server at ${mp.proofServerUrl()} does not answer: ${
                  mp.proofServerStatus()?.error ?? "unreachable"
                }. Probe it again.`}
                onPress={() => void mp.probeActiveProofServer()}
              >
                Proof server offline
              </StatusBarItem>
            </Show>
          </>
        }
        statusEnd={
          <Show when={analysisStatus()}>
            {(status) => (
              <StatusBarItem label={status().label} onPress={() => mp.showAnalysis()}>
                <Shield aria-hidden="true" />
                {String(status().count)}
              </StatusBarItem>
            )}
          </Show>
        }
      />
    </>
  );
}

export function App() {
  return (
    <ArcProvider theme={THEME} density="compact">
      <Playground />
    </ArcProvider>
  );
}
