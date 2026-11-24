/**
 * Local proving provider using the native NAPI prover.
 *
 * Runs proof generation in-process using the Rust-based prover engine.
 * Suitable for desktop apps, CLI tools, and server-side use where you
 * want to avoid network latency to a remote proof server.
 *
 * Includes built-in key resolution for ZSwap and Dust circuits,
 * matching the official Midnight proof server behavior.
 */

import { MoonproofProver, initTracing } from "@moonproof/node-proof";
import {
  createProvingPayload,
  createCheckPayload,
  parseCheckResult,
} from "@midnightntwrk/midnight-js-protocol/v9";
import type { ProvingKeyMaterial } from "@midnightntwrk/midnight-js-protocol/v9";
import type {
  CircuitInfo,
  KeyMaterialSource,
  ProofProvider,
  ProvingProvider,
  ProvingProviderConfig,
} from "./types.js";
import { createProofProvider } from "./proof-provider.js";
import { keyMaterialFromProvider, keyMaterialResolver } from "./key-material.js";
import type { KeyMaterialProvider } from "./wallet/types.js";

const DEFAULT_TIMEOUT = 300_000;

export interface LocalProofProviderOptions extends ProvingProviderConfig {
  /** Where contract circuit keys come from; built-in keys need none. */
  zkConfigProvider?: KeyMaterialSource;
  /**
   * A dApp connector `KeyMaterialProvider` to read contract circuit
   * keys from instead of `zkConfigProvider`.
   */
  keyMaterialProvider?: KeyMaterialProvider;
  /** Tracing log level (e.g., "info", "warn", "error"). Defaults to "warn". */
  logLevel?: string;
}

/**
 * Proving provider that generates proofs locally using the native Rust engine.
 *
 * Implements the same {@link ProvingProvider} interface as the HTTP provider,
 * making it a drop-in replacement for `httpClientProofProvider` from the
 * Midnight JS SDK.
 *
 * When no key material is provided (either via zkConfigProvider or inline),
 * the native engine automatically resolves built-in ZSwap and Dust keys.
 *
 * @example
 * ```ts
 * import { LocalProofProvider } from "@moonproof/sdk";
 *
 * const provider = new LocalProofProvider();
 * const proof = await provider.prove(serializedPreimage, "my-circuit");
 * ```
 */
export class LocalProofProvider implements ProvingProvider {
  private readonly prover: MoonproofProver;
  private readonly timeout: number;
  readonly lookupKey: (keyLocation: string) => Promise<ProvingKeyMaterial | undefined>;

  constructor(options: LocalProofProviderOptions = {}) {
    initTracing(options.logLevel ?? "warn");
    this.prover = new MoonproofProver();
    this.timeout = options.timeout ?? DEFAULT_TIMEOUT;
    this.lookupKey = options.keyMaterialProvider
      ? keyMaterialFromProvider(options.keyMaterialProvider)
      : keyMaterialResolver(options.zkConfigProvider);
  }

  /**
   * Pre-fetch SRS parameters for a given circuit size.
   * Call this before proving to avoid download delays during proof generation.
   */
  async fetchSrs(k: number): Promise<void> {
    return this.prover.fetchSrs(k);
  }

  /** Get circuit metadata from a ZKIR JSON string. */
  getCircuitInfo(zkirJson: string): CircuitInfo {
    return this.prover.getCircuitInfo(zkirJson);
  }

  /** Get the circuit size (k) from a ZKIR JSON string. */
  getCircuitK(zkirJson: string): number {
    return this.prover.getCircuitK(zkirJson);
  }

  async check(
    serializedPreimage: Uint8Array,
    keyLocation: string,
    timeoutMs = this.timeout,
  ): Promise<(bigint | undefined)[]> {
    const keyMaterial = await this.lookupKey(keyLocation);
    const payload = createCheckPayload(serializedPreimage, keyMaterial?.ir);
    const result = await withTimeout(
      this.prover.check(Buffer.from(payload)),
      timeoutMs,
    );

    return parseCheckResult(new Uint8Array(result));
  }

  async prove(
    serializedPreimage: Uint8Array,
    keyLocation: string,
    overwriteBindingInput?: bigint,
    timeoutMs = this.timeout,
  ): Promise<Uint8Array> {
    const keyMaterial = await this.lookupKey(keyLocation);
    const payload = createProvingPayload(
      serializedPreimage,
      overwriteBindingInput,
      keyMaterial,
    );
    const result = await withTimeout(
      this.prover.prove(Buffer.from(payload)),
      timeoutMs,
    );

    return new Uint8Array(result);
  }
}

// =============================================================================
// Drop-in factory functions
// =============================================================================

/**
 * Create a circuit-level {@link ProvingProvider} using the native Rust engine.
 *
 * @example
 * ```ts
 * import { localProvingProvider } from "@moonproof/sdk";
 *
 * const provingProvider = localProvingProvider();
 * // Or with a zkConfigProvider for contract circuits:
 * const provingProvider = localProvingProvider(zkConfigProvider);
 * ```
 */
export function localProvingProvider(
  zkConfigProvider?: KeyMaterialSource,
  config?: ProvingProviderConfig,
): ProvingProvider {
  return new LocalProofProvider({ ...config, zkConfigProvider });
}

/**
 * Create a transaction-level {@link ProofProvider} using the native Rust engine.
 *
 * @example
 * ```ts
 * import { localProofProvider } from "@moonproof/sdk";
 *
 * const proofProvider = localProofProvider(zkConfigProvider);
 * const provenTx = await proofProvider.proveTx(unprovenTx);
 * ```
 */
export function localProofProvider(
  zkConfigProvider?: KeyMaterialSource,
  config?: ProvingProviderConfig,
): ProofProvider {
  const provingProvider = localProvingProvider(zkConfigProvider, config);
  return createProofProvider(provingProvider);
}

// =============================================================================
// Internal helpers
// =============================================================================

function withTimeout<T>(promise: Promise<T>, ms: number): Promise<T> {
  return new Promise((resolve, reject) => {
    const timer = setTimeout(
      () => reject(new Error(`Proving timed out after ${ms}ms`)),
      ms,
    );
    promise.then(
      (v) => {
        clearTimeout(timer);
        resolve(v);
      },
      (e) => {
        clearTimeout(timer);
        reject(e);
      },
    );
  });
}
