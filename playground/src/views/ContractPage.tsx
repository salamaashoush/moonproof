import { Badge, Button, EmptyState, InlineAlert, Input, ResponsiveTabs, Text, toast } from "@barqjs/arc";
import { MonacoEditor } from "@barqjs/arc-monaco";
import { place } from "@barqjs/arc/style";
import { For, Show, createEffect, createSignal } from "@barqjs/core";
import { Activity } from "@barqjs/lucide/icons/activity";
import { Code2 } from "@barqjs/lucide/icons/code-2";
import { Copy } from "@barqjs/lucide/icons/copy";
import { Download } from "@barqjs/lucide/icons/download";
import { Play } from "@barqjs/lucide/icons/play";
import { RefreshCw } from "@barqjs/lucide/icons/refresh-cw";
import { Rocket } from "@barqjs/lucide/icons/rocket";
import { ShieldAlert } from "@barqjs/lucide/icons/shield-alert";

import {
  CODEGEN_LANGUAGES,
  type AuditResultBundle,
  type CallOutcome,
  type CodegenLangId,
  type ContractProfileReport,
  type ContractSurface,
  type CoverageSummary,
  type DeployedSummary,
  type GeneratedBinding,
} from "../compact/protocol.ts";
import { downloadBlob } from "../compact/projects.ts";
import { AuditProfileView } from "./AuditProfileView.tsx";
import { shell } from "../shell.ts";

export interface ContractPageProps {
  readonly contractName: string;
  readonly surface: ContractSurface | undefined;
  readonly deployed: DeployedSummary | undefined;
  readonly activeAccount: string;
  readonly isRemote?: boolean;
  readonly hasLiveWallet?: boolean;
  readonly networkLabel?: string;
  readonly revision: number;
  readonly onDeploy: (contractName: string) => Promise<void>;
  readonly onCallCircuit: (
    address: string,
    circuitName: string,
    args: readonly unknown[],
    options: { witnesses?: Record<string, unknown>; privateState?: unknown; simulate: boolean },
  ) => Promise<CallOutcome>;
  readonly onReadPrivateState: (address: string, account: string) => Promise<unknown>;
  readonly onSavePrivateState: (address: string, account: string, value: unknown) => Promise<void>;
  readonly onCodegen: (contractName: string, lang: CodegenLangId) => Promise<GeneratedBinding>;
  readonly onAudit: (contractName: string) => Promise<AuditResultBundle>;
  readonly onProfile: (contractName: string) => Promise<ContractProfileReport>;
  readonly onCoverage: (address: string) => Promise<CoverageSummary>;
  readonly onOpenTrace: (outcome: CallOutcome) => void;
}

