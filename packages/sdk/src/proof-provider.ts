/**
 * Transaction-level proof provider over a circuit-level one.
 *
 * Serves both ledger eras: midnight-js routes each transaction handle to
 * its era's handler, and the per-circuit proving protocol is the same in
 * both, so one {@link ProvingProvider} backs both.
 */

import { loadLedger8Protocol } from "@midnightntwrk/midnight-js-protocol";
import { proveLedger8Transaction } from "@midnightntwrk/midnight-js-protocol/prove";
import { CostModel, Transaction } from "@midnightntwrk/midnight-js-protocol/v9";
import { createProofProviderFromHandlers } from "@midnightntwrk/midnight-js-types";
import type { ProofProvider, ProveTxConfig, ProvingProvider } from "./types.js";

/**
 * Wrap a circuit-level {@link ProvingProvider} into the transaction-level
 * `ProofProvider` midnight-js's `deployContract` / `submitCallTx` take.
 *
 * A `proveTx` timeout applies to every circuit proved for that call.
 *
 * @example
 * ```ts
 * import { HttpProofProvider, createProofProvider } from "@moonproof/sdk";
 *
 * const proofProvider = createProofProvider(new HttpProofProvider(url, { zkConfigProvider }));
 * ```
 */
export function createProofProvider(provingProvider: ProvingProvider): ProofProvider {
  const forCall = (config?: ProveTxConfig): ProvingProvider => {
    const timeout = config?.timeout;
    if (timeout === undefined) return provingProvider;
    return {
      check: (preimage, keyLocation) => provingProvider.check(preimage, keyLocation, timeout),
      prove: (preimage, keyLocation, binding) =>
        provingProvider.prove(preimage, keyLocation, binding, timeout),
      lookupKey: (keyLocation) => provingProvider.lookupKey(keyLocation),
    };
  };
  return createProofProviderFromHandlers({
    v8: async (tx, config) =>
      proveLedger8Transaction(
        tx.deserialize({ v8: (await loadLedger8Protocol()).Transaction }),
        forCall(config),
      ),
    v9: (tx, config) =>
      tx.deserialize({ v9: Transaction }).prove(forCall(config), CostModel.initialCostModel()),
  });
}
