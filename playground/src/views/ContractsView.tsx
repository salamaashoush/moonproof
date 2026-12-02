import { Badge, Button, EmptyState, InlineAlert } from "@barqjs/arc";
import { For, Show } from "@barqjs/core";
import { Box } from "@barqjs/lucide/icons/box";
import { Play } from "@barqjs/lucide/icons/play";
import { Shield } from "@barqjs/lucide/icons/shield";

import type { ContractSurface, DeployedSummary } from "../compact/protocol.ts";
import { shell, viewHeader } from "../shell.ts";

export interface ContractsViewProps {
  readonly compiled: readonly ContractSurface[];
  readonly deployed: readonly DeployedSummary[];
  readonly remoteDeployed: readonly DeployedSummary[];
  readonly isRemote?: boolean;
  readonly networkLabel?: string;
  readonly hasLiveWallet?: boolean;
  readonly onInspectContract: (contractName: string, address?: string) => void;
  readonly onQuickDeploy: (contractName: string) => void;
  readonly onAuditContract: (contractName: string) => void;
  readonly onOpenRemoteDeploy?: () => void;
}

export function ContractsView(props: ContractsViewProps) {
  const activeDeployed = () => (props.isRemote ? props.remoteDeployed : props.deployed);

  return (
    <div class={shell.view}>
      <div class={viewHeader.header}>
        <span class={viewHeader.title}>Contracts</span>
      </div>
      <div class={shell.scroll}>
        <Show when={props.isRemote && !props.hasLiveWallet}>
          <div class={shell.section}>
            <InlineAlert tone="info" title={`Remote: ${props.networkLabel ?? "Midnight"}`}>
              Connect your In-App Moonproof Wallet or browser extension to deploy and call real
              contracts on {props.networkLabel ?? "this network"}.
              <Show when={Boolean(props.onOpenRemoteDeploy)}>
                <div style="margin-top:6px;">
                  <Button
                    size="sm"
                    variant="outline"
                    onPress={() => props.onOpenRemoteDeploy?.()}
                  >
                    Open Deploy &amp; Wallet
                  </Button>
                </div>
              </Show>
            </InlineAlert>
          </div>
        </Show>

        <div class={shell.section}>
          <span class={shell.sectionHeading}>
            {props.isRemote
              ? `Live on ${props.networkLabel ?? "Network"}`
              : "Deployed Instances"}{" "}
            ({activeDeployed().length})
          </span>
          <Show
            when={activeDeployed().length > 0}
            fallback={
              <EmptyState
                placement="section"
                icon={<Box />}
                heading={
                  props.isRemote
                    ? `No contracts on ${props.networkLabel ?? "this network"}`
                    : "No deployed contracts"
                }
                description={
                  props.isRemote
                    ? "Deploy a compiled contract below or join an existing contract address in Deploy & Network."
                    : "Deploy a compiled Compact contract to inspect ledger ADTs and invoke circuits."
                }
              />
            }
          >
            <For each={activeDeployed()}>
              {(inst) => (
                <div class={shell.card}>
                  <div class={shell.rowBetween}>
                    <button
                      type="button"
                      class={shell.optionRow}
                      style="padding:2px 4px;"
                      onClick={() => props.onInspectContract(inst.contractName, inst.address)}
                    >
                      <div class={shell.optionText}>
                        <span class={shell.optionTitle}>{inst.contractName}</span>
                        <span class={shell.optionDesc}>
                          0x{inst.address.slice(0, 10)}…{inst.address.slice(-6)}
                        </span>
                      </div>
                    </button>
                    <Badge variant="secondary">{inst.callCount} calls</Badge>
                  </div>
                  <div class={shell.rowWrap}>
                    <span class={shell.optionTag}>
                      {inst.surface.circuits.filter((c) => c.exported).length} circuits
                    </span>
                    <span class={shell.optionTag}>{inst.surface.ledger.length} ledger ADTs</span>
                    <Show when={inst.surface.witnesses.length > 0}>
                      <span class={shell.optionTag}>{inst.surface.witnesses.length} witnesses</span>
                    </Show>
                  </div>
                  <div class={shell.rowWrap}>
                    <Button
                      size="sm"
                      variant="outline"
                      onPress={() => props.onInspectContract(inst.contractName, inst.address)}
                    >
                      <Play size={11} /> Inspect &amp; Call
                    </Button>
                    <Button
                      size="sm"
                      variant="ghost"
                      onPress={() => props.onAuditContract(inst.contractName)}
                    >
                      <Shield size={11} /> Audit
                    </Button>
                  </div>
                </div>
              )}
            </For>
          </Show>
        </div>

        <div class={shell.section}>
          <span class={shell.sectionHeading}>Compiled Artifacts ({props.compiled.length})</span>
          <For each={props.compiled}>
            {(c) => (
              <div class={shell.card}>
                <div class={shell.rowBetween}>
                  <div class={shell.optionText}>
                    <span class={shell.optionTitle}>{c.name}</span>
                    <span class={shell.optionDesc}>
                      Compact {c.languageVersion} · {c.circuits.filter((x) => x.exported).length}{" "}
                      circuits
                    </span>
                  </div>
                  <Button
                    size="sm"
                    variant="outline"
                    disabled={Boolean(props.isRemote && !props.hasLiveWallet)}
                    onPress={() => props.onQuickDeploy(c.name)}
                  >
                    Deploy
                  </Button>
                </div>
                <div class={shell.rowWrap}>
                  <Button
                    size="sm"
                    variant="ghost"
                    onPress={() => props.onInspectContract(c.name)}
                  >
                    Inspect IR &amp; 9-Lang SDK
                  </Button>
                </div>
              </div>
            )}
          </For>
        </div>
      </div>
    </div>
  );
}
