/**
 * HTTP proving provider that connects to a remote Moonproof or Midnight proof server.
 *
 * Compatible with the Midnight proof-server binary protocol,
 * making it interchangeable with `httpClientProvingProvider` from
 * `@midnight-ntwrk/midnight-js-http-client-proof-provider`.
 */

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
import { createProofProvider } from "./proof-provider.js";

const DEFAULT_TIMEOUT = 300_000;
const MAX_RETRIES = 3;
const RETRY_DELAYS = [1000, 2000, 4000];

/**
 * Minimal ZK config provider interface.
 * Compatible with `ZKConfigProvider` from `@midnight-ntwrk/midnight-js-types`.
 */
export interface ZKConfigLike {
  proverKey: Uint8Array;
  verifierKey: Uint8Array;
  zkir: Uint8Array;
}

/**
 * Provider that resolves ZK config artifacts for a given circuit ID.
 */
export interface ZKConfigProviderLike {
  get(circuitId: string): Promise<ZKConfigLike>;
}

export interface HttpProofProviderOptions extends ProvingProviderConfig {
  /** ZK config provider for resolving circuit proving keys (prover key, verifier key, ZKIR). */
  zkConfigProvider?: ZKConfigProviderLike;
}

/** Options-object form of {@link httpClientProofProvider}. */
export interface HttpClientProofProviderOptions extends ProvingProviderConfig {
  url: string;
  zkConfigProvider: ZKConfigProviderLike;
}

/**
 * Proving provider that delegates proof generation to a remote HTTP server.
 *
 * Connects to a Moonproof server (`moonproof-server`) or any Midnight-compatible
 * proof server. Uses the same binary protocol as the official Midnight proof server.
 *
 * Matches the behavior of `httpClientProvingProvider` from
 * `@midnight-ntwrk/midnight-js-http-client-proof-provider`:
 * - Resolves key material from `zkConfigProvider` using `keyLocation`
 * - Constructs binary payloads using `createProvingPayload` from `@midnight-ntwrk/ledger-v8`
 * - Parses check results using `parseCheckResult` from `@midnight-ntwrk/ledger-v8`
 *
 * @example
 * ```ts
 * import { HttpProofProvider } from "@moonproof/sdk";
 * import { NodeZkConfigProvider } from "@midnight-ntwrk/midnight-js-node-zk-config-provider";
 *
 * const zkConfigProvider = new NodeZkConfigProvider("/path/to/contract");
 * const provider = new HttpProofProvider("http://localhost:6300", { zkConfigProvider });
 * const proof = await provider.prove(serializedPreimage, "my-circuit");
 * ```
 */
export class HttpProofProvider implements ProvingProvider {
  private readonly url: string;
  private readonly timeout: number;
  private readonly zkConfigProvider?: ZKConfigProviderLike;

  constructor(url: string, options: HttpProofProviderOptions = {}) {
    if (!url.startsWith("http://") && !url.startsWith("https://")) {
      throw new Error(
        `Invalid proof server URL: ${url}. Must use http:// or https://`,
      );
    }
    this.url = url.replace(/\/+$/, "");
    this.timeout = options.timeout ?? DEFAULT_TIMEOUT;
    this.zkConfigProvider = options.zkConfigProvider;
  }

  withTimeout(timeoutMs: number): HttpProofProvider {
    return new HttpProofProvider(this.url, {
      timeout: timeoutMs,
      zkConfigProvider: this.zkConfigProvider,
    });
  }

  async check(
    serializedPreimage: Uint8Array,
    keyLocation: string,
  ): Promise<(bigint | undefined)[]> {
    const keyMaterial = await this.getKeyMaterial(keyLocation);
    const ir = keyMaterial?.ir;

    const payload = createCheckPayload(serializedPreimage, ir);
    const response = await this.post("/check", payload);

    return parseCheckResult(response);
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

    return this.post("/prove", payload);
  }

  /**
   * Check if the proof server is healthy.
   */
  async health(): Promise<{ status: string; timestamp: string }> {
    const res = await fetch(`${this.url}/health`, {
      signal: AbortSignal.timeout(5000),
    });
    return res.json();
  }

  /**
   * Get the proof server version.
   */
  async version(): Promise<string> {
    const res = await fetch(`${this.url}/version`, {
      signal: AbortSignal.timeout(5000),
    });
    return (await res.text()).trim();
  }

  /**
   * Check if the proof server is ready.
   */
  async ready(): Promise<boolean> {
    try {
      const res = await fetch(`${this.url}/ready`, {
        signal: AbortSignal.timeout(5000),
      });
      if (!res.ok) return false;
      const data = await res.json();
      return data.status === "ok";
    } catch {
      return false;
    }
  }

