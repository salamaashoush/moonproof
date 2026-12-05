import {
  ActionMenu,
  Button,
  CopyButton,
  type DescriptionItem,
  DescriptionList,
  HashDisplay,
  IconButton,
  Inline,
  InlineAlert,
  type InvokeArguments,
  InvokeForm,
  type InvokeMode,
  type InvokeOutcome,
  type SchemaValue,
  Stack,
  Text,
  ValueInspector,
  toast,
} from "@barqjs/arc";
import { MonacoEditor } from "@barqjs/arc-monaco";
import { place, type } from "@barqjs/arc/style";
import { CodeText, Pane, type SymbolMember, SymbolPage, type SymbolSection } from "@barqjs/arc-workbench";
import { For, Show, createEffect, createMemo, createSignal } from "@barqjs/core";
import { Box } from "@barqjs/lucide/icons/box";
import { Copy } from "@barqjs/lucide/icons/copy";
import { Download } from "@barqjs/lucide/icons/download";
import { FileCode } from "@barqjs/lucide/icons/file-code";
import { Shield } from "@barqjs/lucide/icons/shield";
import { FlaskConical } from "@barqjs/lucide/icons/flask-conical";
import { Play } from "@barqjs/lucide/icons/play";
import { RefreshCw } from "@barqjs/lucide/icons/refresh-cw";
import { downloadFile } from "@barqjs/arc-playground/projects";
import { Rocket } from "@barqjs/lucide/icons/rocket";
import { Save } from "@barqjs/lucide/icons/save";
import { NativeSelect, NativeSelectOption } from "@barqjs/ui/native-select";

import {
  type ContractAnalysis,
  circuitFindings,
  countsText,
  largestCircuit,
  plural,
} from "../compact/analysis.ts";
import { accountSources, circuitSignature, engineArguments, writtenValue } from "../compact/calls.ts";
import {
  CODEGEN_LANGUAGES,
  type CallOutcome,
  type CircuitSpec,
  type CodegenLangId,
  type ContractSurface,
  type DeployedSummary,
  type DevAccount,
  type GeneratedBinding,
} from "../compact/protocol.ts";
import type { Transaction } from "../compact/transactions.ts";
import { inspectCompact, returnsNothing } from "../compact/values.ts";
import { CallExtras, defaultAnswers } from "./CallExtras.tsx";

export interface ContractPageProps {
  readonly contractName: string;
  readonly surface: ContractSurface | undefined;
  readonly deployed: DeployedSummary | undefined;
  /** Its privacy audit, circuit sizes and coverage, once built. */
  readonly analysis: ContractAnalysis | undefined;
  /** Its last runs, newest first. */
  readonly runs: readonly Transaction[];
  /** Its Compact source, and where the workspace keeps it. */
  readonly source: string | undefined;
  readonly sourcePath: string | undefined;
  /** The simulator's accounts, whose keys fill a key parameter. */
  readonly accounts: readonly DevAccount[];
  /** Who signs: a simulator account, or the connected wallet. */
  readonly signer: string;
  readonly isRemote: boolean;
  readonly hasLiveWallet: boolean;
  readonly networkLabel: string;
  readonly revision: number;
  readonly section: string | undefined;
  readonly onSectionChange: (section: string) => void;
  readonly member: string | undefined;
  readonly onMemberChange: (member: string) => void;
  readonly onDeploy: (contractName: string) => Promise<void>;
  readonly onShowAnalysis: () => void;
  readonly onOpenReport: () => void;
  readonly onOpenSource: (path: string) => void;
  readonly onCallCircuit: (
    address: string,
    circuitName: string,
    args: readonly unknown[],
    options: { witnesses?: Record<string, unknown>; simulate: boolean },
  ) => Promise<CallOutcome>;
  /** The run log entry a call made. */
  readonly runOf: (outcome: CallOutcome) => string | undefined;
  readonly onShowRun: (entry: string) => void;
  readonly onReadPrivateState: (address: string, account: string) => Promise<unknown>;
  readonly onSavePrivateState: (address: string, account: string, value: unknown) => Promise<void>;
  readonly onCodegen: (contractName: string, lang: CodegenLangId) => Promise<GeneratedBinding>;
}

