/**
 * Fallback proving provider that tries a primary provider first,
 * then falls back to a secondary provider on failure.
 *
 * Useful for scenarios like:
 * - `local-first`: try native prover, fall back to HTTP server if unavailable
 * - `remote-first`: try HTTP server, fall back to native prover if server is down
 */

import type { ProvingKeyMaterial } from "@midnightntwrk/midnight-js-protocol/v9";
import type { ProvingProvider } from "./types.js";

/**
 * A proving provider that delegates to a primary provider and falls back
 * to a secondary provider when the primary fails.
 *
 * @example
 * ```ts
 * import { FallbackProofProvider, LocalProvingProvider, HttpProvingProvider } from "@moonproof/sdk";
 *
 * // Try local first, fall back to remote
 * const provider = new FallbackProofProvider(
 *   new LocalProvingProvider(),
 *   new HttpProvingProvider("http://localhost:6300"),
 * );
 * ```
 */
export class FallbackProofProvider implements ProvingProvider {
  constructor(
    private readonly primary: ProvingProvider,
    private readonly fallback: ProvingProvider,
  ) {}

  async check(
    serializedPreimage: Uint8Array,
    keyLocation: string,
    timeoutMs?: number,
  ): Promise<(bigint | undefined)[]> {
    try {
      return await this.primary.check(serializedPreimage, keyLocation, timeoutMs);
    } catch (primaryError) {
      console.warn(
        `Primary proof provider check failed, trying fallback:`,
        primaryError,
      );
      return this.fallback.check(serializedPreimage, keyLocation, timeoutMs);
    }
  }

  async prove(
    serializedPreimage: Uint8Array,
    keyLocation: string,
    overwriteBindingInput?: bigint,
    timeoutMs?: number,
  ): Promise<Uint8Array> {
    try {
      return await this.primary.prove(
        serializedPreimage,
        keyLocation,
        overwriteBindingInput,
        timeoutMs,
      );
    } catch (primaryError) {
      console.warn(
        `Primary proof provider prove failed, trying fallback:`,
        primaryError,
      );
      return this.fallback.prove(
        serializedPreimage,
        keyLocation,
        overwriteBindingInput,
        timeoutMs,
      );
    }
  }

  async lookupKey(keyLocation: string): Promise<ProvingKeyMaterial | undefined> {
    return (await this.primary.lookupKey(keyLocation)) ?? this.fallback.lookupKey(keyLocation);
  }
}
