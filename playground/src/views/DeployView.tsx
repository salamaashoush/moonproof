import {
  Button,
  EmptyState,
  FileDropZone,
  IconButton,
  Inline,
  InlineAlert,
  type InvokeArguments,
  InvokeForm,
  type InvokeOutcome,
  type SchemaValue,
  Stack,
  ValueInspector,
  inspectJson,
  shortenHash,
  toast,
} from "@barqjs/arc";
import { Pane, PaneRow, PaneSection, type PipelineStep, PipelineSteps } from "@barqjs/arc-workbench";
import { For, Show, createEffect, createMemo, createSignal, createUniqueId } from "@barqjs/core";
import { FileBox } from "@barqjs/lucide/icons/file-box";
import { Link2 } from "@barqjs/lucide/icons/link-2";
import { Rocket } from "@barqjs/lucide/icons/rocket";
import { Search } from "@barqjs/lucide/icons/search";
import { SquareArrowOutUpRight } from "@barqjs/lucide/icons/square-arrow-out-up-right";
import { Wallet } from "@barqjs/lucide/icons/wallet";
import { Field, FieldLabel } from "@barqjs/ui/field";
import { Input } from "@barqjs/ui/input";
import { NativeSelect, NativeSelectOption } from "@barqjs/ui/native-select";

import { plural } from "../compact/analysis.ts";
import { constructorSignature, engineArguments, writtenValue } from "../compact/calls.ts";
import type { LiveWalletSnapshot } from "../compact/live-sdk.ts";
import type { ContractSurface, DeployedSummary } from "../compact/protocol.ts";
import { type NetworkTarget, type RemoteContractAction, queryRemoteContractAction } from "../compact/remote.ts";
import { CallExtras, defaultAnswers } from "./CallExtras.tsx";

export interface DeployViewProps {
  readonly target: NetworkTarget;
  readonly liveWallet: LiveWalletSnapshot | undefined;
  readonly walletBusy: boolean;
  readonly compiled: readonly ContractSurface[];
  /** What is deployed on the chosen network. */
  readonly deployed: readonly DeployedSummary[];
  readonly activeAccount: string;
  /** The Blockfrost project id kept for a network, empty for none. */
  readonly blockfrostKey: (networkId: string) => string;
  /** Choose where deploys go: the network picker. */
  readonly onChangeTarget: () => void;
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
}

function bytesToBase64(bytes: Uint8Array): string {
  let binary = "";
  for (const byte of bytes) binary += String.fromCharCode(byte);
  return btoa(binary);
}

