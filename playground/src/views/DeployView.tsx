import {
  AccountCard,
  Badge,
  Button,
  type DescriptionItem,
  DescriptionList,
  EmptyState,
  FileDropZone,
  FormattedNumber,
  IconButton,
  Inline,
  InlineAlert,
  type InvokeArguments,
  InvokeForm,
  type InvokeOutcome,
  type SchemaValue,
  SegmentedControl,
  Stack,
  Status,
  Text,
  type Tone,
  ValueInspector,
  inspectJson,
  toast,
} from "@barqjs/arc";
import { Pane, PaneRow, PaneSection, type PipelineStep, PipelineSteps } from "@barqjs/arc-workbench";
import { For, Show, createEffect, createMemo, createSignal, createUniqueId } from "@barqjs/core";
import { Camera } from "@barqjs/lucide/icons/camera";
import { Clock } from "@barqjs/lucide/icons/clock";
import { FileBox } from "@barqjs/lucide/icons/file-box";
import { KeyRound } from "@barqjs/lucide/icons/key-round";
import { Link2 } from "@barqjs/lucide/icons/link-2";
import { Pickaxe } from "@barqjs/lucide/icons/pickaxe";
import { Rocket } from "@barqjs/lucide/icons/rocket";
import { RotateCcw } from "@barqjs/lucide/icons/rotate-ccw";
import { Search } from "@barqjs/lucide/icons/search";
import { SquareArrowOutUpRight } from "@barqjs/lucide/icons/square-arrow-out-up-right";
import { Wallet } from "@barqjs/lucide/icons/wallet";
import { Field, FieldDescription, FieldLabel } from "@barqjs/ui/field";
import { Input } from "@barqjs/ui/input";
import { NativeSelect, NativeSelectOption } from "@barqjs/ui/native-select";

import { constructorSignature, engineArguments, writtenValue } from "../compact/calls.ts";
import {
  LOCAL_PROOF_SERVER_URL,
  type LiveWalletSnapshot,
  dustText,
  nightText,
  type ProofServerMode,
  type ProofServerProbeResult,
} from "../compact/live-sdk.ts";
import type { ContractSurface, DeployedSummary, NetworkStateInfo } from "../compact/protocol.ts";
import {
  type NetworkTarget,
  type RemoteContractAction,
  type RemoteNetworkStatus,
  queryRemoteContractAction,
} from "../compact/remote.ts";
import { CallExtras, defaultAnswers } from "./CallExtras.tsx";

export interface DeployViewProps {
  readonly target: NetworkTarget;
  readonly remoteStatus: RemoteNetworkStatus | undefined;
  readonly liveWallet: LiveWalletSnapshot | undefined;
  readonly walletBusy: boolean;
  readonly proofServerMode: ProofServerMode;
  readonly proofServerUrl: string;
  readonly proofServerStatus: ProofServerProbeResult | undefined;
  readonly compiled: readonly ContractSurface[];
  /** What is deployed on the chosen network. */
  readonly deployed: readonly DeployedSummary[];
  readonly network: NetworkStateInfo | undefined;
  readonly activeAccount: string;
  readonly onChangeProofServerMode: (mode: ProofServerMode) => void;
  readonly onChangeProofServerUrl: (url: string) => void;
  readonly onProbeProofServer: () => void;
  /** The Blockfrost project id kept for a network, empty for none. */
  readonly blockfrostKey: (networkId: string) => string;
  readonly onBlockfrostKey: () => void;
  readonly onOpenWallet: () => void;
  readonly onQuickConnectGenesis: () => Promise<void>;
  readonly onDeploy: (
    contractName: string,
    args: readonly unknown[],
    privateState: unknown,
    witnesses: Record<string, unknown>,
  ) => Promise<DeployedSummary>;
  readonly onJoinRemote: (
    contractName: string,
    address: string,
    privateState: unknown,
    witnesses: Record<string, unknown>,
  ) => Promise<void>;
  readonly onInspect: (contractName: string, address?: string) => void;
  readonly onUploadCbor: (name: string, base64: string, zkirMap: Record<string, string>) => Promise<void>;
  readonly onLiftStock: (
    name: string,
    indexJs: string,
    infoJson: string,
    typedIr: string,
    sourceMap: string | undefined,
    zkirMap: Record<string, string>,
  ) => Promise<void>;
  readonly onWarp: (secs: number) => Promise<void>;
  readonly onMine: (n: number) => Promise<void>;
  readonly onSnapshot: () => Promise<void>;
  readonly onRevertSnapshot: (id: number) => Promise<void>;
}

