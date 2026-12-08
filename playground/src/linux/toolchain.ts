import { type Problem, type VirtualFs, treeOfPaths } from "@barqjs/arc-workbench";

import type { BuildResult, BuiltContract, CompactToolchain } from "../compact/toolchain.ts";
import { type MachineImages, MoonproofMachine, PLAYGROUND_PROJECT, type RunResult } from "./machine.ts";

/** The playground's templates, by the `moonproof init` template each makes. */
const TEMPLATES = [
  {
    id: "contract",
    cli: "counter",
    label: "Counter contract",
    description: "A Compact counter with its @moonproof/test suite, as `moonproof init` makes it.",
  },
  {
    id: "dapp",
    cli: "react",
    label: "Counter dApp",
    description: "The counter contract, its tests, and a React page in the preview.",
  },
] as const;

const ENTRY = "contracts/counter.compact";

interface Diagnostic {
  file?: string;
  line: number;
  column: number;
  severity: "error" | "warning";
  message: string;
}

interface BuildError {
  error?: { message?: string; causes?: string[]; diagnostics?: Diagnostic[] };
}

interface BuildAnswer {
  generated?: { name: string; path: string }[];
  /** Where the build wrote the `moonproof` and `moonproof/test` types the project's tsconfig maps. */
  types_dir?: string | null;
}

const utf8 = new TextDecoder("utf-8", { fatal: true });

function textOrBytes(bytes: Uint8Array): string | Uint8Array {
  try {
    return utf8.decode(bytes);
  } catch {
    return bytes;
  }
}

function sameBytes(a: Uint8Array | undefined, b: Uint8Array): boolean {
  if (a === undefined || a.length !== b.length) return false;
  for (let i = 0; i < a.length; i++) if (a[i] !== b[i]) return false;
  return true;
}

function base64(bytes: Uint8Array): string {
  let binary = "";
  for (let i = 0; i < bytes.length; i += 0x8000) {
    binary += String.fromCharCode(...bytes.subarray(i, i + 0x8000));
  }
  return btoa(binary);
}

/** A name `moonproof init` takes as a folder and a package name. */
function slug(name: string): string {
  return (
    name
      .toLowerCase()
      .replace(/[^a-z0-9-]+/g, "-")
      .replace(/^-+|-+$/g, "") || "project"
  );
}

