/**
 * CLI proving provider — shells out to the `moonproof` binary's
 * `prove preimage --wire` and `prove check --wire` subcommands.
 *
 * Mirrors the {@link ProvingProvider} surface so it's a drop-in for
 * `httpClientProvingProvider` / `localProvingProvider`. Unlike the
 * HTTP provider it needs no running server, and unlike the local
 * provider it doesn't have to link the native NAPI prover into the
 * host process.
 *
 * Best fit:
 * - CI/build pipelines that already have the `moonproof` binary on PATH
 *   and want one-shot proving without standing up a server.
 * - Lambda / serverless / browser-extension contexts where the NAPI
 *   prover can't load.
 * - dev-loop debug runs where the operator wants the same code path
 *   the CLI uses, byte-for-byte.
 *
 * For every prove / check call this provider:
 * 1. Builds the same wire payload `createProvingPayload` /
 *    `createCheckPayload` produce — the bytes the HTTP `/prove` /
 *    `/check` endpoints accept.
 * 2. Spawns `moonproof prove preimage --wire - --out -` (or
 *    `--check --wire - --json`), pipes the payload to stdin, reads
 *    the response from stdout. Exit code != 0 → throws with stderr.
 *
 * Per-call overhead is one process spawn (~10-30 ms on Linux), so
 * heavy proving sessions should prefer `LocalProofProvider` (no
 * spawn) or `HttpProofProvider` (one process, many calls).
 */

import { spawn } from "node:child_process";
import {
  createProvingPayload,
  createCheckPayload,
  parseCheckResult,
} from "@midnight-ntwrk/ledger-v8";
import type { ProvingKeyMaterial } from "@midnight-ntwrk/ledger-v8";
import type {
  ProvingProvider,
  ProvingProviderConfig,
  ProofProvider,
} from "./types.js";
import type { ZKConfigProviderLike } from "./http-provider.js";
import { createProofProvider } from "./proof-provider.js";

const DEFAULT_TIMEOUT = 300_000;
const DEFAULT_BIN = "moonproof";

export interface CliProofProviderOptions extends ProvingProviderConfig {
  /** ZK config provider for resolving circuit proving keys. */
  zkConfigProvider?: ZKConfigProviderLike;
  /**
   * Path to the `moonproof` binary. Defaults to `"moonproof"` —
   * resolved via PATH. Use an absolute path in CI to pin the version.
   */
  binPath?: string;
  /**
   * Extra arguments injected before the subcommand. Useful for
   * `--verbose`, `--no-keychain`, or pointing at a non-default config
   * via `MOONPROOF_CONFIG` env-var equivalents. Pass things like
   * `["--quiet"]` to suppress the per-call timing log on stderr.
   */
  globalArgs?: string[];
  /**
   * Override `--concurrency` for `prove preimage`. Defaults to the
   * binary's own choice (usually `num_cpus`).
   */
  concurrency?: number;
}

/**
 * Proving provider that shells out to the `moonproof` CLI binary.
 *
 * @example
 * ```ts
 * import { CliProofProvider } from "@moonproof/sdk";
 *
 * const provider = new CliProofProvider({
 *   binPath: "moonproof",            // or absolute path in CI
 *   zkConfigProvider,
 * });
 * const proof = await provider.prove(serializedPreimage, "my-circuit");
 * ```
 */
export class CliProofProvider implements ProvingProvider {
  private readonly binPath: string;
  private readonly globalArgs: string[];
  private readonly timeout: number;
  private readonly zkConfigProvider?: ZKConfigProviderLike;
  private readonly concurrency?: number;

  constructor(options: CliProofProviderOptions = {}) {
    this.binPath = options.binPath ?? DEFAULT_BIN;
    this.globalArgs = options.globalArgs ?? [];
    this.timeout = options.timeout ?? DEFAULT_TIMEOUT;
    this.zkConfigProvider = options.zkConfigProvider;
    this.concurrency = options.concurrency;
  }

  withTimeout(timeoutMs: number): CliProofProvider {
    return new CliProofProvider({
      binPath: this.binPath,
      globalArgs: this.globalArgs,
      timeout: timeoutMs,
      zkConfigProvider: this.zkConfigProvider,
      concurrency: this.concurrency,
    });
  }

  async prove(
    serializedPreimage: Uint8Array,
    keyLocation: string,
    overwriteBindingInput?: bigint,
  ): Promise<Uint8Array> {
    const keyMaterial = await this.getKeyMaterial(keyLocation);
    const payload = createProvingPayload(
      serializedPreimage,
      overwriteBindingInput,
      keyMaterial,
    );
    const args = [
      ...this.globalArgs,
      "prove",
      "preimage",
      "--wire",
      "-",
      "--out",
      "-",
    ];
    if (this.concurrency !== undefined) {
      args.push("--concurrency", String(this.concurrency));
    }
    return this.run(args, payload);
  }