/** "1 high, 1 low finding; largest circuit k=7". */
function analysisSummary(analysis: ContractAnalysis): string {
  const largest = largestCircuit(analysis.profile);
  return `${countsText(analysis.audit)}${largest === undefined ? "" : `; largest circuit k=${String(largest.k)}`}`;
}

function circuitHead(circuit: CircuitSpec): string {
  return `(${circuit.arguments.map((a) => `${a.name}: ${a.typeLabel}`).join(", ")}): ${circuit.returnType}`;
}

/**
 * A compiled contract on `SymbolPage` in its details form: its facts with
 * its analysis and last runs beside them, its source, a call form for each
 * exported circuit, its ledger, the signer's private state and the typed SDK.
 */
export function ContractPage(props: ContractPageProps) {
  const [lastOutcome, setLastOutcome] = createSignal<CallOutcome | undefined>();
  const exported = () => (props.surface?.circuits ?? []).filter((c) => c.exported);

  const facts = createMemo((): DescriptionItem[] => {
    const surface = props.surface;
    if (surface === undefined) return [];
    const deployed = props.deployed;
    return [
      { id: "network", term: "Network", details: props.networkLabel },
      ...(deployed === undefined
        ? [{ id: "address", term: "Address", details: "Not deployed" }]
        : [
            {
              id: "address",
              term: "Address",
              details: <HashDisplay value={deployed.address} chars={12} />,
            },
            { id: "deployer", term: "Deployed by", details: deployed.deployer },
            ...(props.isRemote
              ? []
              : [{ id: "block", term: "Deployed in block", details: String(deployed.deployedAtBlock) }]),
            { id: "calls", term: "Calls", details: String(deployed.callCount) },
          ]),
      { id: "language", term: "Language", details: `Compact ${surface.languageVersion}` },
      { id: "compiler", term: "Compiler", details: surface.compilerVersion },
      { id: "runtime", term: "Runtime", details: surface.runtimeVersion },
      {
        id: "shape",
        term: "Surface",
        details: [
          plural(exported().length, "circuit"),
          plural(surface.ledger.length, "ledger field"),
          plural(surface.witnesses.length, "witness", "witnesses"),
        ].join(", "),
      },
      ...(props.analysis === undefined
        ? []
        : [
            {
              id: "analysis",
              term: "Analysis",
              details: analysisSummary(props.analysis),
              action: (
                <Button size="xs" variant="ghost" onPress={props.onShowAnalysis}>
                  Show
                </Button>
              ),
            },
          ]),
    ];
  });

  const modes = (): InvokeMode[] =>
    props.isRemote
      ? [{ id: "call", label: "Prove and submit", icon: <Play />, tone: "primary" }]
      : [
          { id: "call", label: `Call as ${props.signer}`, icon: <Play />, tone: "primary" },
          { id: "simulate", label: "Simulate", icon: <FlaskConical /> },
        ];

  function outcomeOf(out: CallOutcome): InvokeOutcome {
    const entry = props.runOf(out);
    const where = props.isRemote ? `on ${props.networkLabel}` : `in block ${String(out.blockHeight)}`;
    return {
      ok: out.ok,
      title: out.ok ? `${out.simulated ? "Simulated" : "Succeeded"} ${where}` : `Failed ${where}`,
      ...(out.ok && !returnsNothing(out.result) ? { value: inspectCompact(out.result ?? null) } : {}),
      ...(out.error === undefined ? {} : { error: out.error }),
      cost: [
        ...(out.circuitProfile === undefined ? [] : [`${out.circuitProfile.rows.toLocaleString()} rows`]),
        `${String(out.durationMs)} ms`,
      ].join(" · "),
      ...(entry === undefined ? {} : { entry }),
      detail: (
        <>
          <Show when={out.dynamicLeaks.length > 0}>
            <Stack gap={1}>
              <span class={type.overline}>Findings</span>
              <For each={out.dynamicLeaks}>
                {(leak) => (
                  <Text size="sm">
                    <CodeText text={leak.message} />
                  </Text>
                )}
              </For>
              <Inline>
                <Button size="xs" variant="ghost" onPress={props.onShowAnalysis}>
                  Show in Analysis
                </Button>
              </Inline>
            </Stack>
          </Show>
          <Show when={out.ok && Object.keys(out.ledgerAfter).length > 0}>
            <ValueInspector
              aria-label="Ledger"
              name="ledger"
              value={inspectCompact(out.ledgerAfter)}
              compare={inspectCompact(out.ledgerBefore)}
            />
          </Show>
        </>
      ),
    };
  }

  function callForm(circuit: CircuitSpec) {
    const [answers, setAnswers] = createSignal<Record<string, SchemaValue>>(
      defaultAnswers(props.surface?.witnesses ?? []),
    );
    async function invoke(mode: string, args: InvokeArguments): Promise<InvokeOutcome> {
      const deployed = props.deployed;
      if (deployed === undefined) {
        return { ok: false, error: `Deploy ${props.contractName} to call its circuits.` };
      }
      if (props.isRemote && !props.hasLiveWallet) {
        return { ok: false, error: `Connect a wallet to call circuits on ${props.networkLabel}.` };
      }
      const out = await props.onCallCircuit(
        deployed.address,
        circuit.name,
        engineArguments(circuit.arguments, args),
        {
          ...(Object.keys(answers()).length === 0 ? {} : { witnesses: answers() }),
          simulate: mode === "simulate",
        },
      );
      setLastOutcome(out);
      return outcomeOf(out);
    }
    return (
      <Stack gap={0}>
        <Show when={props.deployed === undefined}>
          <div class={place.padded}>
            <InlineAlert tone="info" title="Not deployed" actions={deployButton()}>
              {`Deploy ${props.contractName} to call its circuits.`}
            </InlineAlert>
          </div>
        </Show>
        <InvokeForm
          signature={circuitSignature(props.contractName, circuit)}
          modes={modes()}
          invoke={invoke}
          sources={(param) => accountSources(param, props.accounts)}
          raw={{ label: "JSON" }}
          history={`moonproof-playground:${props.contractName}`}
          onShowEntry={props.onShowRun}
          extras={
            <CallExtras
              witnesses={props.surface?.witnesses ?? []}
              answers={answers()}
              onAnswer={(name, value) => setAnswers({ ...answers(), [name]: value })}
            />
          }
        />
      </Stack>
    );
  }

  function ledgerValue(name: string) {
    return (
      <Show
        when={props.deployed}
        fallback={
          <Text size="xs" color="muted" class={place.padded}>
            Deploy the contract to read its ledger.
          </Text>
        }
      >
        {(deployed) => (
          <ValueInspector
            aria-label={name}
            name={name}
            class={place.padded}
            value={inspectCompact(deployed().ledger[name] ?? null)}
            compare={
              lastOutcome()?.ledgerBefore === undefined
                ? undefined
                : inspectCompact(lastOutcome()?.ledgerBefore[name] ?? null)
            }
          />
        )}
      </Show>
    );
  }

  function deployButton() {
    return (
      <Show when={props.deployed === undefined && (!props.isRemote || props.hasLiveWallet)}>
        <Button size="xs" onPress={() => void props.onDeploy(props.contractName)}>
          <Rocket aria-hidden="true" />
          {props.isRemote ? `Deploy to ${props.networkLabel}` : "Deploy"}
        </Button>
      </Show>
    );
  }

  /** "k=7, 2 findings". */
  function circuitDescription(name: string): string | undefined {
    const analysis = props.analysis;
    if (analysis === undefined) return undefined;
    const profile = analysis.profile.circuits.find((one) => one.circuit === name);
    const findings = circuitFindings(analysis.audit, name);
    const parts = [
      ...(profile === undefined ? [] : [`k=${String(profile.k)}`]),
      ...(findings === 0 ? [] : [plural(findings, "finding")]),
    ];
    return parts.length === 0 ? undefined : parts.join(", ");
  }

  const sections = createMemo((): SymbolSection[] => [
    {
      id: "code",
      label: "Code",
      content: () => (
        <Show
          when={props.source}
          fallback={
            <Text size="sm" color="muted" class={place.padded}>
              The workspace has no source for this contract.
            </Text>
          }
        >
          {(text) => (
            <MonacoEditor
              label={`${props.contractName} source`}
              language="compact"
              value={text()}
              readOnly
              class={place.fill}
              flush
              lineNumbers
              folding
              minHeight="100%"
              maxHeight="100%"
            />
          )}
        </Show>
      ),
    },
    {
      id: "circuits",
      label: "Circuits",
      members: exported().map(
        (circuit): SymbolMember => ({
          id: circuit.name,
          name: circuit.name,
          signature: circuitHead(circuit),
          ...(circuitDescription(circuit.name) === undefined ? {} : { description: circuitDescription(circuit.name) }),
          body: () => callForm(circuit),
        }),
      ),
    },
    {
      id: "ledger",
      label: "Ledger",
      members: (props.surface?.ledger ?? []).map(
        (field): SymbolMember => ({
          id: field.name,
          name: field.name,
          signature: field.typeLabel,
          detail: `slot ${String(field.index)}`,
          description: field.kind,
          body: () => ledgerValue(field.name),
        }),
      ),
    },
    {
      id: "private",
      label: "Private state",
      content: () => (
        <PrivateState
          deployed={props.deployed}
          account={props.signer}
          revision={props.revision}
          onRead={props.onReadPrivateState}
          onSave={props.onSavePrivateState}
        />
      ),
    },
    {
      id: "sdk",
      label: "SDK",
      content: () => <TypedSdk contractName={props.contractName} onCodegen={props.onCodegen} />,
    },
  ]);

  function aside(section: string) {
    if (section !== "overview") return undefined;
    return (
      <Stack gap={4}>
        <Show when={props.analysis}>
          {(analysis) => (
            <Stack gap={1}>
              <span class={type.overline}>Analysis</span>
              <Text size="sm">{analysisSummary(analysis())}</Text>
              <Inline gap={1}>
                <Button size="xs" variant="ghost" onPress={props.onShowAnalysis}>
                  Show
                </Button>
                <Button size="xs" variant="ghost" onPress={props.onOpenReport}>
                  Open report
                </Button>
              </Inline>
            </Stack>
          )}
        </Show>
        <Show when={props.runs.length > 0}>
          <Stack gap={1}>
            <span class={type.overline}>Recent runs</span>
            <DescriptionList
              layout="inline"
              density="compact"
              divided={false}
              items={props.runs.map((run) => ({
                id: run.id,
                term: run.status === "passed" ? "Succeeded" : "Failed",
                details: run.title,
                action: (
                  <Button size="xs" variant="ghost" onPress={() => props.onShowRun(run.id)}>
                    Show
                  </Button>
                ),
              }))}
            />
          </Stack>
        </Show>
      </Stack>
    );
  }

  return (
    <SymbolPage
      title={props.contractName}
      icon={<Box />}
      meta={[
        props.surface === undefined ? "Contract" : `Compact ${props.surface.languageVersion}`,
        props.deployed === undefined ? "Not deployed" : props.networkLabel,
        ...(props.deployed === undefined
          ? []
          : [
              <HashDisplay value={`0x${props.deployed.address}`} copyLabel="Copy the contract's address" />,
              plural(props.deployed.callCount, "call"),
            ]),
      ]}
      actions={
        <>
          {deployButton()}
          <ActionMenu
            size="xs"
            actions={[
              ...(props.deployed === undefined
                ? []
                : [
                    {
                      id: "copy",
                      label: "Copy address",
                      icon: <Copy />,
                      onAction: () => navigator.clipboard.writeText(props.deployed?.address ?? ""),
                    },
                  ]),
              ...(props.sourcePath === undefined
                ? []
                : [
                    {
                      id: "source",
                      label: "Open source",
                      icon: <FileCode />,
                      onAction: () => props.onOpenSource(props.sourcePath ?? ""),
                    },
                  ]),
              { id: "report", label: "Open analysis report", icon: <Shield />, onAction: props.onOpenReport },
            ]}
          />
        </>
      }
      facts={facts()}
      aside={aside}
      sections={sections()}
      section={props.section}
      onSectionChange={props.onSectionChange}
      member={props.member}
      onMemberChange={props.onMemberChange}
      storageKey="moonproof-playground-contract"
      empty={
        props.surface === undefined
          ? {
              heading: "Not compiled",
              description: `${props.contractName} has no compiled artifact in this workspace.`,
            }
          : undefined
      }
    />
  );
}

