/**
 * A Linux machine running the real moonproof CLI and the official
 * compactc, on unkernel: Linux compiled to WebAssembly, with aarch64 user
 * programs emulated and JIT-compiled. It boots the Alpine image and mounts
 * the read-only toolchain disk (`bun run linux:image`) at `/opt/moonproof`.
 *
 * Projects live in the guest's own file system, and files cross as tar
 * streams over `exec`. A host mount would be simpler but is not coherent:
 * the guest reuses what it looked up on a 9p mount for up to a second, so a
 * build right after an edit would compile the source as it was.
 *
 * Nothing here is tied to a UI or to a browser: the same machine runs in
 * a page (HTTP disks, a Web Worker) and under Node (file disks), which is
 * how `scripts/linux-smoke.ts` checks it.
 */
import { createKernel } from "unkernel";
import type { BootProgress, DiskSpec, KernelHandle } from "unkernel";

import { LspConnection } from "./lsp.ts";
import { pack, unpack } from "./tar.ts";

/** `manifest.json`, written beside the images by the image build. */
export interface LinuxManifest {
  distro: { file: string; size: number; sha256: string };
  toolchain: { file: string; size: number; sha256: string; label: string };
  moonproof: string;
  compactc: string;
  triple: string;
}

/** Where the machine's two images come from. */
export interface MachineImages {
  /** The root image: a URL in a browser, a path under Node. */
  distro: string;
  /** The toolchain disk, as unkernel builds it in its worker. */
  toolchain: DiskSpec;
  manifest: LinuxManifest;
}

/** The images published under `base` (the page's `/linux/`). */
export async function httpImages(base: URL): Promise<MachineImages> {
  const res = await fetch(new URL("manifest.json", base));
  if (!res.ok) {
    throw new Error(
      `No Linux images at ${base.pathname} (${res.status} ${res.statusText}): build them with \`bun run linux:image\`.`,
    );
  }
  const manifest = (await res.json()) as LinuxManifest;
  return {
    distro: new URL(manifest.distro.file, base).href,
    toolchain: { kind: "http", url: new URL(manifest.toolchain.file, base).href },
    manifest,
  };
}

export interface BootOptions {
  images: MachineImages;
  memoryMiB?: number;
  /** Run the kernel in a worker (the default). */
  worker?: boolean;
  onProgress?: (progress: BootProgress) => void;
  log?: (message: string) => void;
}

/** What one `moonproof` run printed and how it ended. */
export interface RunResult {
  exitCode: number;
  stdout: string;
  stderr: string;
}

/** A `--json` command's structured answer, when it printed one. */
export interface JsonRunResult<T = unknown> extends RunResult {
  json: T | undefined;
}

/** A contract as a build left it: `contract.mpir` and each circuit's ZKIR. */
export interface BuiltOutput {
  name: string;
  mpir: Uint8Array;
  zkir: Record<string, string>;
}

const WORKSPACE = "/home/user/workspace";
/**
 * The project the playground edits, at the path its editor's URIs name
 * (`file:///workspace/…`), so the language server reads the same files
 * the editor shows.
 */
export const PLAYGROUND_PROJECT = "/workspace";
const TOOLCHAIN = "/opt/moonproof";
const MAX_OUTPUT = 256 * 2 ** 20;
const decoder = new TextDecoder();

export class MoonproofMachine {
  private readonly kernel: KernelHandle;
  readonly manifest: LinuxManifest;

  private constructor(kernel: KernelHandle, manifest: LinuxManifest) {
    this.kernel = kernel;
    this.manifest = manifest;
  }

