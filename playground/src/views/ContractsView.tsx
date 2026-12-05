import { IconButton } from "@barqjs/arc";
import { type CatalogNode, CatalogView, type OpenOptions } from "@barqjs/arc-workbench";
import { Box } from "@barqjs/lucide/icons/box";
import { FileBox } from "@barqjs/lucide/icons/file-box";
import { Folder } from "@barqjs/lucide/icons/folder";
import { Play } from "@barqjs/lucide/icons/play";
import { Rocket } from "@barqjs/lucide/icons/rocket";

import type { CircuitSpec, ContractSurface, DeployedSummary } from "../compact/protocol.ts";

export interface ContractsViewProps {
  readonly compiled: readonly ContractSurface[];
  /** What is deployed on the chosen network. */
  readonly deployed: readonly DeployedSummary[];
  readonly networkLabel: string;
  /** Changes whenever the contracts may have: a deploy, a call, another network. */
  readonly revision: string;
  readonly onOpen: (
    contractName: string,
    address: string | undefined,
    circuit: string | undefined,
    how: OpenOptions,
  ) => void;
  readonly onShowDeploy: () => void;
}

function circuitNodes(parent: string, circuits: readonly CircuitSpec[]): CatalogNode[] {
  return circuits
    .filter((c) => c.exported)
    .map((c) => ({
      id: `${parent}#${c.name}`,
      label: c.name,
      icon: <Play />,
      description: `(${c.arguments.map((a) => a.typeLabel).join(", ")}): ${c.returnType}`,
      keywords: c.arguments.map((a) => a.name),
    }));
}

/** A catalogue node's contract, its address when deployed, and a circuit of it. */
function parse(id: string): { name: string; address: string | undefined; circuit: string | undefined } {
  const [where = "", circuit] = id.split("#");
  const [kind = "", name = "", address] = where.split(":");
  return { name, address: kind === "deployed" ? address : undefined, circuit };
}

/**
 * The Contracts view on `CatalogView`: what is deployed on the network and
 * what the workspace compiled, each opening to its exported circuits.
 */
export function ContractsView(props: ContractsViewProps) {
  async function load(): Promise<CatalogNode[]> {
    const deployed = props.deployed.map((inst): CatalogNode => {
      const id = `deployed:${inst.contractName}:${inst.address}`;
      return {
        id,
        label: inst.contractName,
        icon: <Box />,
        description: `0x${inst.address.slice(0, 8)}…${inst.address.slice(-4)}`,
        end: `${String(inst.callCount)} calls`,
        keywords: [inst.address],
        children: circuitNodes(id, inst.surface.circuits),
      };
    });
    const compiled = props.compiled.map((surface): CatalogNode => {
      const id = `compiled:${surface.name}`;
      return {
        id,
        label: surface.name,
        icon: <FileBox />,
        description: `Compact ${surface.languageVersion}`,
        children: circuitNodes(id, surface.circuits),
      };
    });
    return [
      {
        id: "group:deployed",
        label: `Deployed on ${props.networkLabel}`,
        icon: <Folder />,
        end: String(deployed.length),
        group: true,
        children: deployed,
      },
      {
        id: "group:compiled",
        label: "Compiled",
        icon: <Folder />,
        end: String(compiled.length),
        group: true,
        children: compiled,
      },
    ];
  }

  return (
    <CatalogView
      title="Contracts"
      revision={props.revision}
      load={load}
      onOpen={(id, how) => {
        const { name, address, circuit } = parse(id);
        if (name !== "") props.onOpen(name, address, circuit, how);
      }}
      actions={
        <IconButton label="Deploy a contract" size="xs" variant="ghost" onPress={props.onShowDeploy}>
          <Rocket />
        </IconButton>
      }
    />
  );
}