/** The JSON envelope a failed `--json` command ends its stderr with. */
function failure(stderr: string): BuildError | undefined {
  const start = stderr.search(/^\{/m);
  if (start < 0) return undefined;
  try {
    return JSON.parse(stderr.slice(start)) as BuildError;
  } catch {
    return undefined;
  }
}

/** compactc's warnings on a build that succeeded, one `--vscode` line each. */
function warnings(stderr: string): Diagnostic[] {
  const out: Diagnostic[] = [];
  for (const m of stderr.matchAll(/^Warning: (.*?) line (\d+) char (\d+): (.*)$/gm)) {
    out.push({ file: m[1], line: Number(m[2]), column: Number(m[3]), severity: "warning", message: m[4] ?? "" });
  }
  return out;
}

/**
 * The real toolchain: `moonproof` and the official compactc in a Linux
 * machine in the page (`./machine.ts`), booted at the first scaffold or
 * build from the images `images` finds. A build copies the workspace's
 * changes into the guest, runs `moonproof build --skip-zk`, and answers
 * with every contract the project declares, or compactc's diagnostics.
 */
export interface LinuxToolchain extends CompactToolchain {
  /**
   * `moonproof lsp` over the workspace, as the streams of its stdio, with
   * the workspace's files copied into the guest first. The editor's
   * `file:///workspace/…` URIs name those files; the client initializes it.
   */
  languageStreams(
    fs: VirtualFs,
  ): Promise<{ readable: ReadableStream<Uint8Array>; writable: WritableStream<Uint8Array> }>;
  /**
   * Runs an arbitrary `moonproof <args>` command inside the guest over the
   * current workspace files, returning its exit code and raw stdout/stderr.
   */
  exec(fs: VirtualFs, args: readonly string[]): Promise<RunResult>;
}

export function linuxToolchain(images: () => Promise<MachineImages>): LinuxToolchain {
  let booting: Promise<MoonproofMachine> | undefined;
  /** What the guest's project folder holds, by path, as last written. */
  let synced = new Map<string, Uint8Array>();
  let scaffolds = 0;

  function machine(): Promise<MoonproofMachine> {
    booting ??= images()
      .then((found) => MoonproofMachine.boot({ images: found }))
      .then((booted) => {
        synced = new Map();
        return booted;
      })
      .catch((err: unknown) => {
        booting = undefined;
        throw err;
      });
    return booting;
  }

  /** Bring the guest's project folder to the workspace's files. */
  async function sync(m: MoonproofMachine, dir: string, fs: VirtualFs): Promise<void> {
    const current = new Map<string, Uint8Array>();
    for (const path of fs.files()) {
      const bytes = fs.readBytes(path);
      if (bytes !== undefined) current.set(path, bytes);
    }
    const changed = [...current].filter(([path, bytes]) => !sameBytes(synced.get(path), bytes));
    const removed = [...synced.keys()].filter((path) => !current.has(path));
    await m.removeFiles(dir, removed);
    if (changed.length > 0) await m.writeFiles(dir, changed);
    synced = current;
  }

  /** A diagnostic's file as a workspace path: relative to the project, or the one file of that name. */
  function workspacePath(fs: VirtualFs, dir: string, file: string | undefined): string {
    if (file === undefined) return "moonproof.toml";
    const relative = file.startsWith(`${dir}/`) ? file.slice(dir.length + 1) : file;
    if (fs.exists(relative)) return relative;
    return fs.files().find((path) => path.endsWith(`/${relative}`)) ?? relative;
  }

  /**
   * The folders the build wrote into, read back from the files it names
   * (a folder ends in `/`): every file in them that the workspace does not
   * already hold as it is. The guest's folder holds them now, so the next
   * sync does not write them back.
   */
  async function generatedFiles(
    m: MoonproofMachine,
    dir: string,
    fs: VirtualFs,
    written: readonly string[],
  ): Promise<Map<string, string | Uint8Array>> {
    const folders = new Set<string>();
    for (const path of written) {
      const relative = path.startsWith(`${dir}/`) ? path.slice(dir.length + 1) : undefined;
      const folder = relative?.includes("/") ? relative.slice(0, relative.lastIndexOf("/")) : undefined;
      if (folder !== undefined) folders.add(folder);
    }
    const out = new Map<string, string | Uint8Array>();
    if (folders.size === 0) return out;
    for (const [path, bytes] of await m.readFiles(dir, [...folders])) {
      synced.set(path, bytes);
      if (!sameBytes(fs.readBytes(path), bytes)) out.set(path, textOrBytes(bytes));
    }
    return out;
  }

  function problem(fs: VirtualFs, dir: string, d: Diagnostic, index: number): Problem {
    return {
      id: `compactc:${index}`,
      severity: d.severity,
      source: "compactc",
      message: d.message,
      location: { uri: workspacePath(fs, dir, d.file), line: d.line, column: d.column },
    };
  }

  return {
    templates: TEMPLATES.map(({ id, label, description }) => ({ id, label, description })),

    async scaffold(template, name) {
      const chosen = TEMPLATES.find((one) => one.id === template);
      if (chosen === undefined) throw new Error(`No template ${template}.`);
      const m = await machine();
      const dir = `/tmp/scaffold-${++scaffolds}`;
      const project = slug(name);
      try {
        const made = await m.init(dir, project, chosen.cli);
        if (made.exitCode !== 0) {
          throw new Error(failure(made.stderr)?.error?.message ?? (made.stderr.trim() || "moonproof init failed"));
        }
        const files = await m.readFiles(`${dir}/${project}`);
        const tree = treeOfPaths([...files].map(([path, bytes]) => [path, textOrBytes(bytes)] as const));
        return { files: tree, entry: files.has(ENTRY) ? ENTRY : undefined };
      } finally {
        await m.removeDir(dir);
      }
    },

    async languageStreams(fs) {
      const m = await machine();
      await sync(m, PLAYGROUND_PROJECT, fs);
      return m.languageServerStreams(PLAYGROUND_PROJECT);
    },

    async exec(fs, args) {
      const m = await machine();
      await sync(m, PLAYGROUND_PROJECT, fs);
      return m.moonproof([...args], PLAYGROUND_PROJECT);
    },

    async build(fs): Promise<BuildResult> {
      const m = await machine();
      const dir = PLAYGROUND_PROJECT;
      await sync(m, dir, fs);
      const built = await m.build(dir);
      if (built.exitCode !== 0) {
        const error = failure(built.stderr)?.error;
        const diagnostics = error?.diagnostics ?? [];
        const problems =
          diagnostics.length > 0
            ? diagnostics.map((d, i) => problem(fs, dir, d, i))
            : [
                problem(
                  fs,
                  dir,
                  {
                    line: 1,
                    column: 1,
                    severity: "error",
                    message: [error?.message, ...(error?.causes ?? [])].filter(Boolean).join(": ") ||
                      built.stderr.trim() ||
                      `moonproof build exited with ${built.exitCode}`,
                  },
                  0,
                ),
              ];
        return { contracts: [], problems, generated: new Map() };
      }
      // The project's own contracts: a folder left by an earlier project
      // in the same guest folder is not one of them.
      const json = built.json as BuildAnswer | undefined;
      const answer = json?.generated ?? [];
      const declared = new Set(answer.map((one) => one.name));
      const contracts: BuiltContract[] = (await m.builtContracts(dir))
        .filter((one) => declared.has(one.name))
        .map((one) => ({ name: one.name, mpir: base64(one.mpir), zkir: one.zkir }));
      return {
        contracts,
        problems: warnings(built.stderr).map((d, i) => problem(fs, dir, d, i)),
        generated: await generatedFiles(m, dir, fs, [
          ...answer.map((one) => one.path),
          ...(json?.types_dir
            ? [`${json.types_dir.startsWith("/") ? json.types_dir : `${dir}/${json.types_dir}`}/`]
            : []),
        ]),
      };
    },
  };
}
