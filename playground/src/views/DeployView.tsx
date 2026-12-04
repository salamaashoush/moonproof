import { Badge, Button, InlineAlert, Input, Text, toast } from "@barqjs/arc";
import { PaneHeader } from "@barqjs/arc-workbench";
import { For, Show, createEffect, createSignal } from "@barqjs/core";
import { Camera } from "@barqjs/lucide/icons/camera";
import { Clock } from "@barqjs/lucide/icons/clock";
import { Globe } from "@barqjs/lucide/icons/globe";
import { Link2 } from "@barqjs/lucide/icons/link-2";
import { Rocket } from "@barqjs/lucide/icons/rocket";
import { RotateCcw } from "@barqjs/lucide/icons/rotate-ccw";
import { Search } from "@barqjs/lucide/icons/search";
import { Upload } from "@barqjs/lucide/icons/upload";
import { Wallet } from "@barqjs/lucide/icons/wallet";

import {
  LOCAL_PROOF_SERVER_URL,
  formatDustAmount,
  formatNightAmount,
  type LiveWalletSnapshot,
  type ProofServerMode,
  type ProofServerProbeResult,
} from "../compact/live-sdk.ts";
import type { ContractSurface, DeployedSummary, NetworkStateInfo } from "../compact/protocol.ts";
import {
  queryRemoteContractAction,
  type NetworkTarget,
  type RemoteContractAction,
  type RemoteNetworkStatus,
} from "../compact/remote.ts";
import { shell } from "../shell.ts";

export interface DeployViewProps {
  readonly target: NetworkTarget;
  readonly remoteStatus: RemoteNetworkStatus | undefined;
  readonly liveWallet: LiveWalletSnapshot | undefined;
  readonly walletBusy: boolean;
  readonly proofServerMode: ProofServerMode;
  readonly proofServerUrl: string;
  readonly proofServerStatus: ProofServerProbeResult | undefined;
  readonly compiled: readonly ContractSurface[];
  readonly deployed: readonly DeployedSummary[];
  readonly remoteDeployed: readonly DeployedSummary[];
  readonly network: NetworkStateInfo | undefined;
  readonly activeAccount: string;
  readonly busy: boolean;
  readonly onChangeProofServerMode: (mode: ProofServerMode) => void;
  readonly onChangeProofServerUrl: (url: string) => void;
  readonly onProbeProofServer: () => void;
  readonly onRefreshRemote?: () => void;
  /** The Blockfrost project id kept for a network, empty for none. */
  readonly blockfrostKey: (networkId: string) => string;
  readonly onApplyBlockfrostKey: (networkId: string, key: string) => void;
  readonly onOpenWallet: () => void;
  readonly onQuickConnectGenesis: () => Promise<void>;
  readonly onDeploy: (
    contractName: string,
    args: readonly unknown[],
    privateState: unknown,
    witnesses: Record<string, unknown>,
  ) => Promise<void>;
  readonly onDeployRemote: (
    contractName: string,
    args: readonly unknown[],
    privateState: unknown,
    witnesses: Record<string, unknown>,
  ) => Promise<void>;
  readonly onJoinRemote: (
    contractName: string,
    address: string,
    privateState: unknown,
    witnesses: Record<string, unknown>,
  ) => Promise<void>;
  readonly onInspect: (contractName: string, address?: string) => void;
  readonly onUploadCbor: (
    name: string,
    base64: string,
    zkirMap: Record<string, string>,
  ) => Promise<void>;
  readonly onLiftStock: (
    name: string,
    indexJs: string,
    infoJson: string,
    typedIr: string,
    zkirMap: Record<string, string>,
  ) => Promise<void>;
  readonly onWarp: (secs: number) => Promise<void>;
  readonly onMine: (n: number) => Promise<void>;
  readonly onSnapshot: (label: string | undefined) => Promise<void>;
  readonly onRevertSnapshot: (id: number) => Promise<void>;
}

