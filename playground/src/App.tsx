import { ArcProvider, Button, EmptyState, IconButton, ToolbarSeparator, defineSettings } from "@barqjs/arc";
import { defineMonacoLanguage } from "@barqjs/arc-monaco";
import { createPlayground, isTestFile } from "@barqjs/arc-playground";
import {
  type DocumentEditor,
  RunLog,
  StatusBarItem,
  type VirtualFsEntry,
  type WorkbenchPanel,
  type WorkbenchView,
  treeOfPaths,
} from "@barqjs/arc-workbench";
import { type Child, Show, untrack } from "@barqjs/core";
import { Box } from "@barqjs/lucide/icons/box";
import { FileCode } from "@barqjs/lucide/icons/file-code";
import { FileCog } from "@barqjs/lucide/icons/file-cog";
import { FileText } from "@barqjs/lucide/icons/file-text";
import { Flame } from "@barqjs/lucide/icons/flame";
import { FlaskConical } from "@barqjs/lucide/icons/flask-conical";
import { Folder } from "@barqjs/lucide/icons/folder";
import { FolderOpen } from "@barqjs/lucide/icons/folder-open";
import { Play } from "@barqjs/lucide/icons/play";
import { Rocket } from "@barqjs/lucide/icons/rocket";
import { RotateCw } from "@barqjs/lucide/icons/rotate-cw";
import { Wallet as WalletIcon } from "@barqjs/lucide/icons/wallet";
import { ConnectDialog } from "@moonproof/wallet-ui";
import * as monaco from "monaco-editor";