  async check(
    serializedPreimage: Uint8Array,
    keyLocation: string,
  ): Promise<(bigint | undefined)[]> {
    const keyMaterial = await this.getKeyMaterial(keyLocation);
    const ir = keyMaterial?.ir;
    const payload = createCheckPayload(serializedPreimage, ir);
    const args = [...this.globalArgs, "prove", "check", "--wire", "-"];
    // `prove check` prints a small JSON status line; for now we treat
    // any 0-exit as a successful pre-check and return an empty
    // pi-skip vector. Mirrors the HTTP /check handler's "success
    // means consistent" semantics for CLI use; downstream code that
    // needs the pi-skip vector should call HTTP /check or local check.
    await this.run(args, payload);
    void parseCheckResult; // reserved for when CLI emits the binary tagged Vec<Option<u64>>
    return [];
  }

  private async getKeyMaterial(
    keyLocation: string,
  ): Promise<ProvingKeyMaterial | undefined> {
    if (!this.zkConfigProvider) return undefined;
    try {
      const zkConfig = await this.zkConfigProvider.get(keyLocation);
      return {
        proverKey: zkConfig.proverKey,
        verifierKey: zkConfig.verifierKey,
        ir: zkConfig.zkir,
      };
    } catch {
      return undefined;
    }
  }

  private run(args: string[], stdinBytes: Uint8Array): Promise<Uint8Array> {
    return new Promise((resolve, reject) => {
      const child = spawn(this.binPath, args, {
        stdio: ["pipe", "pipe", "pipe"],
      });
      const stdoutChunks: Buffer[] = [];
      const stderrChunks: Buffer[] = [];
      let settled = false;

      const timer = setTimeout(() => {
        if (settled) return;
        settled = true;
        try {
          child.kill("SIGKILL");
        } catch {
          /* ignore */
        }
        reject(
          new Error(
            `moonproof ${args.join(" ")} timed out after ${this.timeout}ms`,
          ),
        );
      }, this.timeout);

      child.stdout.on("data", (b: Buffer) => stdoutChunks.push(b));
      child.stderr.on("data", (b: Buffer) => stderrChunks.push(b));

      child.on("error", (err: Error) => {
        if (settled) return;
        settled = true;
        clearTimeout(timer);
        reject(
          new Error(
            `failed to spawn ${this.binPath}: ${err.message} (set CliProofProviderOptions.binPath?)`,
          ),
        );
      });

      child.on("close", (code) => {
        if (settled) return;
        settled = true;
        clearTimeout(timer);
        if (code !== 0) {
          const stderr = Buffer.concat(stderrChunks).toString("utf8");
          reject(
            new Error(
              `moonproof ${args.join(" ")} exited with code ${code}: ${stderr.trim()}`,
            ),
          );
          return;
        }
        resolve(new Uint8Array(Buffer.concat(stdoutChunks)));
      });

      child.stdin.write(Buffer.from(stdinBytes));
      child.stdin.end();
    });
  }
}

// =============================================================================
// Drop-in factory functions
// =============================================================================

/**
 * Create a circuit-level {@link ProvingProvider} that shells out to
 * the `moonproof` CLI binary.
 *
 * @example
 * ```ts
 * import { cliProvingProvider } from "@moonproof/sdk";
 *
 * const proving = cliProvingProvider(zkConfigProvider, {
 *   binPath: "moonproof",
 * });
 * ```
 */
export function cliProvingProvider(
  zkConfigProvider?: ZKConfigProviderLike,
  options: Omit<CliProofProviderOptions, "zkConfigProvider"> = {},
): ProvingProvider {
  return new CliProofProvider({ ...options, zkConfigProvider });
}

/**
 * Create a transaction-level {@link ProofProvider} that shells out to
 * the `moonproof` CLI binary.
 *
 * @example
 * ```ts
 * import { cliProofProvider } from "@moonproof/sdk";
 *
 * const proofProvider = cliProofProvider(zkConfigProvider, {
 *   binPath: "/usr/local/bin/moonproof",
 * });
 * const provenTx = await proofProvider.proveTx(unprovenTx);
 * ```
 */
export function cliProofProvider(
  zkConfigProvider?: ZKConfigProviderLike,
  options: Omit<CliProofProviderOptions, "zkConfigProvider"> = {},
): ProofProvider {
  const provingProvider = cliProvingProvider(zkConfigProvider, options);
  return createProofProvider(provingProvider);
}
