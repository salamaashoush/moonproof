/**
 * Moonproof SDK type definitions.
 *
 * {@link ProvingProvider} is the ledger's circuit-level proving interface,
 * so a Moonproof provider plugs in wherever midnight-js takes one. The
 * transaction-level types are midnight-js's own.
 */

import type { ProvingProvider as LedgerProvingProvider } from "@midnightntwrk/midnight-js-protocol/v9";
import type {
  ZKConfigProvider,
  ZKConfigRegistry,
} from "@midnightntwrk/midnight-js-types";

export type {
  ProofProvider,
  ProveTxConfig,
  UnprovenTx,
  UnboundTx,
} from "@midnightntwrk/midnight-js-types";

/**
 * The ledger's `ProvingProvider`, plus an optional per-request timeout so
 * a `proveTx` timeout reaches every circuit of the transaction.
 */
export interface ProvingProvider extends LedgerProvingProvider {
  check(
    serializedPreimage: Uint8Array,
    keyLocation: string,
    timeoutMs?: number,
  ): Promise<(bigint | undefined)[]>;
  prove(
    serializedPreimage: Uint8Array,
    keyLocation: string,
    overwriteBindingInput?: bigint,
    timeoutMs?: number,
  ): Promise<Uint8Array>;
}

/**
 * Configuration for creating a proving provider.
 */
export interface ProvingProviderConfig {
  /** Request timeout in milliseconds. Defaults to 300000 (5 minutes). */
  readonly timeout?: number;
}

/**
 * Where contract proving keys come from: one compiled contract's
 * provider, or a registry over several for transactions that call more
 * than one contract.
 */
export type KeyMaterialSource = ZKConfigProvider<string> | ZKConfigRegistry;

/**
 * Circuit metadata returned by the native prover.
 */
export interface CircuitInfo {
  /** Circuit size parameter (2^k rows). */
  k: number;
  /** Number of rows in the circuit. */
  rows: number;
}
