import type { PlaygroundTemplate } from "@barqjs/arc-playground";
import { type Problem, type VirtualFs, type VirtualFsTree, treeOfPaths } from "@barqjs/arc-workbench";

import { BUNDLED_CONTRACTS } from "../examples/bundled-artifacts.ts";
import { EXAMPLES } from "../examples/index.ts";
import { contractNameFromPath } from "./workspace.ts";

/** A contract as the simulator loads it: its `contract.mpir` and each circuit's ZKIR. */
export interface BuiltContract {
  readonly name: string;
  /** `contract.mpir`, base64. */
  readonly mpir: string;
  /** Each circuit's ZKIR, by circuit name. */
  readonly zkir: Readonly<Record<string, string>>;
}

export interface BuildResult {
  readonly contracts: readonly BuiltContract[];
  readonly problems: readonly Problem[];
}

/** A project `moonproof init` makes. */
export interface ToolchainTemplate {
  /** Apart from every example's id: the projects dialog lists both under one set of ids. */
  readonly id: string;
  readonly label: string;
  readonly description: string;
}

/**
 * What builds a project's contracts and makes new projects. The playground
 * reads files only from its workspace and loads what `build` answers into the
 * simulator, so a toolchain that compiles Compact for real (the moonproof CLI
 * in Linux) replaces this one without another path beside it.
 */
export interface CompactToolchain {
  readonly templates: readonly ToolchainTemplate[];
  scaffold(template: string, name: string): Promise<{ files: VirtualFsTree; entry?: string }>;
  build(fs: VirtualFs): Promise<BuildResult>;
}

const COUNTER = EXAMPLES.find((one) => one.id === "counter");

/** The counter example's files: the whole dApp, or the contract and its tests alone. */
function counterFiles(withApp: boolean): VirtualFsTree {
  const files = Object.entries(COUNTER?.files ?? {}).filter(
    ([path]) => withApp || path.startsWith("contracts/") || path.startsWith("tests/") || path === "moonproof.toml",
  );
  return treeOfPaths(files);
}

const STARTERS: Readonly<Record<string, () => VirtualFsTree>> = {
  contract: () => counterFiles(false),
  dapp: () => counterFiles(true),
};

/**
 * The contracts this build of the playground ships compiled, by the
 * `.compact` file of the same name. It compiles nothing: a contract whose
 * source differs from the shipped one runs as it shipped, and one it does not
 * ship has no build, each said as a problem at its file.
 */
export function bundledToolchain(): CompactToolchain {
  return {
    templates: [
      {
        id: "contract",
        label: "Counter contract",
        description: "A Compact counter with its @moonproof/test suite.",
      },
      {
        id: "dapp",
        label: "Counter dApp",
        description: "The counter contract, its tests, and a React page in the preview.",
      },
    ],
    async scaffold(template) {
      const starter = STARTERS[template];
      if (starter === undefined) throw new Error(`No template ${template}.`);
      return { files: starter(), entry: "contracts/counter.compact" };
    },
    async build(fs) {
      const contracts: BuiltContract[] = [];
      const problems: Problem[] = [];
      for (const path of fs.files()) {
        const name = contractNameFromPath(path);
        if (name === undefined) continue;
        const shipped = BUNDLED_CONTRACTS[name];
        if (shipped === undefined) {
          problems.push({
            id: `build:${path}`,
            severity: "warning",
            source: "build",
            message: `This playground has no build of ${name}: it compiles only the contracts it ships.`,
            location: { uri: path, line: 1 },
          });
          continue;
        }
        if (fs.read(path) !== shipped.compactSource) {
          problems.push({
            id: `build:${path}`,
            severity: "info",
            source: "build",
            message: `${name} runs as it shipped: this playground does not compile the changes to it.`,
            location: { uri: path, line: 1 },
          });
        }
        contracts.push({ name, mpir: shipped.cborBase64, zkir: shipped.zkir });
      }
      return { contracts, problems };
    },
  };
}

/** The toolchain's templates as the projects dialog offers them. */
export function playgroundTemplates(toolchain: CompactToolchain): PlaygroundTemplate[] {
  return toolchain.templates.map((one) => ({
    id: one.id,
    label: one.label,
    description: one.description,
    create: (name: string) => toolchain.scaffold(one.id, name),
  }));
}