import { CONSOLE_STARTERS } from "./compact/console.ts";
import { type MoonproofDomain, PREVIEW_ORIGIN, moonproofDomain } from "./compact/domain.ts";
import { COMPACT } from "./compact/language.ts";
import type { DeployedSummary } from "./compact/protocol.ts";
import { SETTINGS, serverSettings } from "./compact/settings.ts";
import { playgroundTemplates } from "./compact/toolchain.ts";
import { TRANSACTION_KINDS } from "./compact/transactions.ts";
import {
  ROOT_URI,
  hasApp,
  isCompact,
  isContractTab,
  parseContractTab,
} from "./compact/workspace.ts";
import { EXAMPLES } from "./examples/index.ts";
import { TEST_STATE, moonproofPreviewAdapter } from "./preview/adapter.ts";
import { moonproofPackages } from "./preview/packages.ts";
import { THEME } from "./theme.ts";
import { AccountPicker } from "./views/AccountPicker.tsx";
import { AuditProfileView } from "./views/AuditProfileView.tsx";
import { httpImages } from "./linux/machine.ts";
import { linuxToolchain } from "./linux/toolchain.ts";
import { ContractPage } from "./views/ContractPage.tsx";
import { ContractsView } from "./views/ContractsView.tsx";
import { DeployView } from "./views/DeployView.tsx";
import { NetworkPicker, networkMeta, networkTone } from "./views/NetworkPicker.tsx";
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
  const playground = createPlayground({
    id: "moonproof-playground",
    root: ROOT_URI,
    language: {
      monaco,
      id: "compact",
      matches: isCompact,
      worker: () => new Worker(new URL("./worker/lsp.worker.ts", import.meta.url), { type: "module" }),
      serverName: "Compact language server",
      initializationOptions: { compact: serverSettings(untrack(settings.values)) },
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
          size="sm"
          tooltipSide="bottom"
          onPress={() => playground.repl()?.run(":reset")}
        >
          <RotateCw />
        </IconButton>
      ),
    },
    preview: {
      origin: PREVIEW_ORIGIN,
      // The preview's origin also runs the workspace's TypeScript tests, so a
      // project of contracts and tests starts it as a dApp does.
      present: (fs) => hasApp(fs.files()) || fs.files().some(isTestFile),
      adapter: moonproofPreviewAdapter(() => mp.previewHost),
      npm: async () => ({ packages: await moonproofPackages() }),
      testServices: { [TEST_STATE]: () => untrack(mp.previewHost.state) },
    },
    settings,
    onOpen: (project) => mp.opened(project),
  });
  mp = moonproofDomain(playground, settings, toolchain);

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
          networkLabel={mp.target().label}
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
      label: "Deploy & Network",
      icon: <Rocket />,
      keys: "mod+shift+d",
      content: () => (
        <DeployView
          target={mp.target()}
          remoteStatus={mp.remoteStatus()}
          liveWallet={mp.liveWallet()}
          walletBusy={mp.walletBusy()}
          proofServerMode={mp.proofServerMode()}
          proofServerUrl={mp.proofServerUrl()}
          proofServerStatus={mp.proofServerStatus()}
          compiled={mp.compiled()}
          deployed={mp.shownDeployed()}
          network={mp.networkInfo()}
          activeAccount={mp.activeAccount()}
          onChangeProofServerMode={mp.changeProofServerMode}
          onChangeProofServerUrl={mp.setProofServerUrl}
          onProbeProofServer={() => void mp.probeActiveProofServer()}
          blockfrostKey={mp.blockfrostKey}
          onBlockfrostKey={() => void mp.askBlockfrostKey()}
          onOpenWallet={() => mp.setWalletPickerOpen(true)}
          onQuickConnectGenesis={async () => {
            const genesis = mp.vault().find((p) => p.isGenesis) ?? mp.vault()[0];
            if (genesis) await mp.connectInAppWallet(genesis);
          }}
          onDeploy={(name, args, priv, wit) => mp.deployOn(name, args, priv, wit)}
          onJoinRemote={async (name, addr, priv, wit) => {
            const dep = await mp.joinRemoteContract(name, addr, priv, wit);
            mp.openContractInspector(dep.contractName, dep.address);
          }}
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
          onWarp={mp.warp}
          onMine={async (n) => {
            await mp.session.call("mineBlocks", [n]);
            await mp.syncSimulatorState();
          }}
          onSnapshot={mp.takeSnapshot}
          onRevertSnapshot={async (id) => {
            await mp.session.call("revertSnapshot", [id]);
            await mp.syncSimulatorState();
          }}
        />
      ),
    },
    // Not ⇧⌘W: browsers close the window on it.
    {
      id: "wallet",
      label: "Midnight Wallet",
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
          onConnectInAppWallet={(p) => mp.connectInAppWallet(p).then(() => {}, () => {})}
          onCreateInAppWallet={(n, k, s, a) => mp.createInAppWallet(n, k, s, a).then(() => {})}
          onDeleteInAppWallet={mp.deleteInAppWallet}
          onSyncLiveWallet={mp.syncLiveWallet}
          onSendLiveTransfer={mp.sendLiveTransfer}
          onConnectExtensionWallet={(k) => mp.connectExtensionWallet(k).then(() => {}, () => {})}
          onDisconnectLiveWallet={mp.disconnectLiveWallet}
        />
      ),
    },
  ];

  function panels(): WorkbenchPanel[] {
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
            detail={(t) => <TransactionDetail transaction={t} />}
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
        id: "audit",
        label: "Audit & Profile",
        content: () => (
          <AuditProfileView
            contractName={mp.focusedContract()}
            audit={mp.auditBundle()}
            profile={mp.profileReport()}
            coverage={mp.coverageSummary()}
            dynamicLeaks={mp.dynamicLeaks()}
            busy={mp.busy()}
            onRefresh={mp.showAnalysis}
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
        const analysed = () => mp.focusedContract() === targetName;
        return (
          <ContractPage
            contractName={targetName}
            surface={mp.compiled().find((c) => c.name === targetName)}
            deployed={mp.shownDeployed().find(matching)}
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
            analysis={{
              audit: analysed() ? mp.auditBundle() : undefined,
              profile: analysed() ? mp.profileReport() : undefined,
              coverage: analysed() ? mp.coverageSummary() : undefined,
              dynamicLeaks: analysed() ? mp.dynamicLeaks() : [],
              busy: mp.busy(),
              onRefresh: () => void mp.runAnalysisFor(targetName),
            }}
            onDeploy={async (name) => {
              await mp.deployOn(name);
            }}
            onCallCircuit={mp.callOn}
            runOf={(out) => mp.runOfOutcome.get(out)}
            onShowRun={mp.showRun}
            onReadPrivateState={(addr, acct) => mp.session.call("readPrivateState", [addr, acct])}
            onSavePrivateState={async (addr, acct, val) => {
              await mp.session.call("setPrivateState", [addr, acct, val]);
            }}
            onCodegen={(name, lang) => mp.session.call("codegen", [name, lang])}
          />
        );
      },
    },
  ];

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
        problems={mp.buildProblems()}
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
        editor={{
          annotations: (path) => mp.inlineAnnotations().get(path),
          actions: () => (
            <>
              <IconButton
                label="Inspect the contract"
                size="sm"
                tooltipSide="bottom"
                isDisabled={mp.compiled().length === 0}
                onPress={mp.inspectCurrent}
              >
                <Play />
              </IconButton>
              <IconButton
                label="Audit and ZKIR profile"
                size="sm"
                tooltipSide="bottom"
                isDisabled={mp.compiled().length === 0}
                onPress={mp.showAnalysis}
              >
                <Flame />
              </IconButton>
            </>
          ),
        }}
        barEnd={
          <>
            <Button size="sm" variant="default" isDisabled={mp.busy()} onPress={mp.deployFocused}>
              <Rocket aria-hidden="true" />
              Deploy
            </Button>
            <ToolbarSeparator />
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
              label={`Network ${mp.target().label}, ${networkMeta(mp.networkChoices())}: choose another`}
              onPress={() => void mp.chooseNetwork()}
            >
              {mp.target().label} · {networkMeta(mp.networkChoices())}
            </StatusBarItem>
            <Show when={mp.profileReport()}>
              {(p) => (
                <StatusBarItem onPress={() => playground.layout()?.showPanel("audit")}>
                  ZKIR max k={p().maxK} · {p().totalRows.toLocaleString()} rows
                </StatusBarItem>
              )}
            </Show>
            <Show when={mp.auditBundle()}>
              {(a) => (
                <StatusBarItem onPress={() => playground.layout()?.showPanel("audit")}>
                  Privacy:{" "}
                  {a().report.findings.length === 0
                    ? "MP001–MP005 PASS"
                    : `${a().report.findings.length} finding(s)`}
                </StatusBarItem>
              )}
            </Show>
          </>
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
