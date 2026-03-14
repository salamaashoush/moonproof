/**
 * Transaction-level proof provider adapter.
 *
 * Bridges the gap between:
 * - ProofProvider (transaction-level, used by midnight-js-contracts)
 * - ProvingProvider (circuit-level, implemented by HttpProvingProvider/LocalProvingProvider)
 *
 * This is a drop-in replacement for `httpClientProofProvider` from
 * `@midnight-ntwrk/midnight-js-http-client-proof-provider`.
 */

import { CostModel } from "@midnight-ntwrk/ledger-v7";
import type { ProvingProvider, ProofProvider, UnprovenTx } from "./types.js";

/**
 * Wrap a circuit-level {@link ProvingProvider} into a transaction-level
 * {@link ProofProvider} that the Midnight JS SDK contracts system expects.
 *
 * Uses `CostModel.initialCostModel()` from `@midnight-ntwrk/ledger-v7`,
 * matching the official `httpClientProofProvider` implementation.
 *
 * @param provingProvider - The underlying circuit-level provider
 * @returns A ProofProvider compatible with `deployContract` / `findDeployedContract`
 *
 * @example
 * ```ts
 * import { HttpProvingProvider, createProofProvider } from "@moonproof/sdk";
 *
 * const provingProvider = new HttpProvingProvider("http://localhost:6300");
 * const proofProvider = createProofProvider(provingProvider);
 * ```
 */
export function createProofProvider(
  provingProvider: ProvingProvider,
): ProofProvider {
  return {
    async proveTx(
      unprovenTx: UnprovenTx,
      _partialProveTxConfig?: unknown,
    ): Promise<unknown> {
      const costModel = CostModel.initialCostModel();
      return unprovenTx.prove(provingProvider, costModel);
    },
  };
}