/**
 * The Deploy view: where deploys go and who signs them, the workspace's
 * contracts as a plan, the chosen contract's constructor with the view's one
 * primary button, and other ways to add a contract, folded.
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
  const joinId = createUniqueId();
  const lookupId = createUniqueId();

  createEffect(
    () => props.compiled,
    (list) => {
      if (list.length > 0 && !list.some((c) => c.name === chosen())) setChosen(list[0]?.name ?? "");
    },
  );
  const surface = () => props.compiled.find((c) => c.name === chosen());
  createEffect(surface, (s) => {
    setAnswers(defaultAnswers(s?.witnesses ?? []));
    setPrivateState("null");
  });

  const deployedOf = (name: string) => props.deployed.find((d) => d.contractName === name);
  const signer = () => (remote() ? props.liveWallet?.name : props.activeAccount);

  const steps = createMemo((): PipelineStep[] =>
    props.compiled.map((c) => {
      const there = deployedOf(c.name);
      const failed = failures().get(c.name);
      return {
        id: c.name,
        name: c.name,
        icon: <FileBox />,
        ...(deploying() === c.name
          ? { status: "running" as const, outcome: "Deploying" }
          : failed !== undefined
            ? { status: "failed" as const, outcome: "Failed", detail: failed }
            : there !== undefined
              ? { status: "success" as const, outcome: "Deployed", detail: shortenHash(`0x${there.address}`) }
              : {
                  status: "queued" as const,
                  outcome: "Planned",
                  detail: plural(c.circuits.filter((one) => one.exported).length, "circuit"),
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
      const done = await props.onDeploy(s.name, engineArguments(s.constructorArgs, args), privateValue(), answers());
      const rest = new Map(failures());
      rest.delete(s.name);
      setFailures(rest);
      return {
        ok: true,
        title: remote() ? `Deployed to ${props.target.label}` : `Deployed in block ${String(done.deployedAtBlock)}`,
        facts: [{ id: "address", term: "Address", details: shortenHash(`0x${done.address}`) }],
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
        result: await queryRemoteContractAction(target.indexerUrl, address, props.blockfrostKey(target.networkId)),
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

  return (
    <Pane title="Deploy">
      <PaneSection title="Target" collapsible={false} bodyPadding="list">
        <PaneRow
          icon={<Wallet />}
          title={`${props.target.label} · ${signer() ?? "no wallet"}`}
          actions={
            <Button size="xs" variant="ghost" onPress={props.onChangeTarget}>
              Change
            </Button>
          }
          actionsOpen
        />
        <Show when={remote() && props.liveWallet === undefined}>
          <PaneRow
            title="A wallet proves, pays and submits"
            actions={
              <Inline gap={1}>
                <Show when={props.target.id === "localdev"}>
                  <Button
                    size="xs"
                    variant="ghost"
                    isPending={props.walletBusy}
                    onPress={() => void props.onQuickConnectGenesis()}
                  >
                    Genesis wallet
                  </Button>
                </Show>
                <Button size="xs" variant="ghost" onPress={props.onOpenWallet}>
                  Connect
                </Button>
              </Inline>
            }
            actionsOpen
          />
        </Show>
      </PaneSection>

      <PaneSection title="Plan" count={steps().length} bodyPadding="flush">
        <PipelineSteps flush steps={steps()} busyAfter={200} emptyTitle="The workspace has no compiled contract" />
      </PaneSection>

      <PaneSection
        title="Arguments"
        collapsible={false}
        bodyPadding="flush"
        actions={
          <Show when={props.compiled.length > 1}>
            <NativeSelect
              aria-label="Contract to deploy"
              size="xs"
              value={chosen()}
              onChange={(event: Event) => setChosen((event.currentTarget as HTMLSelectElement).value)}
            >
              <For each={props.compiled}>{(c) => <NativeSelectOption value={c.name}>{c.name}</NativeSelectOption>}</For>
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
              description="Build the project, or import a compiled contract under Other ways to add a contract."
            />
          }
        >
          {(s) => (
            <InvokeForm
              signature={constructorSignature(s())}
              modes={[
                {
                  id: "deploy",
                  label: remote()
                    ? `Deploy ${s().name} to ${props.target.label}`
                    : `Deploy ${s().name} as ${props.activeAccount}`,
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
                      size="xs"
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

      <PaneSection title="Other ways to add a contract" bodyPadding="padded" defaultOpen={false}>
        <Stack gap={3}>
          <Show when={remote()}>
            <Field>
              <FieldLabel for={joinId}>{`Join a deployed ${chosen() || "contract"}`}</FieldLabel>
              <Inline gap={1} align="center">
                <Input
                  id={joinId}
                  size="sm"
                  placeholder="Its address, 64 hex characters"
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
            <Field>
              <FieldLabel for={lookupId}>Look up a contract</FieldLabel>
              <Inline gap={1} align="center">
                <Input
                  id={lookupId}
                  size="sm"
                  placeholder="Its address, 64 hex characters"
                  value={lookupAddress()}
                  onInput={(event: Event) => setLookupAddress((event.currentTarget as HTMLInputElement).value)}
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
                  <ValueInspector aria-label="Contract action" name={now.result.typename} value={inspectJson(now.result)} />
                );
              }}
            </Show>
          </Show>
          <FileDropZone
            multiple
            accept={[".mpir", ".cbor", ".js", ".map", ".json", ".sexp", ".zkir", ".bzkir"]}
            title="Import a compiled contract"
            hint="contract.mpir with its .zkir files, or compactc's index.js (and index.js.map), contract-info.json and typed-ir.sexp to lift here"
            onFiles={(files) => void importArtifact(files)}
          />
        </Stack>
      </PaneSection>
    </Pane>
  );
}
