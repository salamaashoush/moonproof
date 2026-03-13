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
 * Resolves proving key material for a given circuit identifier.
 *
 * Implementations should return the binary proving key material
 * in the Midnight tagged serialization format, or undefined if
 * the server should use its own keys.
 */
export interface KeyMaterialProvider {
  /**
   * Get binary proving key material for a circuit.
   *
   * @param keyLocation - Circuit identifier
   * @returns Proving key material bytes, or undefined to use server-side keys
   */
  getKeyMaterial(keyLocation: string): Promise<Uint8Array | undefined>;

  /**
   * Get the ZKIR (zero-knowledge intermediate representation) for a circuit.
   *
   * @param keyLocation - Circuit identifier
   * @returns ZKIR bytes, or undefined if not available
   */
  getZKIR(keyLocation: string): Promise<Uint8Array | undefined>;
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