export function ContractPage(props: ContractPageProps) {
  const [tab, setTab] = createSignal<string>("circuits");
  const [selectedCircuit, setSelectedCircuit] = createSignal<string>("");
  const [argInputs, setArgInputs] = createSignal<Record<string, string>>({});
  const [witnessInput, setWitnessInput] = createSignal("{}");
  const [lastOutcome, setLastOutcome] = createSignal<CallOutcome | undefined>();
  const [busy, setBusy] = createSignal(false);

  // Private state tab
  const [privText, setPrivText] = createSignal("null");

  // 9-language SDK codegen tab
  const [lang, setLang] = createSignal<CodegenLangId>("typescript");
  const [generated, setGenerated] = createSignal<GeneratedBinding | undefined>();
  const [codegenErr, setCodegenErr] = createSignal<string | undefined>();

  // Contract-scoped Audit & Profile tab
  const [audit, setAudit] = createSignal<AuditResultBundle | undefined>();
  const [profile, setProfile] = createSignal<ContractProfileReport | undefined>();
  const [coverage, setCoverage] = createSignal<CoverageSummary | undefined>();

  const exportedCircuits = () =>
    (props.surface?.circuits ?? []).filter((c) => c.exported);

  createEffect(exportedCircuits, (circuits) => {
    if (circuits.length > 0 && !circuits.some((c) => c.name === selectedCircuit())) {
      setSelectedCircuit(circuits[0]!.name);
    }
  });

  const activeCircuitSpec = () =>
    exportedCircuits().find((c) => c.name === selectedCircuit());

  createEffect(activeCircuitSpec, (spec) => {
    if (!spec) return;
    const defaults: Record<string, string> = {};
    for (const p of spec.arguments) {
      defaults[p.name] =
        typeof p.defaultValue === "string"
          ? p.defaultValue
          : JSON.stringify(p.defaultValue ?? 0);
    }
    setArgInputs(defaults);
  });

  createEffect(
    () => props.surface,
    (s) => {
      if (!s) return;
      if (s.witnesses.length > 0) {
        const m: Record<string, unknown> = {};
        for (const w of s.witnesses) m[w.name] = w.defaultReturn;
        setWitnessInput(JSON.stringify(m, null, 2));
      } else {
        setWitnessInput("{}");
      }
    },
  );

  const refreshAnalysis = async () => {
    setBusy(true);
    try {
      const [a, p] = await Promise.all([
        props.onAudit(props.contractName),
        props.onProfile(props.contractName),
      ]);
      setAudit(a);
      setProfile(p);
      if (props.deployed) {
        setCoverage(await props.onCoverage(props.deployed.address));
      }
    } finally {
      setBusy(false);
    }
  };

  createEffect(
    () => [props.contractName, props.revision, tab()] as const,
    ([, , t]) => {
      if (t === "audit") {
        void refreshAnalysis();
      }
    },
  );

  createEffect(
    () => [lang(), props.contractName, tab()] as const,
    ([l, name, t]) => {
      if (t !== "codegen") return;
      setCodegenErr(undefined);
      void props
        .onCodegen(name, l)
        .then((res) => setGenerated(res))
        .catch((err) => setCodegenErr(err instanceof Error ? err.message : String(err)));
    },
  );

  createEffect(
    () => [props.deployed, props.activeAccount, props.revision, tab()] as const,
    ([d, acct, , t]) => {
      if (!d || t !== "private") return;
      void props.onReadPrivateState(d.address, acct).then((v) => {
        setPrivText(JSON.stringify(v ?? null, null, 2));
      });
    },
  );

  const parseArg = (raw: string, schemaType?: unknown): unknown => {
    const trimmed = raw.trim();
    if (schemaType === "boolean") return trimmed === "true";
    if (schemaType === "integer") {
      const n = Number(trimmed);
      return Number.isFinite(n) ? n : trimmed;
    }
    try {
      return JSON.parse(trimmed);
    } catch {
      return trimmed;
    }
  };

  const invoke = async (simulate: boolean) => {
    const d = props.deployed;
    const spec = activeCircuitSpec();
    if (!d || !spec) {
      toast.error("Deploy this contract first to call its circuits");
      return;
    }
    let witnesses: Record<string, unknown> | undefined;
    try {
      const parsed = JSON.parse(witnessInput() || "{}") as Record<string, unknown>;
      if (Object.keys(parsed).length > 0) witnesses = parsed;
    } catch {
      toast.error("Invalid JSON in Witness Overrides");
      return;
    }
    const args = spec.arguments.map((p) => parseArg(argInputs()[p.name] ?? "", p.schema.type));
    setBusy(true);
    try {
      const out = await props.onCallCircuit(d.address, spec.name, args, {
        witnesses,
        simulate,
      });
      setLastOutcome(out);
    } finally {
      setBusy(false);
    }
  };

  return (
    <div style="display:flex;flex-direction:column;height:100%;min-height:0;">
      <div class={shell.contractTabHeader}>
        <div class={shell.rowBetween}>
          <div class={shell.rowWrap}>
            <strong style="font-size:14px;">{props.contractName}</strong>
            <Show when={props.surface}>
              {(s) => <Badge variant="secondary">Compact {s().languageVersion}</Badge>}
            </Show>
            <Show
              when={props.deployed}
              fallback={<Badge variant="outline">Compiled · Not Deployed</Badge>}
            >
              {(d) => (
                <>
                  <Badge variant="default">
                    0x{d().address.slice(0, 10)}…{d().address.slice(-6)}
                  </Badge>
                  <span style="font-size:11px;color:var(--muted-foreground);font-family:var(--font-mono);">
                    {d().callCount} call(s)
                    {props.isRemote
                      ? ` · ${props.networkLabel ?? "Remote"}`
                      : ` · deployed #${d().deployedAtBlock}`}
                  </span>
                </>
              )}
            </Show>
          </div>
          <Show when={!props.deployed && (!props.isRemote || props.hasLiveWallet)}>
            <Button size="sm" disabled={busy()} onPress={() => void props.onDeploy(props.contractName)}>
              <Rocket size={12} />{" "}
              {props.isRemote ? `Deploy to ${props.networkLabel ?? "Network"}` : "Deploy Now"}
            </Button>
          </Show>
        </div>
      </div>

      <ResponsiveTabs
        aria-label="Contract sections"
        fill
        selectedKey={tab()}
        onSelectionChange={(k) => setTab(String(k))}
        items={[
          { id: "circuits", label: `Circuits (${exportedCircuits().length})` },
          { id: "ledger", label: `Ledger ADTs (${props.surface?.ledger.length ?? 0})` },
          { id: "private", label: "Private State" },
          { id: "codegen", label: "9-Lang SDK" },
          { id: "audit", label: "Audit & Profile" },
        ]}
      >
        {(activeTabObj) => {
          const activeTab = activeTabObj.id;
          if (activeTab === "circuits") {
            return (
              <div style="display:grid;grid-template-columns:220px 1fr;height:100%;min-height:0;">
                <div style="border-right:1px solid var(--border);overflow-y:auto;padding:8px;display:flex;flex-direction:column;gap:4px;">
                  <span class={shell.sectionHeading} style="padding:4px 6px;">
                    Exported Circuits
                  </span>
                  <For each={exportedCircuits()}>
                    {(c) => (
                      <button
                        type="button"
                        class={`${shell.optionRow} ${
                          selectedCircuit() === c.name ? shell.optionRowActive : ""
                        }`}
                        onClick={() => setSelectedCircuit(c.name)}
                      >
                        <div class={shell.optionText}>
                          <span class={shell.optionTitle}>{c.name}()</span>
                          <span class={shell.optionDesc}>
                            {c.arguments.length} arg(s) → {c.returnType}
                          </span>
                        </div>
                      </button>
                    )}
                  </For>
                </div>

                <div class={shell.scroll} style="padding:14px;display:flex;flex-direction:column;gap:12px;">
                  <Show
                    when={activeCircuitSpec()}
                    fallback={
                      <EmptyState
                        placement="section"
                        icon={<Play />}
                        heading="Select a circuit"
                        description="Choose an exported Compact circuit on the left to simulate or invoke it."
                      />
                    }
                  >
                    {(spec) => (
                      <>
                        <Show when={props.isRemote}>
                          <InlineAlert
                            tone={props.hasLiveWallet && props.deployed ? "success" : "info"}
                            title={
                              props.hasLiveWallet && props.deployed
                                ? `Live on ${props.networkLabel ?? "Remote Network"} (@moonproof/node)`
                                : `Connected to ${props.networkLabel ?? "Remote Network"}`
                            }
                          >
                            {props.hasLiveWallet && props.deployed
                              ? `Calling ${spec().name}() proves via the Proof Server, balances DUST via ${props.activeAccount}, submits to the Midnight node, and waits for Indexer confirmation.`
                              : `Connect your In-App Moonproof Wallet or browser extension and deploy/join this contract to invoke real on-chain circuits on ${props.networkLabel ?? "this network"}.`}
                          </InlineAlert>
                        </Show>
                        <div class={shell.rowBetween}>
                          <div>
                            <strong style="font-family:var(--font-mono);font-size:13px;">
                              circuit {spec().name}(
                              {spec()
                                .arguments.map((a) => `${a.name}: ${a.typeLabel}`)
                                .join(", ")}
                              ): {spec().returnType}
                            </strong>
                          </div>
                          <div class={shell.rowWrap}>
                            <Show when={!props.isRemote}>
                              <Button
                                size="sm"
                                variant="outline"
                                disabled={busy() || !props.deployed}
                                onPress={() => void invoke(true)}
                              >
                                Simulate
                              </Button>
                            </Show>
                            <Button
                              size="sm"
                              disabled={
                                busy() ||
                                !props.deployed ||
                                Boolean(props.isRemote && !props.hasLiveWallet)
                              }
                              onPress={() => void invoke(false)}
                              data-testid={`call-circuit-${spec().name}`}
                            >
                              <Play size={12} />{" "}
                              {busy()
                                ? props.isRemote
                                  ? "Proving & Submitting…"
                                  : "Calling…"
                                : `Call as ${props.activeAccount}`}
                            </Button>
                          </div>
                        </div>

                        <Show when={spec().arguments.length > 0}>
                          <div style="display:flex;flex-direction:column;gap:8px;">
                            <span class={shell.sectionHeading}>Arguments</span>
                            <For each={spec().arguments}>
                              {(p) => (
                                <div style="display:flex;flex-direction:column;gap:3px;">
                                  <label style="font-size:11px;font-family:var(--font-mono);color:var(--muted-foreground);">
                                    {p.name}: {p.typeLabel}
                                  </label>
                                  <Input
                                    size="sm"
                                    value={argInputs()[p.name] ?? ""}
                                    onInput={(e) => {
                                      const v = (e.currentTarget as HTMLInputElement).value;
                                      setArgInputs((prev) => ({ ...prev, [p.name]: v }));
                                    }}
                                  />
                                </div>
                              )}
                            </For>
                          </div>
                        </Show>

                        <Show when={(props.surface?.witnesses.length ?? 0) > 0}>
                          <div style="display:flex;flex-direction:column;gap:4px;">
                            <span class={shell.sectionHeading}>Witness Overrides (JSON)</span>
                            <textarea
                              class={shell.codeTextarea}
                              style="min-height:4rem;"
                              value={witnessInput()}
                              onInput={(e) => setWitnessInput(e.currentTarget.value)}
                            />
                          </div>
                        </Show>

                        <Show when={lastOutcome()}>
                          {(out) => (
                            <div class={shell.card}>
                              <div class={shell.rowBetween}>
                                <div class={shell.rowWrap}>
                                  <Badge variant={out().ok ? "secondary" : "destructive"}>
                                    {out().ok
                                      ? out().simulated
                                        ? "SIMULATED OK"
                                        : "EXECUTED OK"
                                      : "REVERTED"}
                                  </Badge>
                                  <span style="font-size:12px;font-family:var(--font-mono);">
                                    {out().circuit}() · block #{out().blockHeight}
                                  </span>
                                  <Show when={out().circuitProfile}>
                                    {(p) => (
                                      <Badge variant="outline">
                                        k={p().k} · {p().rows} rows ({p().utilizationPct.toFixed(1)}%)
                                      </Badge>
                                    )}
                                  </Show>
                                </div>
                                <Button
                                  size="sm"
                                  variant="ghost"
                                  onPress={() => props.onOpenTrace(out())}
                                >
                                  <Activity size={12} /> View -vvv Trace
                                </Button>
                              </div>

                              <Show when={out().dynamicLeaks.length > 0}>
                                <InlineAlert
                                  tone="danger"
                                  title="Dynamic Witness Leak Detected (MP001-DYNAMIC)"
                                >
                                  {out().dynamicLeaks.map((l) => l.message).join(" ")}
                                </InlineAlert>
                              </Show>

                              <Show when={out().error}>
                                {(err) => (
                                  <pre class={shell.monoPre} style="color:var(--destructive);">
                                    {err()}
                                  </pre>
                                )}
                              </Show>

                              <Show when={out().ok}>
                                <div style="display:grid;grid-template-columns:1fr 1fr;gap:10px;">
                                  <div>
                                    <span class={shell.sectionHeading}>Return Value</span>
                                    <pre class={shell.monoPre}>
                                      {JSON.stringify(out().result ?? null, null, 2)}
                                    </pre>
                                  </div>
                                  <div>
                                    <span class={shell.sectionHeading}>Ledger State After</span>
                                    <pre class={shell.monoPre}>
                                      {JSON.stringify(out().ledgerAfter, null, 2)}
                                    </pre>
                                  </div>
                                </div>
                              </Show>
                            </div>
                          )}
                        </Show>
                      </>
                    )}
                  </Show>
                </div>
              </div>
            );
          }

          if (activeTab === "ledger") {
            return (
              <div class={shell.scroll} style="padding:14px;display:flex;flex-direction:column;gap:10px;">
                <Show
                  when={(props.surface?.ledger.length ?? 0) > 0}
                  fallback={
                    <EmptyState
                      placement="section"
                      icon={<ShieldAlert />}
                      heading="No public ledger fields"
                      description="This contract does not declare any on-chain ledger ADTs."
                    />
                  }
                >
                  <For each={props.surface?.ledger ?? []}>
                    {(f) => {
                      const val = () => props.deployed?.ledger?.[f.name];
                      const prev = () => lastOutcome()?.ledgerBefore?.[f.name];
                      const changed = () =>
                        lastOutcome() !== undefined &&
                        JSON.stringify(val()) !== JSON.stringify(prev());
                      return (
                        <div class={shell.card}>
                          <div class={shell.rowBetween}>
                            <div class={shell.rowWrap}>
                              <strong style="font-family:var(--font-mono);font-size:13px;">
                                {f.name}
                              </strong>
                              <Badge variant="secondary">{f.typeLabel}</Badge>
                              <Show when={changed()}>
                                <span class={shell.diffBadgeChanged}>Updated</span>
                              </Show>
                            </div>
                            <span style="font-size:11px;color:var(--muted-foreground);">
                              slot #{f.index}
                            </span>
                          </div>
                          <pre class={shell.monoPre}>
                            {props.deployed
                              ? JSON.stringify(val() ?? null, null, 2)
                              : "Deploy contract to inspect live ledger ADT state"}
                          </pre>
                        </div>
                      );
                    }}
                  </For>
                </Show>
              </div>
            );
          }

          if (activeTab === "private") {
            return (
              <div class={shell.scroll} style="padding:14px;display:flex;flex-direction:column;gap:10px;">
                <div class={shell.rowBetween}>
                  <div>
                    <strong style="font-size:13px;">
                      Local Private State — account `{props.activeAccount}`
                    </strong>
                    <Text size="xs" color="muted">
                      Private state stays strictly client-side and is threaded into Compact witness callbacks.
                    </Text>
                  </div>
                  <Button
                    size="sm"
                    disabled={!props.deployed}
                    onPress={async () => {
                      if (!props.deployed) return;
                      try {
                        const parsed = JSON.parse(privText() || "null");
                        await props.onSavePrivateState(
                          props.deployed.address,
                          props.activeAccount,
                          parsed,
                        );
                        toast.success(`Saved private state for ${props.activeAccount}`);
                      } catch {
                        toast.error("Invalid JSON for private state");
                      }
                    }}
                  >
                    Save Private State
                  </Button>
                </div>
                <textarea
                  class={shell.codeTextarea}
                  style="min-height:14rem;"
                  value={privText()}
                  onInput={(e) => setPrivText(e.currentTarget.value)}
                />
              </div>
            );
          }

          if (activeTab === "codegen") {
            return (
              <div style="display:flex;flex-direction:column;height:100%;min-height:0;">
                <div class={shell.panelToolbar} style="padding:6px 10px;flex-wrap:wrap;">
                  <div class={shell.rowWrap}>
                    <For each={CODEGEN_LANGUAGES}>
                      {(item) => (
                        <Button
                          size="sm"
                          variant={lang() === item.id ? "default" : "ghost"}
                          onPress={() => setLang(item.id)}
                          data-testid={`codegen-lang-${item.id}`}
                        >
                          {item.label}
                        </Button>
                      )}
                    </For>
                  </div>
                  <Show when={generated()}>
                    {(gen) => (
                      <div class={shell.rowWrap}>
                        <Button
                          size="sm"
                          variant="ghost"
                          onPress={() => {
                            void navigator.clipboard?.writeText(gen().source);
                            toast.success(`Copied ${gen().filename}`);
                          }}
                        >
                          <Copy size={12} /> Copy
                        </Button>
                        <Button
                          size="sm"
                          variant="outline"
                          onPress={() => {
                            downloadBlob(
                              new Blob([gen().source], { type: "text/plain" }),
                              gen().filename,
                            );
                          }}
                        >
                          <Download size={12} /> {gen().filename}
                        </Button>
                      </div>
                    )}
                  </Show>
                </div>
                <div style="flex:1;min-height:0;display:flex;flex-direction:column;">
                  <Show when={codegenErr()}>
                    {(err) => (
                      <div style="padding:12px;">
                        <InlineAlert tone="danger" title="Codegen Error">
                          {err()}
                        </InlineAlert>
                      </div>
                    )}
                  </Show>
                  <Show
                    when={generated()}
                    fallback={
                      <EmptyState
                        placement="section"
                        icon={<Code2 />}
                        heading="Generating typed SDK…"
                        description="Running moonproof-codegen in browser WebAssembly."
                      />
                    }
                  >
                    {(gen) => (
                      <MonacoEditor
                        label={gen().filename}
                        language={gen().monacoLanguage}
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
                </div>
              </div>
            );
          }

          return (
            <AuditProfileView
              contractName={props.contractName}
              audit={audit()}
              profile={profile()}
              coverage={coverage()}
              dynamicLeaks={lastOutcome()?.dynamicLeaks ?? []}
              busy={busy()}
              onRefresh={() => void refreshAnalysis()}
            />
          );
        }}
      </ResponsiveTabs>
    </div>
  );
}
