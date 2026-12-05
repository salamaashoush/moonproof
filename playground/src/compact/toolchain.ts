import type { PlaygroundTemplate } from "@barqjs/arc-playground";
import type { Problem, VirtualFs, VirtualFsTree } from "@barqjs/arc-workbench";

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
  /**
   * What the build wrote into the project besides its contracts, by
   * workspace path: the bindings `[[codegen.targets]]` asks for. Only the
   * files that differ from the workspace's.
   */
  readonly generated: ReadonlyMap<string, string | Uint8Array>;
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
 * reads files only from its workspace, writes back what `build` generated
 * and loads the contracts it answers into the simulator; `linuxToolchain` (`../linux/toolchain.ts`) is the one it uses.
 */
export interface CompactToolchain {
  readonly templates: readonly ToolchainTemplate[];
  scaffold(template: string, name: string): Promise<{ files: VirtualFsTree; entry?: string }>;
  build(fs: VirtualFs): Promise<BuildResult>;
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