function bytesToBase64(bytes: Uint8Array): string {
  let binary = "";
  for (let i = 0; i < bytes.length; i++) binary += String.fromCharCode(bytes[i]!);
  return btoa(binary);
}

export function DeployView(props: DeployViewProps) {
  const [selectedContract, setSelectedContract] = createSignal<string>("");
  const [argValues, setArgValues] = createSignal<Record<string, string>>({});
  const [privateStateText, setPrivateStateText] = createSignal("null");
  const [witnessText, setWitnessText] = createSignal("{}");
  const [snapLabel, setSnapLabel] = createSignal("");

  // Remote join & contractAction GraphQL lookup state
  const [joinAddress, setJoinAddress] = createSignal("");
  const [lookupAddr, setLookupAddr] = createSignal("");
  const [lookupLoading, setLookupLoading] = createSignal(false);
  const [lookupResult, setLookupResult] = createSignal<RemoteContractAction | null | undefined>();
  const [lookupError, setLookupError] = createSignal<string | undefined>();
  const [projectIdInput, setProjectIdInput] = createSignal("");

  createEffect(
    () => props.target,
    (t) => {
      if (t.kind === "remote" && t.requiresProjectId) {
        setProjectIdInput(props.blockfrostKey(t.networkId));
      }
    },
  );

  let fileInput: HTMLInputElement | undefined;

  createEffect(
    () => props.compiled,
    (list) => {
      if (list.length > 0 && !list.some((c) => c.name === selectedContract())) {
        setSelectedContract(list[0]!.name);
      }
    },
  );

  const surface = () => props.compiled.find((c) => c.name === selectedContract());

  createEffect(surface, (s) => {
    if (!s) return;
    const defaults: Record<string, string> = {};
    for (const p of s.constructorArgs) {
      defaults[p.name] =
        typeof p.defaultValue === "string"
          ? p.defaultValue
          : JSON.stringify(p.defaultValue ?? 0);
    }
    setArgValues(defaults);
    if (s.witnesses.length > 0) {
      const wMap: Record<string, unknown> = {};
      for (const w of s.witnesses) wMap[w.name] = w.defaultReturn;
      setWitnessText(JSON.stringify(wMap, null, 2));
    } else {
      setWitnessText("{}");
    }
  });

  const parseLooseValue = (raw: string, schemaType?: unknown): unknown => {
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

  const parseDeployPayload = () => {
    const s = surface();
    if (!s) {
      toast.error("No compiled contract selected");
      return null;
    }
    let priv: unknown = null;
    try {
      priv = JSON.parse(privateStateText() || "null");
    } catch {
      toast.error("Invalid JSON in Initial Private State");
      return null;
    }
    let wits: Record<string, unknown> = {};
    try {
      wits = JSON.parse(witnessText() || "{}") as Record<string, unknown>;
    } catch {
      toast.error("Invalid JSON in Witness Overrides");
      return null;
    }
    const args = s.constructorArgs.map((p) =>
      parseLooseValue(argValues()[p.name] ?? "", p.schema.type),
    );
    return { surface: s, args, priv, wits };
  };

  const handleDeploy = async () => {
    const payload = parseDeployPayload();
    if (!payload) return;
    if (props.target.kind === "remote") {
      await props.onDeployRemote(payload.surface.name, payload.args, payload.priv, payload.wits);
    } else {
      await props.onDeploy(payload.surface.name, payload.args, payload.priv, payload.wits);
    }
  };

  const handleJoinRemote = async () => {
    const payload = parseDeployPayload();
    if (!payload) return;
    const addr = joinAddress().trim();
    if (!addr) {
      toast.error("Enter a deployed contract address to join");
      return;
    }
    await props.onJoinRemote(payload.surface.name, addr, payload.priv, payload.wits);
    setJoinAddress("");
  };

  const handleRemoteLookup = async () => {
    if (props.target.kind !== "remote") return;
    const addr = lookupAddr().trim();
    if (!addr) {
      toast.error("Enter a hex contract address to query");
      return;
    }
    setLookupLoading(true);
    setLookupError(undefined);
    try {
      const action = await queryRemoteContractAction(
        props.target.indexerUrl,
        addr,
        props.blockfrostKey(props.target.networkId),
      );
      setLookupResult(action);
      if (!action) {
        setLookupError(`No contractAction found at ${addr} on ${props.target.label}`);
      }
    } catch (err) {
      setLookupError(err instanceof Error ? err.message : String(err));
      setLookupResult(undefined);
    } finally {
      setLookupLoading(false);
    }
  };

  const handleFilesSelected = async (fileList: FileList | null) => {
    if (!fileList || fileList.length === 0) return;
    const files = Array.from(fileList);
    const zkirMap: Record<string, string> = {};

    for (const f of files) {
      if (f.name.endsWith(".zkir")) {
        zkirMap[f.name.slice(0, -5)] = await f.text();
      } else if (f.name.endsWith(".bzkir")) {
        zkirMap[f.name.slice(0, -6)] = bytesToBase64(new Uint8Array(await f.arrayBuffer()));
      }
    }

    const cborFile = files.find((f) => f.name.endsWith(".mpir") || f.name.endsWith(".cbor"));
    if (cborFile) {
      const base = cborFile.name.replace(/\.(mpir|cbor)$/, "").replace(/^contract$/, "uploaded_contract");
      const bytes = new Uint8Array(await cborFile.arrayBuffer());
      await props.onUploadCbor(base, bytesToBase64(bytes), zkirMap);
      return;
    }

    const indexJsFile = files.find((f) => f.name.endsWith("index.js") || f.name.endsWith(".js"));
    const infoJsonFile = files.find((f) => f.name.endsWith("contract-info.json") || f.name.endsWith(".json"));
    const typedIrFile = files.find((f) => f.name.endsWith("typed-ir.sexp"));
    if (indexJsFile && infoJsonFile && typedIrFile) {
      const name = indexJsFile.name.replace(/\.js$/, "").replace(/^index$/, "lifted_contract");
      await props.onLiftStock(
        name,
        await indexJsFile.text(),
        await infoJsonFile.text(),
        await typedIrFile.text(),
        zkirMap,
      );
      return;
    }

    toast.error(
      "Drop either contract.mpir (+ optional .zkir/.bzkir) OR index.js + contract-info.json + typed-ir.sexp from `moonproof build`",
    );
  };

  return (
    <>
      <PaneHeader
        title={props.target.kind === "remote" ? `Deploy (${props.target.label})` : "Deploy & Network"}
      />
      <div class={shell.scroll}>
        {/* Remote Network Live Status + Proof Server + Wallet Gate */}
        <Show when={props.target.kind === "remote"}>
          <div class={shell.section}>
            <span class={shell.sectionHeading}>
              <Globe size={11} style={{ "vertical-align": "-2px", "margin-right": "4px" }} />
              Live Indexer ({props.target.label})
            </span>
            <div class={shell.card}>
              <div class={shell.rowBetween}>
                <strong style="font-size:12px;">
                  {props.remoteStatus?.state === "connected"
                    ? `Block #${props.remoteStatus.blockHeight?.toLocaleString()}`
                    : props.remoteStatus?.state === "connecting"
                      ? "Probing Indexer…"
                      : props.remoteStatus?.state === "needs-key"
                        ? "Blockfrost API Key Required"
                        : "Indexer Unreachable"}
                </strong>
                <Badge
                  variant={
                    props.remoteStatus?.state === "connected"
                      ? "secondary"
                      : props.remoteStatus?.state === "error"
                        ? "destructive"
                        : "outline"
                  }
                >
                  {props.remoteStatus?.state === "needs-key"
                    ? "api key"
                    : props.remoteStatus?.state ?? "idle"}
                </Badge>
              </div>
              <div style="font-size:11px;font-family:var(--font-mono);color:var(--muted-foreground);word-break:break-all;">
                {props.target.kind === "remote" ? props.target.indexerUrl : ""}
              </div>
              <Show when={props.target.kind === "remote" && props.target.requiresProjectId}>
                <div style="display:flex;flex-direction:column;gap:4px;margin-top:4px;">
                  <label style="font-size:11px;color:var(--muted-foreground);">
                    Blockfrost project_id (from blockfrost.io)
                  </label>
                  <div class={shell.rowBetween}>
                    <Input
                      size="sm"
                      type="password"
                      aria-label="Blockfrost project_id"
                      placeholder={`midnight_${props.target.networkId}_…`}
                      value={projectIdInput()}
                      onInput={(e) => setProjectIdInput((e.currentTarget as HTMLInputElement).value)}
                    />
                    <Button
                      size="sm"
                      variant="outline"
                      onPress={() => {
                        props.onApplyBlockfrostKey(props.target.networkId, projectIdInput());
                      }}
                    >
                      Apply
                    </Button>
                  </div>
                </div>
              </Show>
              <Show when={props.remoteStatus?.error && props.remoteStatus.state === "error"}>
                {(err) => (
                  <InlineAlert tone="danger" title="GraphQL Probe Failed">
                    {err()}
                  </InlineAlert>
                )}
              </Show>
              <div style="display:flex;flex-direction:column;gap:4px;margin-top:6px;">
                <div class={shell.rowBetween}>
                  <label style="font-size:11px;color:var(--muted-foreground);">
                    ZK Proof Server
                  </label>
                  <Show when={props.proofServerStatus}>
                    {(st) => (
                      <Badge
                        variant={
                          st().state === "online"
                            ? "secondary"
                            : st().state === "offline"
                              ? "destructive"
                              : "outline"
                        }
                      >
                        {st().state === "online"
                          ? `online · ${st().latencyMs ?? 0}ms`
                          : st().state}
                      </Badge>
                    )}
                  </Show>
                </div>
                <div class={shell.rowWrap}>
                  <Button
                    size="sm"
                    variant={props.proofServerMode === "local" ? "default" : "ghost"}
                    onPress={() => props.onChangeProofServerMode("local")}
                  >
                    Local :6300
                  </Button>
                  <Show
                    when={
                      props.target.kind === "remote" &&
                      props.target.proofServerUrl &&
                      props.target.proofServerUrl !== LOCAL_PROOF_SERVER_URL
                    }
                  >
                    <Button
                      size="sm"
                      variant={props.proofServerMode === "remote" ? "default" : "ghost"}
                      onPress={() => props.onChangeProofServerMode("remote")}
                    >
                      Remote
                    </Button>
                  </Show>
                  <Button
                    size="sm"
                    variant={props.proofServerMode === "custom" ? "default" : "ghost"}
                    onPress={() => props.onChangeProofServerMode("custom")}
                  >
                    Custom
                  </Button>
                </div>
                <div class={shell.rowBetween}>
                  <Input
                    size="sm"
                    aria-label="Proof server URL"
                    value={props.proofServerUrl}
                    onInput={(e) => {
                      props.onChangeProofServerMode("custom");
                      props.onChangeProofServerUrl((e.currentTarget as HTMLInputElement).value);
                    }}
                  />
                  <Button size="sm" variant="outline" onPress={props.onProbeProofServer}>
                    Test
                  </Button>
                </div>
              </div>
            </div>

            <Show
              when={props.liveWallet}
              fallback={
                <InlineAlert tone="warning" title="Connect a Wallet to Deploy">
                  Use the built-in Moonproof Wallet (powered by `@moonproof/node` WASM) or a browser
                  extension to prove, balance DUST fees, and submit transactions on{" "}
                  {props.target.label}.
                  <div class={shell.rowWrap} style="margin-top:8px;">
                    <Show when={props.target.id === "localdev"}>
                      <Button
                        size="sm"
                        disabled={props.walletBusy}
                        onPress={() => void props.onQuickConnectGenesis()}
                        data-testid="deploy-connect-genesis"
                      >
                        <Wallet size={11} />{" "}
                        {props.walletBusy ? "Syncing Genesis…" : "Connect Localdev Genesis"}
                      </Button>
                    </Show>
                    <Button size="sm" variant="outline" onPress={props.onOpenWallet}>
                      Open Moonproof Wallet
                    </Button>
                  </div>
                </InlineAlert>
              }
            >
              {(w) => (
                <div class={shell.card}>
                  <div class={shell.rowBetween}>
                    <div class={shell.optionText}>
                      <span class={shell.optionTitle}>Signer: {w().name}</span>
                      <span class={shell.optionDesc}>
                        {formatNightAmount(w().nightBalance)} NIGHT ·{" "}
                        {formatDustAmount(w().dustBalance)} DUST
                      </span>
                    </div>
                    <Badge variant="secondary">
                      {w().source === "in-app" ? "In-App" : "Extension"}
                    </Badge>
                  </div>
                </div>
              )}
            </Show>
          </div>
        </Show>

        {/* Deploy Contract Form (Works on BOTH Local Simulator AND Real Remote Networks!) */}
        <div class={shell.section}>
          <span class={shell.sectionHeading}>
            {props.target.kind === "remote"
              ? `Deploy to ${props.target.label} (@moonproof/node)`
              : "Deploy Compiled Contract"}
          </span>
          <div class={shell.card}>
            <div style="display:flex;flex-direction:column;gap:6px;">
              <label style="font-size:11px;color:var(--muted-foreground);">Contract</label>
              <select
                value={selectedContract()}
                onChange={(e) => setSelectedContract(e.currentTarget.value)}
                class={shell.nativeSelect}
              >
                <For each={props.compiled}>
                  {(c) => (
                    <option value={c.name}>
                      {c.name} ({c.circuits.filter((x) => x.exported).length} circuits)
                    </option>
                  )}
                </For>
              </select>
            </div>

            <Show when={(surface()?.constructorArgs.length ?? 0) > 0}>
              <div style="display:flex;flex-direction:column;gap:6px;">
                <span class={shell.sectionHeading}>Constructor Arguments</span>
                <For each={surface()?.constructorArgs ?? []}>
                  {(arg) => (
                    <div style="display:flex;flex-direction:column;gap:2px;">
                      <label style="font-size:11px;font-family:var(--font-mono);color:var(--muted-foreground);">
                        {arg.name}: {arg.typeLabel}
                      </label>
                      <Input
                        size="sm"
                        value={argValues()[arg.name] ?? ""}
                        onInput={(e) => {
                          const v = (e.currentTarget as HTMLInputElement).value;
                          setArgValues((prev) => ({ ...prev, [arg.name]: v }));
                        }}
                      />
                    </div>
                  )}
                </For>
              </div>
            </Show>

            <Show when={(surface()?.witnesses.length ?? 0) > 0}>
              <div style="display:flex;flex-direction:column;gap:4px;">
                <label style="font-size:11px;color:var(--muted-foreground);">
                  Witness Overrides (JSON)
                </label>
                <textarea
                  class={shell.codeTextarea}
                  style="min-height:3.6rem;"
                  value={witnessText()}
                  onInput={(e) => setWitnessText(e.currentTarget.value)}
                />
              </div>
            </Show>

            <div style="display:flex;flex-direction:column;gap:4px;">
              <label style="font-size:11px;color:var(--muted-foreground);">
                Initial Private State (JSON)
              </label>
              <Input
                size="sm"
                value={privateStateText()}
                onInput={(e) => setPrivateStateText((e.currentTarget as HTMLInputElement).value)}
              />
            </div>

            <Button
              size="sm"
              disabled={
                props.busy ||
                !surface() ||
                (props.target.kind === "remote" && !props.liveWallet)
              }
              onPress={() => void handleDeploy()}
              data-testid="deploy-submit"
            >
              <Rocket size={12} />{" "}
              {props.busy
                ? props.target.kind === "remote"
                  ? "Proving & Submitting…"
                  : "Deploying…"
                : props.target.kind === "remote"
                  ? `Deploy to ${props.target.label}`
                  : `Deploy as ${props.activeAccount}`}
            </Button>
          </div>
        </div>

        {/* Remote-only: Join Existing Deployed Contract + Raw GraphQL Lookup */}
        <Show when={props.target.kind === "remote"}>
          <div class={shell.section}>
            <span class={shell.sectionHeading}>Join Live Contract (chain.join)</span>
            <div class={shell.card}>
              <Input
                size="sm"
                aria-label="Deployed contract address to join"
                placeholder="0x… or 64-char hex contract address"
                value={joinAddress()}
                onInput={(e) => setJoinAddress((e.currentTarget as HTMLInputElement).value)}
              />
              <Button
                size="sm"
                variant="outline"
                disabled={props.busy || !surface() || !props.liveWallet}
                onPress={() => void handleJoinRemote()}
              >
                <Link2 size={12} /> Join {surface()?.name ?? "Contract"}
              </Button>
            </div>
          </div>

          <Show when={props.remoteDeployed.length > 0}>
            <div class={shell.section}>
              <span class={shell.sectionHeading}>
                Live Deployed ({props.remoteDeployed.length})
              </span>
              <For each={props.remoteDeployed}>
                {(d) => (
                  <button
                    type="button"
                    class={shell.optionRow}
                    onClick={() => props.onInspect(d.contractName, d.address)}
                  >
                    <div class={shell.optionText}>
                      <span class={shell.optionTitle}>{d.contractName}</span>
                      <span class={shell.optionDesc}>
                        0x{d.address.slice(0, 12)}…{d.address.slice(-6)} · {d.callCount} calls
                      </span>
                    </div>
                  </button>
                )}
              </For>
            </div>
          </Show>

          <div class={shell.section}>
            <span class={shell.sectionHeading}>Query On-Chain Contract State (GraphQL)</span>
            <div class={shell.card}>
              <Input
                size="sm"
                aria-label="Contract address hex"
                placeholder="Contract address (64-char hex)…"
                value={lookupAddr()}
                onInput={(e) => setLookupAddr((e.currentTarget as HTMLInputElement).value)}
              />
              <Button
                size="sm"
                variant="outline"
                disabled={lookupLoading()}
                onPress={() => void handleRemoteLookup()}
                data-testid="remote-query-contract"
              >
                <Search size={12} /> {lookupLoading() ? "Querying…" : "Query contractAction"}
              </Button>
              <Show when={lookupError()}>
                {(err) => (
                  <Text size="xs" color="danger">
                    {err()}
                  </Text>
                )}
              </Show>
              <Show when={lookupResult()}>
                {(res) => (
                  <pre class={shell.monoPre}>
                    {JSON.stringify(
                      {
                        type: res().typename,
                        address: res().address,
                        txHash: res().txHash,
                        entryPoint: res().entryPoint,
                        unshieldedBalances: res().unshieldedBalances,
                        stateHex:
                          res().stateHex.length > 96
                            ? `${res().stateHex.slice(0, 96)}… (${res().stateHex.length / 2} bytes)`
                            : res().stateHex,
                      },
                      null,
                      2,
                    )}
                  </pre>
                )}
              </Show>
            </div>
          </div>
        </Show>

        {/* Local Simulator Time Travel & Snapshots */}
        <Show when={props.target.kind === "local"}>
          <div class={shell.section}>
            <span class={shell.sectionHeading}>Simulator Clock &amp; Snapshots</span>
            <div class={shell.card}>
              <Show when={props.network}>
                {(net) => (
                  <div class={shell.rowBetween}>
                    <span style="font-size:12px;font-family:var(--font-mono);">
                      Block #{net().blockHeight}
                    </span>
                    <Badge variant="outline">
                      {new Date(net().blockTimeSecs * 1000).toISOString().slice(0, 19)}Z
                    </Badge>
                  </div>
                )}
              </Show>

              <div class={shell.rowWrap}>
                <Button size="sm" variant="outline" onPress={() => void props.onWarp(3600)}>
                  <Clock size={11} /> +1h
                </Button>
                <Button size="sm" variant="outline" onPress={() => void props.onWarp(86400)}>
                  <Clock size={11} /> +1d
                </Button>
                <Button size="sm" variant="outline" onPress={() => void props.onMine(1)}>
                  +1 Block
                </Button>
              </div>

              <div class={shell.rowBetween}>
                <Input
                  size="sm"
                  placeholder="Snapshot label…"
                  value={snapLabel()}
                  onInput={(e) => setSnapLabel((e.currentTarget as HTMLInputElement).value)}
                />
                <Button
                  size="sm"
                  variant="outline"
                  onPress={async () => {
                    await props.onSnapshot(snapLabel().trim() || undefined);
                    setSnapLabel("");
                  }}
                >
                  <Camera size={11} /> Snap
                </Button>
              </div>

              <Show when={(props.network?.snapshots.length ?? 0) > 0}>
                <div style="display:flex;flex-direction:column;gap:4px;">
                  <For each={props.network?.snapshots ?? []}>
                    {(snap) => (
                      <div class={shell.rowBetween}>
                        <span style="font-size:11px;font-family:var(--font-mono);">
                          #{snap.id} {snap.label} (blk {snap.blockHeight})
                        </span>
                        <Button
                          size="sm"
                          variant="ghost"
                          onPress={() => void props.onRevertSnapshot(snap.id)}
                        >
                          <RotateCcw size={11} /> Revert
                        </Button>
                      </div>
                    )}
                  </For>
                </div>
              </Show>
            </div>
          </div>

          <Show when={props.deployed.length > 0}>
            <div class={shell.section}>
              <span class={shell.sectionHeading}>Active Instances ({props.deployed.length})</span>
              <For each={props.deployed}>
                {(d) => (
                  <button
                    type="button"
                    class={shell.optionRow}
                    onClick={() => props.onInspect(d.contractName, d.address)}
                  >
                    <div class={shell.optionText}>
                      <span class={shell.optionTitle}>{d.contractName}</span>
                      <span class={shell.optionDesc}>
                        0x{d.address.slice(0, 10)}… · {d.callCount} calls
                      </span>
                    </div>
                  </button>
                )}
              </For>
            </div>
          </Show>
        </Show>

        {/* Artifact Upload / Stock compactc Lifter */}
        <div class={shell.section}>
          <span class={shell.sectionHeading}>Import / Lift Artifact (WASM)</span>
          <input
            ref={(el) => {
              fileInput = el;
            }}
            type="file"
            multiple
            accept=".mpir,.cbor,.js,.json,.zkir,.bzkir"
            style="display:none;"
            onChange={(e) => {
              void handleFilesSelected(e.currentTarget.files);
              e.currentTarget.value = "";
            }}
          />
          <button
            type="button"
            class={shell.dropZone}
            onClick={() => fileInput?.click()}
            onDragOver={(e) => e.preventDefault()}
            onDrop={(e) => {
              e.preventDefault();
              void handleFilesSelected(e.dataTransfer?.files ?? null);
            }}
          >
            <Upload size={16} />
            <strong style="font-size:12px;">
              Load contract.mpir or stock compactc index.js
            </strong>
            <span style="font-size:11px;color:var(--muted-foreground);">
              Drop index.js + contract-info.json + typed-ir.sexp (+ .zkir) to lift in browser WASM
            </span>
          </button>
        </div>
      </div>
    </>
  );
}