interface PrivateStateProps {
  readonly deployed: DeployedSummary | undefined;
  readonly account: string;
  readonly revision: number;
  readonly onRead: (address: string, account: string) => Promise<unknown>;
  readonly onSave: (address: string, account: string, value: unknown) => Promise<void>;
}

/** The signer's private state of the contract, kept on this device and handed to its witnesses. */
function PrivateState(props: PrivateStateProps) {
  const [text, setText] = createSignal("null");
  const read = (deployed: DeployedSummary) =>
    void props.onRead(deployed.address, props.account).then((value) => {
      setText(JSON.stringify(value ?? null, null, 2));
    });
  createEffect(
    () => [props.deployed, props.account, props.revision] as const,
    ([deployed]) => {
      if (deployed !== undefined) read(deployed);
    },
  );
  return (
    <Pane
      title={`Private state of ${props.account}`}
      actions={
        <Show when={props.deployed}>
          {(deployed) => (
            <>
              <IconButton label="Read it again" size="sm" onPress={() => read(deployed())}>
                <RefreshCw />
              </IconButton>
              <IconButton
                label="Save the private state"
                size="sm"
                onPress={() => {
                  const value = text().trim() === "" ? null : writtenValue(text());
                  void props
                    .onSave(deployed().address, props.account, value)
                    .then(() => toast.success(`Saved the private state of ${props.account}`))
                    .catch((error: unknown) => toast.error(String(error)));
                }}
              >
                <Save />
              </IconButton>
            </>
          )}
        </Show>
      }
    >
      <Show
        when={props.deployed !== undefined}
        fallback={
          <Text size="xs" color="muted" class={place.padded}>
            Deploy the contract to keep a private state for it.
          </Text>
        }
      >
        <MonacoEditor
          label="Private state"
          language="json"
          value={text()}
          onChange={setText}
          class={place.fill}
          flush
          lineNumbers
          minHeight="100%"
          maxHeight="100%"
        />
      </Show>
    </Pane>
  );
}

