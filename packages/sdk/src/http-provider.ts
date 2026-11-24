/**
 * HTTP proving provider that connects to a remote Moonproof or Midnight proof server.
 *
 * Speaks the Midnight proof-server binary protocol, so it is interchangeable
 * with `httpClientProvingProvider` from
 * `@midnightntwrk/midnight-js-http-client-proof-provider`.
 */

import {
  createProvingPayload,
  createCheckPayload,
  parseCheckResult,
} from "@midnightntwrk/midnight-js-protocol/v9";
import type { ProvingKeyMaterial } from "@midnightntwrk/midnight-js-protocol/v9";
import type {
  KeyMaterialSource,
  ProvingProvider,
  ProvingProviderConfig,
  ProofProvider,
} from "./types.js";
import { createProofProvider } from "./proof-provider.js";
import { keyMaterialResolver } from "./key-material.js";

const DEFAULT_TIMEOUT = 300_000;
const MAX_RETRIES = 3;
const RETRY_DELAYS = [1000, 2000, 4000];

export interface HttpProofProviderOptions extends ProvingProviderConfig {
  /** Where contract circuit keys come from; built-in keys need none. */
  zkConfigProvider?: KeyMaterialSource;
  /** Extra request headers, e.g. a hosted proof server's API key. */
  headers?: Record<string, string>;
}

/** Options-object form of {@link httpClientProofProvider}. */
export interface HttpClientProofProviderOptions extends HttpProofProviderOptions {
  url: string;
  zkConfigProvider: KeyMaterialSource;
}

/**
 * Proving provider that delegates proof generation to a remote HTTP server:
 * `moonproof-server`, the Moonproof app, or any Midnight proof server.
 *
 * @example
 * ```ts
 * import { HttpProofProvider } from "@moonproof/sdk";
 * import { NodeZkConfigProvider } from "@midnightntwrk/midnight-js-node-zk-config-provider";
 *
 * const provider = new HttpProofProvider("http://localhost:6300", {
 *   zkConfigProvider: new NodeZkConfigProvider("/path/to/contract"),
 * });
 * ```
 */
export class HttpProofProvider implements ProvingProvider {
  private readonly url: string;
  private readonly timeout: number;
  private readonly headers: Record<string, string>;
  readonly lookupKey: (keyLocation: string) => Promise<ProvingKeyMaterial | undefined>;

  constructor(url: string, options: HttpProofProviderOptions = {}) {
    if (!url.startsWith("http://") && !url.startsWith("https://")) {
      throw new Error(
        `Invalid proof server URL: ${url}. Must use http:// or https://`,
      );
    }
    this.url = url.replace(/\/+$/, "");
    this.timeout = options.timeout ?? DEFAULT_TIMEOUT;
    this.headers = options.headers ?? {};
    this.lookupKey = keyMaterialResolver(options.zkConfigProvider);
  }

  async check(
    serializedPreimage: Uint8Array,
    keyLocation: string,
    timeoutMs?: number,
  ): Promise<(bigint | undefined)[]> {
    const keyMaterial = await this.lookupKey(keyLocation);
    const payload = createCheckPayload(serializedPreimage, keyMaterial?.ir);
    const response = await this.post("/check", payload, timeoutMs);
    return parseCheckResult(response);
  }

  async prove(
    serializedPreimage: Uint8Array,
    keyLocation: string,
    overwriteBindingInput?: bigint,
    timeoutMs?: number,
  ): Promise<Uint8Array> {
    const keyMaterial = await this.lookupKey(keyLocation);
    const payload = createProvingPayload(
      serializedPreimage,
      overwriteBindingInput,
      keyMaterial,
    );
    return this.post("/prove", payload, timeoutMs);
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

  private async post(
    path: string,
    body: Uint8Array,
    timeoutMs = this.timeout,
  ): Promise<Uint8Array> {
    let lastError: Error | undefined;

    for (let attempt = 0; attempt <= MAX_RETRIES; attempt++) {
      try {
        const res = await fetch(`${this.url}${path}`, {
          method: "POST",
          headers: { ...this.headers, "Content-Type": "application/octet-stream" },
          body: body as unknown as BodyInit,
          signal: AbortSignal.timeout(timeoutMs),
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
            `Proof server request to ${path} timed out after ${timeoutMs}ms`,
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
// Drop-in factory functions (match @midnightntwrk/midnight-js-http-client-proof-provider)
// =============================================================================

/**
 * Drop-in replacement for `httpClientProvingProvider` from
 * `@midnightntwrk/midnight-js-http-client-proof-provider`.
 *
 * Returns a circuit-level {@link ProvingProvider} that delegates to a remote
 * Moonproof or Midnight-compatible proof server.
 *
 * @example
 * ```ts
 * // Before:
 * // import { httpClientProvingProvider } from "@midnightntwrk/midnight-js-http-client-proof-provider";
 * // After:
 * import { httpClientProvingProvider } from "@moonproof/sdk";
 *
 * const provingProvider = httpClientProvingProvider(url, zkConfigProvider);
 * ```
 */
export function httpClientProvingProvider(
  url: string,
  zkConfigProvider: KeyMaterialSource,
  config?: Omit<HttpProofProviderOptions, "zkConfigProvider">,
): ProvingProvider {
  return new HttpProofProvider(url, { ...config, zkConfigProvider });
}

/**
 * Drop-in replacement for `httpClientProofProvider` from
 * `@midnightntwrk/midnight-js-http-client-proof-provider`.
 *
 * Returns a transaction-level {@link ProofProvider} that delegates to a remote
 * Moonproof or Midnight-compatible proof server.
 *
 * @example
 * ```ts
 * // Before:
 * // import { httpClientProofProvider } from "@midnightntwrk/midnight-js-http-client-proof-provider";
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
  zkConfigProvider: KeyMaterialSource,
  config?: Omit<HttpProofProviderOptions, "zkConfigProvider">,
): ProofProvider;
export function httpClientProofProvider(
  urlOrOptions: string | HttpClientProofProviderOptions,
  zkConfigProvider?: KeyMaterialSource,
  config?: Omit<HttpProofProviderOptions, "zkConfigProvider">,
): ProofProvider {
  if (typeof urlOrOptions === "string" && zkConfigProvider === undefined) {
    throw new Error("zkConfigProvider is required with the positional httpClientProofProvider form");
  }
  const { url, ...options } =
    typeof urlOrOptions === "string"
      ? { url: urlOrOptions, ...config, zkConfigProvider }
      : urlOrOptions;
  return createProofProvider(new HttpProofProvider(url, options));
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