const PROOF_SERVERS = [
  { value: "local", label: "Local" },
  { value: "remote", label: "Network's" },
  { value: "custom", label: "Custom" },
] as const;

function bytesToBase64(bytes: Uint8Array): string {
  let binary = "";
  for (const byte of bytes) binary += String.fromCharCode(byte);
  return btoa(binary);
}

function shortAddress(address: string): string {
  return `0x${address.slice(0, 10)}…${address.slice(-6)}`;
}

function indexerWords(status: RemoteNetworkStatus | undefined): { tone: Tone; text: string } {
  switch (status?.state) {
    case "connected":
      return { tone: "success", text: `Block ${status.blockHeight?.toLocaleString() ?? "?"}` };
    case "connecting":
      return { tone: "info", text: "Probing the indexer" };
    case "needs-key":
      return { tone: "warning", text: "Needs a Blockfrost key" };
    case "error":
      return { tone: "danger", text: status.error ?? "Unreachable" };
    default:
      return { tone: "neutral", text: "Not probed" };
  }
}

/**
 * The Deploy view: where deploys go (the simulator's clock and snapshots, or
 * a Midnight network's indexer, proof server and signer), the workspace's
 * contracts as a plan, and a constructor form for the one chosen.
 */
export function DeployView(props: DeployViewProps) {
  const remote = () => props.target.kind === "remote";
  const [chosen, setChosen] = createSignal("");
  const [deploying, setDeploying] = createSignal<string | undefined>();
  const [failures, setFailures] = createSignal<ReadonlyMap<string, string>>(new Map());
  const [answers, setAnswers] = createSignal<Record<string, SchemaValue>>({});
  const [privateState, setPrivateState] = createSignal("null");
  const [joinAddress, setJoinAddress] = createSignal("");
  const [lookupAddress, setLookupAddress] = createSignal("");
  const [lookup, setLookup] = createSignal<
    { busy: true } | { result: RemoteContractAction | null } | { error: string } | undefined
  >();
  const proofId = createUniqueId();
  const joinId = createUniqueId();
  const lookupId = createUniqueId();

  createEffect(
    () => props.compiled,
    (list) => {
      if (list.length > 0 && !list.some((c) => c.name === chosen())) setChosen(list[0]!.name);
    },
  );
  const surface = () => props.compiled.find((c) => c.name === chosen());
  createEffect(surface, (s) => {
    setAnswers(defaultAnswers(s?.witnesses ?? []));
    setPrivateState("null");
  });

  const deployedOf = (name: string) => props.deployed.find((d) => d.contractName === name);

  const steps = createMemo((): PipelineStep[] =>
    props.compiled.map((c) => {
      const there = deployedOf(c.name);
      const failed = failures().get(c.name);
      const circuits = c.circuits.filter((one) => one.exported).length;
      return {
        id: c.name,
        name: c.name,
        icon: <FileBox />,
        ...(deploying() === c.name
          ? { status: "running" as const, outcome: "Deploying" }
          : failed !== undefined
            ? { status: "failed" as const, outcome: "Failed", detail: failed }
            : there !== undefined
              ? {
                  status: "success" as const,
                  outcome: "Deployed",
                  detail: `${shortAddress(there.address)}, ${String(there.callCount)} calls`,
                }
              : {
                  status: "queued" as const,
                  outcome: "Planned",
                  detail: `${String(circuits)} circuits, ${String(c.constructorArgs.length)} constructor arguments`,
                }),
      };
    }),
  );

  function privateValue(): unknown {
    return privateState().trim() === "" ? null : writtenValue(privateState());
  }

  async function deploy(args: InvokeArguments): Promise<InvokeOutcome> {
    const s = surface();
    if (s === undefined) return { ok: false, error: "No compiled contract is chosen." };
    if (remote() && props.liveWallet === undefined) {
      return { ok: false, error: `Connect a wallet to deploy to ${props.target.label}.` };
    }
    setDeploying(s.name);
    try {
      const done = await props.onDeploy(
        s.name,
        engineArguments(s.constructorArgs, args),
        privateValue(),
        answers(),
      );
      const rest = new Map(failures());
      rest.delete(s.name);
      setFailures(rest);
      return {
        ok: true,
        title: `Deployed to ${props.target.label}`,
        facts: [
          { id: "address", term: "Address", details: shortAddress(done.address) },
          { id: "deployer", term: "Deployer", details: done.deployer },
          ...(remote() ? [] : [{ id: "block", term: "Block", details: String(done.deployedAtBlock) }]),
        ],
        value: inspectJson(done.ledger),
      };
    } catch (error) {
      const message = error instanceof Error ? error.message : String(error);
      setFailures(new Map(failures()).set(s.name, message));
      return { ok: false, error: message };
    } finally {
      setDeploying(undefined);
    }
  }

  async function join(): Promise<void> {
    const s = surface();
    const address = joinAddress().trim();
    if (s === undefined || address === "") return;
    await props.onJoinRemote(s.name, address, privateValue(), answers());
    setJoinAddress("");
  }

  async function query(): Promise<void> {
    const target = props.target;
    const address = lookupAddress().trim();
    if (target.kind !== "remote" || address === "") return;
    setLookup({ busy: true });
    try {
      setLookup({
        result: await queryRemoteContractAction(
          target.indexerUrl,
          address,
          props.blockfrostKey(target.networkId),
        ),
      });
    } catch (error) {
      setLookup({ error: error instanceof Error ? error.message : String(error) });
    }
  }

  async function importArtifact(files: readonly File[]): Promise<void> {
    const zkirMap: Record<string, string> = {};
    for (const f of files) {
      if (f.name.endsWith(".zkir")) zkirMap[f.name.slice(0, -5)] = await f.text();
      else if (f.name.endsWith(".bzkir")) {
        zkirMap[f.name.slice(0, -6)] = bytesToBase64(new Uint8Array(await f.arrayBuffer()));
      }
    }
    const cbor = files.find((f) => f.name.endsWith(".mpir") || f.name.endsWith(".cbor"));
    if (cbor !== undefined) {
      const base = cbor.name.replace(/\.(mpir|cbor)$/, "").replace(/^contract$/, "uploaded_contract");
      await props.onUploadCbor(base, bytesToBase64(new Uint8Array(await cbor.arrayBuffer())), zkirMap);
      return;
    }
    const indexJs = files.find((f) => f.name.endsWith(".js"));
    const info = files.find((f) => f.name.endsWith(".json"));
    const typedIr = files.find((f) => f.name.endsWith("typed-ir.sexp"));
    const sourceMap = files.find((f) => f.name.endsWith(".js.map"));
    if (indexJs !== undefined && info !== undefined && typedIr !== undefined) {
      const name = indexJs.name.replace(/\.js$/, "").replace(/^index$/, "lifted_contract");
      await props.onLiftStock(
        name,
        await indexJs.text(),
        await info.text(),
        await typedIr.text(),
        await sourceMap?.text(),
        zkirMap,
      );
      return;
    }
    toast.error(
      "Drop a contract.mpir (with its .zkir or .bzkir files), or compactc's index.js, contract-info.json and typed-ir.sexp.",
    );
  }

  function localFacts(net: NetworkStateInfo): DescriptionItem[] {
    return [
      { id: "network", term: "Network", details: "Local simulator" },
      { id: "block", term: "Block", details: String(net.blockHeight) },
      {
        id: "time",
        term: "Time",
        details: `${new Date(net.blockTimeSecs * 1000).toISOString().slice(0, 19)}Z`,
      },
      { id: "era", term: "Ledger", details: net.ledgerEra },
    ];
  }

  function remoteFacts(target: Extract<NetworkTarget, { kind: "remote" }>): DescriptionItem[] {
    const indexer = indexerWords(props.remoteStatus);
    return [
      {
        id: "indexer",
        term: "Indexer",
        details: (
          <Text as="span" size="xs" mono lines={1} title={target.indexerUrl}>
            {target.indexerUrl}
          </Text>
        ),
      },
      {
        id: "status",
        term: "Status",
        details: <Status tone={indexer.tone}>{indexer.text}</Status>,
      },
      ...(target.requiresProjectId === true
        ? [
            {
              id: "blockfrost",
              term: "Blockfrost key",
              details: props.blockfrostKey(target.networkId) === "" ? "None" : "Kept for this session",
              action: (
                <Button size="xs" variant="outline" onPress={props.onBlockfrostKey}>
                  <KeyRound aria-hidden="true" />
                  Set key
                </Button>
              ),
            },
          ]
        : []),
    ];
  }

  function proofServers() {
    const target = props.target;
    return PROOF_SERVERS.filter(
      (server) =>
        server.value !== "remote" ||
        (target.kind === "remote" &&
          target.proofServerUrl !== undefined &&
          target.proofServerUrl !== LOCAL_PROOF_SERVER_URL),
    );
  }

  return (
    <Pane title={remote() ? `Deploy to ${props.target.label}` : "Deploy"}>
      <PaneSection title="Network" collapsible={false} divided={false} bodyPadding="padded">
        <Stack gap={2}>
          <Show when={props.target.kind === "local" ? props.network : undefined}>
            {(net) => (
              <>
                <DescriptionList
                  aria-label="Simulator"
                  density="compact"
                  items={localFacts(net())}
                />
                <Inline gap={1} wrap>
                  <Button size="xs" variant="outline" onPress={() => void props.onWarp(3600)}>
                    <Clock aria-hidden="true" />
                    +1 hour
                  </Button>
                  <Button size="xs" variant="outline" onPress={() => void props.onWarp(86400)}>
                    <Clock aria-hidden="true" />
                    +1 day
                  </Button>
                  <Button size="xs" variant="outline" onPress={() => void props.onMine(1)}>
                    <Pickaxe aria-hidden="true" />
                    Mine a block
                  </Button>
                  <Button size="xs" variant="outline" onPress={() => void props.onSnapshot()}>
                    <Camera aria-hidden="true" />
                    Snapshot
                  </Button>
                </Inline>
              </>
            )}
          </Show>
          <Show when={props.target.kind === "remote" ? props.target : undefined}>
            {(target) => (
              <>
                <DescriptionList aria-label="Network" density="compact" items={remoteFacts(target())} />
                <Field>
                  <FieldLabel for={proofId}>Proof server</FieldLabel>
                  <SegmentedControl
                    aria-label="Which proof server"
                    size="sm"
                    items={proofServers()}
                    value={props.proofServerMode}
                    onChange={(mode) => props.onChangeProofServerMode(mode as ProofServerMode)}
                  />
                  <Inline gap={1} align="center">
                    <Input
                      id={proofId}
                      size="sm"
                      value={props.proofServerUrl}
                      onInput={(event: Event) => {
                        props.onChangeProofServerMode("custom");
                        props.onChangeProofServerUrl((event.currentTarget as HTMLInputElement).value);
                      }}
                    />
                    <Button size="sm" variant="outline" onPress={props.onProbeProofServer}>
                      Test
                    </Button>
                  </Inline>
                  <Show when={props.proofServerStatus}>
                    {(status) => (
                      <FieldDescription>
                        {status().state === "online"
                          ? `Online, ${String(status().latencyMs ?? 0)} ms`
                          : status().state === "offline"
                            ? `Offline: ${status().error ?? "unreachable"}`
                            : "Checking"}
                      </FieldDescription>
                    )}
                  </Show>
                </Field>
                <Show
                  when={props.liveWallet}
                  fallback={
                    <InlineAlert
                      tone="warning"
                      title="No wallet connected"
                      actions={
                        <>
                          <Show when={target().id === "localdev"}>
                            <Button
                              size="xs"
                              isPending={props.walletBusy}
                              onPress={() => void props.onQuickConnectGenesis()}
                            >
                              <Wallet aria-hidden="true" />
                              Connect the genesis wallet
                            </Button>
                          </Show>
                          <Button size="xs" variant="outline" onPress={props.onOpenWallet}>
                            Connect a wallet
                          </Button>
                        </>
                      }
                    >
                      {`A wallet proves, pays the DUST fee and submits on ${target().label}.`}
                    </InlineAlert>
                  }
                >
                  {(wallet) => (
                    <AccountCard
                      name={wallet().name}
                      address={wallet().unshieldedAddress}
                      status={
                        <Badge variant="outline">
                          {wallet().source === "in-app" ? "In-app" : "Extension"}
                        </Badge>
                      }
                      balance={nightText(wallet().nightBalance)}
                      unit="NIGHT"
                      detail={
                        <>
                          <FormattedNumber value={dustText(wallet().dustBalance)} />
                          {" DUST"}
                        </>
                      }
                    />
                  )}
                </Show>
              </>
            )}
          </Show>
        </Stack>
      </PaneSection>

      <PaneSection title="Plan" count={steps().length} bodyPadding="flush">
        <PipelineSteps
          flush
          steps={steps()}
          busyAfter={200}
          emptyTitle="The workspace has no compiled contract"
        />
      </PaneSection>

      <PaneSection
        title="Deploy"
        collapsible={false}
        bodyPadding="flush"
        actions={
          <Show when={props.compiled.length > 1}>
            <NativeSelect
              aria-label="Contract to deploy"
              size="sm"
              value={chosen()}
              onChange={(event: Event) => setChosen((event.currentTarget as HTMLSelectElement).value)}
            >
              <For each={props.compiled}>
                {(c) => <NativeSelectOption value={c.name}>{c.name}</NativeSelectOption>}
              </For>
            </NativeSelect>
          </Show>
        }
      >
        <Show
          when={surface()}
          fallback={
            <EmptyState
              placement="section"
              icon={<FileBox />}
              heading="Nothing is compiled"
              description="Open an example, or import a compiled contract below."
            />
          }
        >
          {(s) => (
            <InvokeForm
              signature={constructorSignature(s())}
              modes={[
                {
                  id: "deploy",
                  label: `${deployedOf(s().name) === undefined ? "Deploy" : "Deploy again"} ${remote() ? `to ${props.target.label}` : `as ${props.activeAccount}`}`,
                  icon: <Rocket />,
                  tone: "primary",
                },
              ]}
              invoke={(_mode, args) => deploy(args)}
              raw={{ label: "JSON" }}
              history="moonproof-playground:deploy"
              extras={
                <CallExtras
                  witnesses={s().witnesses}
                  answers={answers()}
                  onAnswer={(name, value) => setAnswers({ ...answers(), [name]: value })}
                  privateState={privateState()}
                  onPrivateState={setPrivateState}
                />
              }
              actions={
                <Show when={deployedOf(s().name)}>
                  {(there) => (
                    <IconButton
                      label={`Open ${s().name}`}
                      size="sm"
                      onPress={() => props.onInspect(s().name, there().address)}
                    >
                      <SquareArrowOutUpRight />
                    </IconButton>
                  )}
                </Show>
              }
            />
          )}
        </Show>
      </PaneSection>

      <Show when={remote()}>
        <PaneSection title="Join a deployed contract" bodyPadding="padded" defaultOpen={false}>
          <Field>
            <FieldLabel for={joinId}>{`Address of a ${chosen() || "contract"}`}</FieldLabel>
            <Inline gap={1} align="center">
              <Input
                id={joinId}
                size="sm"
                placeholder="64 hex characters"
                value={joinAddress()}
                onInput={(event: Event) => setJoinAddress((event.currentTarget as HTMLInputElement).value)}
              />
              <Button
                size="sm"
                variant="outline"
                isDisabled={surface() === undefined || props.liveWallet === undefined || joinAddress().trim() === ""}
                onPress={() => void join()}
              >
                <Link2 aria-hidden="true" />
                Join
              </Button>
            </Inline>
          </Field>
        </PaneSection>
        <PaneSection title="Look up a contract" bodyPadding="padded" defaultOpen={false}>
          <Stack gap={2}>
            <Field>
              <FieldLabel for={lookupId}>Contract address</FieldLabel>
              <Inline gap={1} align="center">
                <Input
                  id={lookupId}
                  size="sm"
                  placeholder="64 hex characters"
                  value={lookupAddress()}
                  onInput={(event: Event) =>
                    setLookupAddress((event.currentTarget as HTMLInputElement).value)
                  }
                />
                <Button
                  size="sm"
                  variant="outline"
                  isPending={lookup() !== undefined && "busy" in (lookup() ?? {})}
                  isDisabled={lookupAddress().trim() === ""}
                  onPress={() => void query()}
                >
                  <Search aria-hidden="true" />
                  Look up
                </Button>
              </Inline>
            </Field>
            <Show when={lookup()}>
              {(found) => {
                const now = found();
                if ("error" in now) return <InlineAlert tone="danger">{now.error}</InlineAlert>;
                if ("busy" in now) return undefined;
                return now.result === null ? (
                  <InlineAlert tone="info">{`Nothing is deployed there on ${props.target.label}.`}</InlineAlert>
                ) : (
                  <ValueInspector
                    aria-label="Contract action"
                    name={now.result.typename}
                    value={inspectJson(now.result)}
                  />
                );
              }}
            </Show>
          </Stack>
        </PaneSection>
      </Show>

      <Show when={props.target.kind === "local" && (props.network?.snapshots.length ?? 0) > 0}>
        <PaneSection title="Snapshots" count={props.network?.snapshots.length ?? 0} bodyPadding="list">
          <For each={props.network?.snapshots ?? []}>
            {(snap) => (
              <PaneRow
                icon={<Camera />}
                title={snap.label}
                secondary={`#${String(snap.id)}, block ${String(snap.blockHeight)}`}
                actions={
                  <Button size="xs" variant="ghost" onPress={() => void props.onRevertSnapshot(snap.id)}>
                    <RotateCcw aria-hidden="true" />
                    Revert
                  </Button>
                }
              />
            )}
          </For>
        </PaneSection>
      </Show>

      <PaneSection title="Import a compiled contract" bodyPadding="padded" defaultOpen={false}>
        <FileDropZone
          multiple
          accept={[".mpir", ".cbor", ".js", ".map", ".json", ".sexp", ".zkir", ".bzkir"]}
          title="Drop a contract.mpir, or compactc's output"
          hint="contract.mpir with its .zkir files, or index.js (and index.js.map), contract-info.json and typed-ir.sexp to lift here"
          onFiles={(files) => void importArtifact(files)}
        />
      </PaneSection>
    </Pane>
  );
}