  /** Boot, mount the toolchain, and check that moonproof runs. */
  static async boot(opts: BootOptions): Promise<MoonproofMachine> {
    const kernel = await createKernel({
      distro: opts.images.distro,
      disks: [opts.images.toolchain],
      memoryMiB: opts.memoryMiB ?? 1024,
      worker: opts.worker ?? true,
      onProgress: opts.onProgress,
      log: opts.log,
    });
    const machine = new MoonproofMachine(kernel, opts.images.manifest);
    const label = opts.images.manifest.toolchain.label;
    await machine.sh(
      `mkdir -p ${TOOLCHAIN} && mount -o ro "$(findfs LABEL=${label})" ${TOOLCHAIN}`,
      "mounting the moonproof toolchain",
      { user: "root" },
    );
    await machine.sh(`mkdir -p ${WORKSPACE}`, "making the workspace");
    await machine.sh(
      `mkdir -p ${PLAYGROUND_PROJECT} && chown user:user ${PLAYGROUND_PROJECT}`,
      "making the playground's project folder",
      { user: "root" },
    );
    const version = await machine.moonproof(["--version"]);
    if (version.exitCode !== 0) {
      throw new Error(`moonproof does not run in the guest: ${version.stderr || version.stdout}`);
    }
    return machine;
  }

  /** The guest folder of the project `name`. */
  projectDir(name: string): string {
    return `${WORKSPACE}/${name}`;
  }

  private async sh(script: string, doing: string, opts: { user?: string; input?: Uint8Array } = {}): Promise<void> {
    const r = await this.kernel.exec("sh", ["-c", script], { ...opts, maxBuffer: MAX_OUTPUT });
    if (r.exitCode !== 0) throw new Error(`${doing}: ${String(r.stderr).trim() || `exit ${r.exitCode}`}`);
  }

  /** The environment every moonproof run gets. */
  private env(): Record<string, string> {
    return {
      PATH: `${TOOLCHAIN}/bin:/usr/local/bin:/usr/bin:/bin:/usr/local/sbin:/usr/sbin:/sbin`,
      COMPACT_DIR: `${TOOLCHAIN}/compact`,
      NO_COLOR: "1",
    };
  }

  /** Run `moonproof <args>` in `cwd`. */
  async moonproof(args: string[], cwd = WORKSPACE): Promise<RunResult> {
    const r = await this.kernel.exec("moonproof", args, {
      cwd,
      env: this.env(),
      timeout: 600_000,
      maxBuffer: MAX_OUTPUT,
    });
    return { exitCode: r.exitCode ?? -1, stdout: String(r.stdout), stderr: String(r.stderr) };
  }

  /** Run a moonproof command with `--json` and parse its answer. */
  async moonproofJson<T = unknown>(args: string[], cwd = WORKSPACE): Promise<JsonRunResult<T>> {
    const r = await this.moonproof(["--json", ...args], cwd);
    let json: T | undefined;
    try {
      json = r.stdout.trim() ? (JSON.parse(r.stdout) as T) : undefined;
    } catch {
      json = undefined;
    }
    return { ...r, json };
  }

  /** Write `files` (paths relative to `dir`) into the guest, making `dir` and the folders they need. */
  async writeFiles(dir: string, files: Iterable<readonly [string, Uint8Array]>): Promise<void> {
    // -m: a file's mtime is when it lands, at the guest's full resolution, so
    // moonproof's staleness check sees an edit made within the same second
    // as the last build.
    const q = quote(dir);
    await this.sh(`mkdir -p ${q} && tar -x -m -o -f - -C ${q}`, `writing into ${dir}`, { input: pack(files) });
  }

  /** Remove `paths` (relative to `dir`). */
  async removeFiles(dir: string, paths: readonly string[]): Promise<void> {
    if (paths.length === 0) return;
    await this.sh(`cd ${quote(dir)} && rm -f -- ${paths.map(quote).join(" ")}`, `removing files in ${dir}`);
  }

  /** Remove `dir` and everything in it. */
  async removeDir(dir: string): Promise<void> {
    await this.sh(`rm -rf -- ${quote(dir)}`, `removing ${dir}`);
  }

