/**
 * Drives the codegen-emitted Counter contract end-to-end through
 * @moonproof/runtime. Validates that the generated TypeScript
 * (committed alongside this test as `generated-counter.ts`)
 * actually runs the counter contract off-chain.
 */
import { describe, expect, test } from "bun:test";

import { Counter as Contract, type Witnesses } from "./generated-counter";

describe("generated counter contract", () => {
  test("Contract<PS, W> + circuits.increment + ledger() round-trip", async () => {
    type PS = Record<string, never>;
    const witnesses: Witnesses<PS> = {};
    const contract = new Contract<PS, Witnesses<PS>>(witnesses);

    // Initial state — no constructor args for counter.
    const init = await contract.initialState({
      initialPrivateState: {} as PS,
      coinPublicKeyBytes: new Uint8Array(32).fill(1),
      signingKeyBytes: undefined,
    });

    // Pre-increment ledger view (method on Contract — closes over the
    // executable's parsed-once schemas).
    const initialLedger = contract.ledger(init.initialContractStateBytes);
    expect(initialLedger.round).toBe(0n);

    // Run increment.
    const result = await contract.circuits.increment({
      contractAddressBytes: new Uint8Array(32).fill(7),
      contractStateBytes: init.initialContractStateBytes,
      privateState: init.initialPrivateState,
      coinPublicKeyBytes: new Uint8Array(32).fill(1),
      currentTimeSecs: 0,
    });

    // Post-increment ledger view.
    const nextLedger = contract.ledger(result.context.contractStateBytes);
    expect(nextLedger.round).toBe(1n);

    // Provable + impure aliases match.
    expect(contract.provableCircuits).toBe(contract.circuits);
    expect(contract.impureCircuits).toBe(contract.circuits);
  });
});
