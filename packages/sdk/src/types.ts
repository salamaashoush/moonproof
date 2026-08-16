/**
 * Moonproof SDK type definitions.
 *
 * The {@link ProvingProvider} interface is compatible with the Midnight ledger's
 * `ProvingProvider` type, allowing Moonproof providers to be used as drop-in
 * replacements in the Midnight JS SDK ecosystem.
 */

/**
 * Low-level proving provider interface.
 *
 * Compatible with `@midnight-ntwrk/ledger`'s `ProvingProvider` type.
 * Operates on serialized binary payloads using the Midnight tagged
 * serialization format.
 */
export interface ProvingProvider {
  /**
   * Check a proof preimage without generating a proof.
   *
   * @param serializedPreimage - Binary tagged `ProofPreimage`
   * @param keyLocation - Circuit identifier used to resolve proving keys
   * @returns Array of public input skip indices (undefined = not skipped)
   */
  check(
    serializedPreimage: Uint8Array,
    keyLocation: string,
  ): Promise<(bigint | undefined)[]>;

  /**
   * Generate a zk-SNARK proof.
   *
   * @param serializedPreimage - Binary tagged `ProofPreimage`
   * @param keyLocation - Circuit identifier used to resolve proving keys
   * @param overwriteBindingInput - Optional binding input override
   * @returns Binary tagged `Proof`
   */
  prove(
    serializedPreimage: Uint8Array,
    keyLocation: string,
    overwriteBindingInput?: bigint,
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
 * Transaction-level proof provider interface.
 *
 * Compatible with the Midnight JS SDK's `ProofProvider` type used by
 * `deployContract` and `findDeployedContract`. This is a higher-level
 * interface than {@link ProvingProvider} — it operates on complete
 * transactions rather than individual circuits.
 *
 * Use {@link createProofProvider} from the SDK to wrap a {@link ProvingProvider}
 * into a `ProofProvider`.
 */
export interface ProofProvider {
  proveTx(
    unprovenTx: UnprovenTx,
    partialProveTxConfig?: ProveTxConfig,
  ): Promise<unknown>;
}

/**
 * Per-call overrides accepted by {@link ProofProvider.proveTx}.
 */
export interface ProveTxConfig {
  /** Request timeout in milliseconds for this call only. */
  readonly timeout?: number;
}

/**
 * A {@link ProvingProvider} that can produce a variant of itself with a
 * different request timeout, so a per-call `proveTx` timeout can take
 * precedence over the construction-time one without rebuilding the
 * provider's other state.
 */
export interface TimeoutOverridable {
  withTimeout(timeoutMs: number): ProvingProvider;
}

/**
 * An unproven transaction from the Midnight SDK.
 * Contains all circuits that need to be proven before submission.
 */
export interface UnprovenTx {
  prove(
    provingProvider: ProvingProvider,
    costModel: unknown,
  ): Promise<unknown>;
}

/**
 * Circuit metadata returned by the native prover.
 */
export interface CircuitInfo {
  /** Circuit size parameter (2^k rows). */
  k: number;
  /** Number of rows in the circuit. */
  rows: number;
}
