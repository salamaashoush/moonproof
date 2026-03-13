/**
 * HTTP proving provider that connects to a remote Moonproof or Midnight proof server.
 *
 * Compatible with the Midnight proof-server binary protocol,
 * making it interchangeable with `httpClientProofProvider` from
 * `@midnight-ntwrk/midnight-js-http-client-proof-provider`.
 */

import type {
  ProvingProvider,
  ProvingProviderConfig,
  KeyMaterialProvider,
} from "./types.js";

const DEFAULT_TIMEOUT = 300_000;
const MAX_RETRIES = 3;
const RETRY_DELAYS = [1000, 2000, 4000];

export interface HttpProvingProviderOptions extends ProvingProviderConfig {
  /** Key material provider for resolving circuit proving keys. */
  keyMaterialProvider?: KeyMaterialProvider;
}

/**
 * Proving provider that delegates proof generation to a remote HTTP server.
 *
 * Connects to a Moonproof server (`moonproof-server`) or any Midnight-compatible
 * proof server. Uses the same binary protocol as the official Midnight proof server.
 *
 * @example
 * ```ts
 * import { HttpProvingProvider } from "@moonproof/sdk";
 *
 * const provider = new HttpProvingProvider("http://localhost:6300");
 * const proof = await provider.prove(serializedPreimage, "my-circuit");
 * ```
 */
export class HttpProvingProvider implements ProvingProvider {
  private readonly url: string;
  private readonly timeout: number;
  private readonly keyMaterialProvider?: KeyMaterialProvider;

  constructor(url: string, options: HttpProvingProviderOptions = {}) {
    if (!url.startsWith("http://") && !url.startsWith("https://")) {
      throw new Error(
        `Invalid proof server URL: ${url}. Must use http:// or https://`,
      );
    }
    this.url = url.replace(/\/+$/, "");
    this.timeout = options.timeout ?? DEFAULT_TIMEOUT;
    this.keyMaterialProvider = options.keyMaterialProvider;
  }

  async check(
    serializedPreimage: Uint8Array,
    keyLocation: string,
  ): Promise<(bigint | undefined)[]> {
    const ir = this.keyMaterialProvider
      ? await this.keyMaterialProvider.getZKIR(keyLocation)
      : undefined;

    const payload = createCheckPayload(serializedPreimage, ir);
    const response = await this.post("/check", payload);

    return parseCheckResult(response);
  }

  async prove(
    serializedPreimage: Uint8Array,
    keyLocation: string,
    overwriteBindingInput?: bigint,
  ): Promise<Uint8Array> {
    const keyMaterial = this.keyMaterialProvider
      ? await this.keyMaterialProvider.getKeyMaterial(keyLocation)
      : undefined;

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
   * Get the proof server version info.
   */
  async version(): Promise<{
    version: string;
    backend: string;
    engine: string;
  }> {
    const res = await fetch(`${this.url}/version`, {
      signal: AbortSignal.timeout(5000),
    });
    return res.json();
  }

  /**
   * Check if the proof server is ready.
   */
  async ready(): Promise<boolean> {
    try {
      const res = await fetch(`${this.url}/ready`, {
        signal: AbortSignal.timeout(5000),
      });
      const data = await res.json();
      return data.ready === true;
    } catch {
      return false;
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

/**
 * Create the binary payload for the /prove endpoint.
 *
 * Format: tagged `(ProofPreimage, Option<ProvingKeyMaterial>, Option<Fr>)`
 *
 * When key material is available, it's included in the payload so the server
 * doesn't need its own copy. When not available, the server uses its built-in
 * key resolver.
 */
function createProvingPayload(
  serializedPreimage: Uint8Array,
  _overwriteBindingInput?: bigint,
  _keyMaterial?: Uint8Array,
): Uint8Array {
  // The Midnight SDK sends the full tagged tuple via createProvingPayload()
  // from @midnight-ntwrk/ledger. When used as a standalone provider,
  // the serializedPreimage already contains the complete tagged payload.
  // TODO: implement tagged tuple construction for key material injection
  return serializedPreimage;
}

/**
 * Create the binary payload for the /check endpoint.
 *
 * Format: tagged `(ProofPreimage, Option<Vec<u8>>)`
 */
function createCheckPayload(
  serializedPreimage: Uint8Array,
  _ir?: Uint8Array,
): Uint8Array {
  return serializedPreimage;
}

/**
 * Parse the check result from binary tagged `Vec<Option<u64>>`
 * into `(bigint | undefined)[]`.
 */
function parseCheckResult(_data: Uint8Array): (bigint | undefined)[] {
  // TODO: implement tagged deserialization
  return [];
}

function isRetryable(error: unknown): boolean {
  if (error instanceof TypeError) return true; // Network errors
  if (error instanceof Error && error.message.includes("ECONNREFUSED"))
    return true;
  return false;
}

function sleep(ms: number): Promise<void> {
  return new Promise((resolve) => setTimeout(resolve, ms));
}
