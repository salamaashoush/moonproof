/**
 * A Linux machine running the real moonproof CLI and the official
 * compactc, on unkernel: Linux compiled to WebAssembly, with aarch64 user
 * programs emulated and JIT-compiled. It boots the Alpine image, mounts the
 * read-only toolchain disk (`bun run linux:image`) at `/opt/moonproof`, and
 * sees the project tree the host owns at `/workspace`.
 *
 * Nothing here is tied to a UI or to a browser: the same machine runs in
 * a page (HTTP disks, a Web Worker) and under Node (file disks), which is
 * how `scripts/linux-smoke.ts` checks it.
 */
import { createKernel, MemoryFs } from "unkernel";
import type { BootProgress, DiskSpec, KernelHandle } from "unkernel";

import { LspConnection } from "./lsp.ts";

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
  if (!res.ok) throw new Error(`fetching the Linux image manifest: ${res.status} ${res.statusText}`);
  const manifest = (await res.json()) as LinuxManifest;
  return {
    distro: new URL(manifest.distro.file, base).href,
    toolchain: { kind: "http", url: new URL(manifest.toolchain.file, base).href },
    manifest,
  };
}

export interface BootOptions {
  images: MachineImages;
  /** The project tree the host owns, mounted read-write at `/workspace`. */
  workspace?: MemoryFs;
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

/** A build's, or any `--json` command's, structured answer. */
export interface JsonRunResult<T = unknown> extends RunResult {
  json: T | undefined;
}

const WORKSPACE = "/workspace";
const TOOLCHAIN = "/opt/moonproof";

export class MoonproofMachine {
  private readonly kernel: KernelHandle;
  readonly workspace: MemoryFs;
  readonly manifest: LinuxManifest;

  private constructor(kernel: KernelHandle, workspace: MemoryFs, manifest: LinuxManifest) {
    this.kernel = kernel;
    this.workspace = workspace;
    this.manifest = manifest;
  }

  /** Boot, mount the toolchain, and check that moonproof runs. */
  static async boot(opts: BootOptions): Promise<MoonproofMachine> {
    const workspace = opts.workspace ?? new MemoryFs();
    const kernel = await createKernel({
      distro: opts.images.distro,
      disks: [opts.images.toolchain],
      mounts: { [WORKSPACE]: workspace },
      memoryMiB: opts.memoryMiB ?? 1024,
      worker: opts.worker ?? true,
      onProgress: opts.onProgress,
      log: opts.log,
    });
    const machine = new MoonproofMachine(kernel, workspace, opts.images.manifest);
    await machine.mountToolchain(opts.images.manifest.toolchain.label);
    const version = await machine.moonproof(["--version"]);
    if (version.exitCode !== 0) {
      throw new Error(`moonproof does not run in the guest: ${version.stderr || version.stdout}`);
    }
    return machine;
  }

  /** The toolchain disk, found by its label, mounted read-only. */
  private async mountToolchain(label: string): Promise<void> {
    const r = await this.kernel.exec(
      "sh",
      ["-c", `mkdir -p ${TOOLCHAIN} && mount -o ro "$(findfs LABEL=${label})" ${TOOLCHAIN}`],
      { user: "root" },
    );
    if (r.exitCode !== 0) throw new Error(`mounting the moonproof toolchain: ${r.stderr}`);
  }

  /** The environment every moonproof run gets. */
  private env(): Record<string, string> {
    return {
      PATH: `${TOOLCHAIN}/bin:/usr/local/bin:/usr/bin:/bin:/usr/local/sbin:/usr/sbin:/sbin`,
      COMPACT_DIR: `${TOOLCHAIN}/compact`,
      NO_COLOR: "1",
    };
  }

  /** Run `moonproof <args>` in `cwd` (a path under `/workspace`). */
  async moonproof(args: string[], cwd = WORKSPACE): Promise<RunResult> {
    const r = await this.kernel.exec("moonproof", args, { cwd, env: this.env(), timeout: 600_000 });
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

  /** The guest path of the project `name`. */
  projectDir(name: string): string {
    return `${WORKSPACE}/${name}`;
  }

  /** Scaffold a project from a bundled template; packages stay uninstalled. */
  init(name: string, language = "typescript", template = "counter"): Promise<JsonRunResult> {
    return this.moonproofJson(["init", name, "--language", language, "--template", template, "--offline"]);
  }

  /** Compile and generate bindings; `skipZk` leaves proving keys out. */
  build(project: string, { skipZk = true }: { skipZk?: boolean } = {}): Promise<JsonRunResult> {
    const args = ["build", "--no-cargo"];
    if (skipZk) args.push("--skip-zk");
    return this.moonproofJson(args, this.projectDir(project));
  }

  check(project: string): Promise<JsonRunResult> {
    return this.moonproofJson(["check"], this.projectDir(project));
  }

  audit(project: string): Promise<JsonRunResult> {
    return this.moonproofJson(["audit"], this.projectDir(project));
  }

  /** A built contract's `contract.mpir`, read from the workspace. */
  mpir(project: string, contract: string): Uint8Array {
    return this.workspace.readFile(`/${project}/managed/${contract}/contract.mpir`);
  }

  /** `moonproof lsp` for the project, initialized. */
  async languageServer(project: string): Promise<LspConnection> {
    const cwd = this.projectDir(project);
    const proc = await this.kernel.spawn("moonproof", ["lsp"], { pty: false, cwd, env: this.env() });
    const connection = new LspConnection(proc.stdin as WritableStream<Uint8Array>, proc.stdout);
    await connection.request("initialize", {
      processId: null,
      rootUri: `file://${cwd}`,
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
