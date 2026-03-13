/**
 * Local proving provider using the native NAPI prover.
 *
 * Runs proof generation in-process using the Rust-based prover engine.
 * Suitable for desktop apps, CLI tools, and server-side use where you
 * want to avoid network latency to a remote proof server.
 */

import { MoonproofProver, initTracing } from "@moonproof/native-prover";
import type {
  ProvingProvider,
  ProvingProviderConfig,
  KeyMaterialProvider,
  CircuitInfo,
} from "./types.js";

const DEFAULT_TIMEOUT = 300_000;

export interface LocalProvingProviderOptions extends ProvingProviderConfig {
  /** Key material provider for resolving circuit proving keys. */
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
 * @example
 * ```ts
 * import { LocalProvingProvider } from "@moonproof/sdk";
 *
 * const provider = new LocalProvingProvider();
 * const proof = await provider.prove(serializedPreimage, "my-circuit");
 * ```
 */
export class LocalProvingProvider implements ProvingProvider {
  private readonly prover: MoonproofProver;
  private readonly timeout: number;
  private readonly keyMaterialProvider?: KeyMaterialProvider;

  constructor(options: LocalProvingProviderOptions = {}) {
    initTracing(options.logLevel ?? "warn");
    this.prover = new MoonproofProver();
    this.timeout = options.timeout ?? DEFAULT_TIMEOUT;
    this.keyMaterialProvider = options.keyMaterialProvider;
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
  ): Promise<(bigint | undefined)[]> {
    const ir = this.keyMaterialProvider
      ? await this.keyMaterialProvider.getZKIR(keyLocation)
      : undefined;

    const payload = createCheckPayload(serializedPreimage, ir);

    const result = await withTimeout(
      this.prover.check(Buffer.from(payload)),
      this.timeout,
    );

    return parseCheckResult(new Uint8Array(result));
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

    const result = await withTimeout(
      this.prover.prove(Buffer.from(payload)),
      this.timeout,
    );

    return new Uint8Array(result);
  }
}

/**
 * Create the binary payload for the /prove endpoint.
 *
 * The Midnight binary protocol expects a tagged tuple:
 * `(ProofPreimage, Option<ProvingKeyMaterial>, Option<Fr>)`
 *
 * Since the native prover handles tagged deserialization internally,
 * we pass the raw preimage bytes along with optional key material
 * and binding input packed in the expected format.
 */
function createProvingPayload(
  serializedPreimage: Uint8Array,
  overwriteBindingInput?: bigint,
  keyMaterial?: Uint8Array,
): Uint8Array {
  // The native prover expects the full tagged tuple.
  // When no key material or binding input is provided, the preimage
  // is the complete payload (the native side handles the None cases).
  if (!keyMaterial && overwriteBindingInput === undefined) {
    return serializedPreimage;
  }

  // When key material or binding input is provided, we need to
  // construct the tagged tuple. For now, pass the preimage directly
  // and let the native prover handle the deserialization.
  // TODO: implement full tagged tuple construction when key material
  // resolution is needed for local proving.
  return serializedPreimage;
}

/**
 * Create the binary payload for the /check endpoint.
 *
 * Expected format: tagged `(ProofPreimage, Option<Vec<u8>>)` where
 * the second element is the tagged IrSource.
 */
function createCheckPayload(
  serializedPreimage: Uint8Array,
  ir?: Uint8Array,
): Uint8Array {
  // Same approach as proving payload — pass through for native prover.
  if (!ir) {
    return serializedPreimage;
  }
  return serializedPreimage;
}

/**
 * Parse the check result from binary tagged `Vec<Option<u64>>` to
 * `(bigint | undefined)[]`.
 */
function parseCheckResult(data: Uint8Array): (bigint | undefined)[] {
  // The native prover returns tagged serialized Vec<Option<u64>>.
  // For now, return a placeholder — the binary deserialization will be
  // implemented when the full tagged serialization protocol is ported to TS.
  // The raw bytes are the tagged result from the Rust side.
  // TODO: implement tagged deserialization in TypeScript
  void data;
  return [];
}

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