  /** The files under `dir` (relative paths), leaving out `node_modules`. */
  async readFiles(dir: string, paths: readonly string[] = ["."]): Promise<Map<string, Uint8Array>> {
    const r = await this.kernel.exec(
      "tar",
      ["-c", "-f", "-", "--exclude", "node_modules", "-C", dir, "--", ...paths],
      { encoding: "buffer", maxBuffer: MAX_OUTPUT },
    );
    if (r.exitCode !== 0) throw new Error(`reading ${dir}: ${decoder.decode(r.stderr).trim()}`);
    return unpack(r.stdout);
  }

  /** Scaffold the project `name` in `dir` from a bundled template; packages stay uninstalled. */
  init(dir: string, name: string, template: string, language = "typescript"): Promise<JsonRunResult> {
    return this.sh(`mkdir -p ${quote(dir)}`, `making ${dir}`).then(() =>
      this.moonproofJson(["init", name, "--language", language, "--template", template, "--offline"], dir),
    );
  }

  /** Compile and generate bindings; `skipZk` leaves proving keys out. */
  build(dir: string, { skipZk = true }: { skipZk?: boolean } = {}): Promise<JsonRunResult> {
    const args = ["build", "--no-cargo"];
    if (skipZk) args.push("--skip-zk");
    return this.moonproofJson(args, dir);
  }

  check(dir: string): Promise<JsonRunResult> {
    return this.moonproofJson(["check"], dir);
  }

  audit(dir: string): Promise<JsonRunResult> {
    return this.moonproofJson(["audit"], dir);
  }

  /** Every contract a build left under `dir`: each `contract.mpir` with the `zkir/` beside it. */
  async builtContracts(dir: string): Promise<BuiltOutput[]> {
    const found = await this.kernel.exec(
      "find",
      [".", "-name", "node_modules", "-prune", "-o", "-name", "contract.mpir", "-print"],
      { cwd: dir, maxBuffer: MAX_OUTPUT },
    );
    if (found.exitCode !== 0) throw new Error(`finding builds in ${dir}: ${String(found.stderr).trim()}`);
    const outDirs = String(found.stdout)
      .split("\n")
      .filter(Boolean)
      .map((p) => p.replace(/^\.\//, "").replace(/\/contract\.mpir$/, ""));
    if (outDirs.length === 0) return [];
    const files = await this.readFiles(
      dir,
      outDirs.flatMap((d) => [`${d}/contract.mpir`, `${d}/zkir`]),
    );
    return outDirs.map((d) => {
      const zkir: Record<string, string> = {};
      for (const [path, bytes] of files) {
        const m = path.startsWith(`${d}/zkir/`) ? /([^/]+)\.zkir$/.exec(path) : null;
        if (m?.[1] !== undefined) zkir[m[1]] = decoder.decode(bytes);
      }
      const mpir = files.get(`${d}/contract.mpir`);
      if (mpir === undefined) throw new Error(`${d}/contract.mpir vanished while it was read`);
      return { name: d.split("/").pop() ?? d, mpir, zkir };
    });
  }

  /** `moonproof lsp` in `dir`, as the streams of its stdio; the caller initializes it. */
  async languageServerStreams(
    dir: string,
  ): Promise<{ readable: ReadableStream<Uint8Array>; writable: WritableStream<Uint8Array> }> {
    const proc = await this.kernel.spawn("moonproof", ["lsp"], { pty: false, cwd: dir, env: this.env() });
    return { readable: proc.stdout, writable: proc.stdin as WritableStream<Uint8Array> };
  }

  /** `moonproof lsp` in `dir`, initialized. */
  async languageServer(dir: string): Promise<LspConnection> {
    const { readable, writable } = await this.languageServerStreams(dir);
    const connection = new LspConnection(writable, readable);
    await connection.request("initialize", {
      processId: null,
      rootUri: `file://${dir}`,
      capabilities: {},
    });
    await connection.notify("initialized", {});
    return connection;
  }

  /** Power the machine off. */
  async shutdown(): Promise<void> {
    await this.kernel.exec("poweroff", [], { user: "root" }).catch(() => {});
    await this.kernel.exited;
  }
}

/** `value` as one shell word. */
function quote(value: string): string {
  return `'${value.replace(/'/g, `'\\''`)}'`;
}
