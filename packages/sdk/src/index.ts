/**
 * @moonproof/sdk — ZK proof generation SDK for the Midnight blockchain.
 *
 * Provides {@link LocalProvingProvider} for in-process proof generation using
 * native Rust bindings, and {@link HttpProvingProvider} for delegating to a
 * remote Moonproof or Midnight-compatible proof server.
 *
 * Both providers implement the {@link ProvingProvider} interface, which is
 * compatible with the Midnight JS SDK's proving pipeline.
 *
 * @example
 * ```ts
 * import { LocalProvingProvider, HttpProvingProvider } from "@moonproof/sdk";
 *
 * // Local proving (native Rust engine)
 * const local = new LocalProvingProvider();
 * const proof = await local.prove(preimage, "circuit-id");
 *
 * // Remote proving (HTTP server)
 * const remote = new HttpProvingProvider("http://localhost:6300");
 * const proof = await remote.prove(preimage, "circuit-id");
 * ```
 *
 * @packageDocumentation
 */

// Types
export type {
  ProvingProvider,
  ProvingProviderConfig,
  KeyMaterialProvider,
  CircuitInfo,
} from "./types.js";

// Providers
export { LocalProvingProvider } from "./local-provider.js";
export type { LocalProvingProviderOptions } from "./local-provider.js";

export { HttpProvingProvider } from "./http-provider.js";
export type { HttpProvingProviderOptions } from "./http-provider.js";

// Re-export native prover for direct access
export { MoonproofProver, initTracing } from "@moonproof/native-prover";