interface TypedSdkProps {
  readonly contractName: string;
  readonly onCodegen: (contractName: string, lang: CodegenLangId) => Promise<GeneratedBinding>;
}

/** The contract's typed SDK in one of the codegen's languages. */
function TypedSdk(props: TypedSdkProps) {
  const [lang, setLang] = createSignal<CodegenLangId>("typescript");
  const [generated, setGenerated] = createSignal<GeneratedBinding | undefined>();
  const [failure, setFailure] = createSignal<string | undefined>();
  createEffect(
    () => [lang(), props.contractName] as const,
    ([language, name]) => {
      setFailure(undefined);
      void props
        .onCodegen(name, language)
        .then(setGenerated)
        .catch((error: unknown) => setFailure(error instanceof Error ? error.message : String(error)));
    },
  );
  return (
    <Pane
      title={generated()?.filename ?? "Typed SDK"}
      actions={
        <>
          <NativeSelect
            aria-label="Language"
            size="sm"
            value={lang()}
            onChange={(event: Event) =>
              setLang((event.currentTarget as HTMLSelectElement).value as CodegenLangId)
            }
          >
            <For each={CODEGEN_LANGUAGES}>
              {(item) => <NativeSelectOption value={item.id}>{item.label}</NativeSelectOption>}
            </For>
          </NativeSelect>
          <Show when={generated()}>
            {(gen) => (
              <>
                <CopyButton value={gen().source} label={`Copy ${gen().filename}`} size="icon-sm" variant="ghost" />
                <IconButton
                  label={`Download ${gen().filename}`}
                  size="sm"
                  onPress={() =>
                    downloadFile(new Blob([gen().source], { type: "text/plain" }), gen().filename)
                  }
                >
                  <Download />
                </IconButton>
              </>
            )}
          </Show>
        </>
      }
    >
      <Show when={failure()}>
        {(message) => (
          <div class={place.padded}>
            <InlineAlert tone="danger" title="The SDK could not be generated">
              {message()}
            </InlineAlert>
          </div>
        )}
      </Show>
      <Show when={generated()}>
        {(gen) => (
          <MonacoEditor
            label={gen().filename}
            language={gen().monacoLanguage}
            // One model per contract's file, updated in place when it is
            // generated again rather than replaced under the checker.
            uri={`moonproof-sdk:///${props.contractName}/${gen().filename}`}
            value={gen().source}
            readOnly
            class={place.fill}
            flush
            lineNumbers
            folding
            minHeight="100%"
            maxHeight="100%"
          />
        )}
      </Show>
    </Pane>
  );
}