  /**
   * Resolve proving key material from the zkConfigProvider.
   *
   * Matches the official `getKeyMaterial` behavior: tries to get the ZK config
   * for the given key location, converts it to `ProvingKeyMaterial`, and returns
   * undefined if resolution fails.
   */
  private async getKeyMaterial(
    keyLocation: string,
  ): Promise<ProvingKeyMaterial | undefined> {
    if (!this.zkConfigProvider) {
      return undefined;
    }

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

  private async post(path: string, body: Uint8Array): Promise<Uint8Array> {
    let lastError: Error | undefined;

    for (let attempt = 0; attempt <= MAX_RETRIES; attempt++) {
      try {
        const res = await fetch(`${this.url}${path}`, {
          method: "POST",
          headers: { "Content-Type": "application/octet-stream" },
          body: body as unknown as BodyInit,
          signal: AbortSignal.timeout(this.timeout),
        });

        if (res.ok) {
          const buffer = await res.arrayBuffer();
          return new Uint8Array(buffer);
        }

        // Retry on 500/503 (server overloaded or restarting)
        if (
          (res.status === 500 || res.status === 503) &&
          attempt < MAX_RETRIES
        ) {
          lastError = new Error(
            `Proof server returned ${res.status}: ${await res.text()}`,
          );
          await sleep(RETRY_DELAYS[attempt]);
          continue;
        }

        // Non-retryable error
        let errorBody: string;
        try {
          errorBody = await res.text();
        } catch {
          errorBody = `HTTP ${res.status}`;
        }
        throw new Error(
          `Proof server error (${res.status}) on ${path}: ${errorBody}`,
        );
      } catch (e) {
        if (e instanceof Error && e.name === "TimeoutError") {
          throw new Error(
            `Proof server request to ${path} timed out after ${this.timeout}ms`,
          );
        }
        if (attempt < MAX_RETRIES && isRetryable(e)) {
          lastError = e instanceof Error ? e : new Error(String(e));
          await sleep(RETRY_DELAYS[attempt]);
          continue;
        }
        throw e;
      }
    }

    throw lastError ?? new Error("Unexpected retry exhaustion");
  }
}

// =============================================================================
// Drop-in factory functions (match official @midnight-ntwrk API)
// =============================================================================

/**
 * Drop-in replacement for `httpClientProvingProvider` from
 * `@midnight-ntwrk/midnight-js-http-client-proof-provider`.
 *
 * Returns a circuit-level {@link ProvingProvider} that delegates to a remote
 * Moonproof or Midnight-compatible proof server.
 *
 * @example
 * ```ts
 * // Before:
 * // import { httpClientProvingProvider } from "@midnight-ntwrk/midnight-js-http-client-proof-provider";
 * // After:
 * import { httpClientProvingProvider } from "@moonproof/sdk";
 *
 * const provingProvider = httpClientProvingProvider(url, zkConfigProvider);
 * ```
 */
export function httpClientProvingProvider<K extends string>(
  url: string,
  zkConfigProvider: ZKConfigProviderLike,
  config?: ProvingProviderConfig,
): ProvingProvider {
  return new HttpProofProvider(url, { ...config, zkConfigProvider });
}

/**
 * Drop-in replacement for `httpClientProofProvider` from
 * `@midnight-ntwrk/midnight-js-http-client-proof-provider`.
 *
 * Returns a transaction-level {@link ProofProvider} that delegates to a remote
 * Moonproof or Midnight-compatible proof server.
 *
 * @example
 * ```ts
 * // Before:
 * // import { httpClientProofProvider } from "@midnight-ntwrk/midnight-js-http-client-proof-provider";
 * // After:
 * import { httpClientProofProvider } from "@moonproof/sdk";
 *
 * const proofProvider = httpClientProofProvider(url, zkConfigProvider);
 * const provenTx = await proofProvider.proveTx(unprovenTx);
 *
 * // Options-object form, matching midnight-js 5.0:
 * const proofProvider = httpClientProofProvider({ url, zkConfigProvider, timeout });
 * ```
 */
export function httpClientProofProvider(
  options: HttpClientProofProviderOptions,
): ProofProvider;
export function httpClientProofProvider(
  url: string,
  zkConfigProvider: ZKConfigProviderLike,
  config?: ProvingProviderConfig,
): ProofProvider;
export function httpClientProofProvider(
  urlOrOptions: string | HttpClientProofProviderOptions,
  zkConfigProvider?: ZKConfigProviderLike,
  config?: ProvingProviderConfig,
): ProofProvider {
  const opts: HttpClientProofProviderOptions =
    typeof urlOrOptions === "string"
      ? { url: urlOrOptions, zkConfigProvider: zkConfigProvider!, ...config }
      : urlOrOptions;
  const provingProvider = new HttpProofProvider(opts.url, {
    timeout: opts.timeout,
    zkConfigProvider: opts.zkConfigProvider,
  });
  return createProofProvider(provingProvider);
}

// =============================================================================
// Internal helpers
// =============================================================================

function isRetryable(error: unknown): boolean {
  if (error instanceof TypeError) return true; // Network errors
  if (error instanceof Error && error.message.includes("ECONNREFUSED"))
    return true;
  return false;
}

function sleep(ms: number): Promise<void> {
  return new Promise((resolve) => setTimeout(resolve, ms));
}
