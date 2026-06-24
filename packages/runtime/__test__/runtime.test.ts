import { describe, expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";

import {
  ContractStateHandle,
  IrExecutable,
  RuntimeIrHandle,
  Witnesses,
  encodeContractStateHex,
  decodeContractStateHex,
  version,
} from "../index.js";

const FIXTURE_DIR = join(
  import.meta.dir,
  "..",
  "..",
  "..",
  "crates",
  "test-fixtures",
  "contracts",
  "counter",
);

const CBOR = new Uint8Array(readFileSync(join(FIXTURE_DIR, "runtime-ir.cbor")));

describe("@moonproof/runtime", () => {
  test("version exports a non-empty string", () => {
    expect(version()).toMatch(/^\d+\.\d+\.\d+/);
  });

  test("RuntimeIrHandle parses counter runtime-ir.cbor", () => {
    const ir = RuntimeIrHandle.fromCbor(Buffer.from(CBOR));
    expect(ir.compilerVersion()).toMatch(/^\d/);
    expect(ir.circuitNames()).toContain("increment");
    expect(ir.ledgerFieldNames()).toContain("round");
    expect(ir.witnessNames()).toEqual([]);
  });

  test("IrExecutable.fromCborSlice + introspection", () => {
    const witnesses = new Witnesses(() => {
      throw new Error("counter has no witnesses");
    });
    const exec = IrExecutable.fromCborSlice(Buffer.from(CBOR), witnesses);
    expect(exec.provableCircuitIds()).toEqual(["increment"]);
    expect(exec.circuitNames()).toContain("increment");
    expect(exec.ledgerFieldNames()).toEqual(["round"]);
  });

  test("initialize → execute_circuit(increment) → readCounterField", async () => {
    const witnesses = new Witnesses(() => {
      throw new Error("counter has no witnesses");
    });
    const exec = IrExecutable.fromCborSlice(Buffer.from(CBOR), witnesses);

    const coinPk = Buffer.alloc(32, 1);

    // Construct initial state.
    const init = await exec.initialize(
      {
        initialPrivateState: null,
        coinPublicKeyBytes: coinPk,
        signingKeyBytes: undefined,
      },
      null,
    );
    expect(init.initialContractStateBytes.length).toBeGreaterThan(0);

    // Wrap into ContractStateHandle to read the round field.
    const initialHandle = ContractStateHandle.fromBytes(
      init.initialContractStateBytes,
    );
    expect(initialHandle.readCounterField(0)).toBe(0n);

    // Execute the increment circuit. ContractAddress is 32 bytes —
    // any value works for off-chain compute.
    const contractAddress = Buffer.alloc(32, 7);
    const callRes = await exec.executeCircuit(
      "increment",
      {
        contractAddressBytes: contractAddress,
        privateState: null,
        coinPublicKeyBytes: coinPk,
        currentTimeSecs: 0,
        ledgerParametersBytes: undefined,
      },
      init.initialContractStateBytes,
      null,
    );
    expect(callRes.nextContractStateBytes.length).toBeGreaterThan(0);

    // Read the post-increment counter — should be 1.
    const nextHandle = ContractStateHandle.fromBytes(
      callRes.nextContractStateBytes,
    );
    expect(nextHandle.readCounterField(0)).toBe(1n);
  });

  test("bigint RuntimeValue round-trips (regression: bigint_to_i128 probe)", async () => {
    // A `bigint` reaches Rust as `RuntimeValue::Int` via
    // `napi_get_value_bigint_words`. The hand-rolled probe passed a
    // non-null `sign_bit` on the count-only first call, which Node v24
    // rejected with `InvalidArg`; this drives that exact path.
    const witnesses = new Witnesses(() => {
      throw new Error("counter has no witnesses");
    });
    const exec = IrExecutable.fromCborSlice(Buffer.from(CBOR), witnesses);
    const init = await exec.initialize(
      {
        initialPrivateState: 42n,
        coinPublicKeyBytes: Buffer.alloc(32, 1),
        signingKeyBytes: undefined,
      },
      null,
    );
    expect(init.initialPrivateState).toBe(42n);
  });

  test("ContractStateHandle round-trips through bytes + hex", async () => {
    const witnesses = new Witnesses(() => {
      throw new Error("counter has no witnesses");
    });
    const exec = IrExecutable.fromCborSlice(Buffer.from(CBOR), witnesses);
    const init = await exec.initialize(
      {
        initialPrivateState: null,
        coinPublicKeyBytes: Buffer.alloc(32, 1),
        signingKeyBytes: undefined,
      },
      null,
    );

    const handle = ContractStateHandle.fromBytes(init.initialContractStateBytes);
    const hex = handle.toHex();
    expect(hex).toMatch(/^[0-9a-f]+$/);

    const fromHex = ContractStateHandle.fromHex(hex);
    expect(fromHex.toHex()).toBe(hex);
    expect(fromHex.readCounterField(0)).toBe(0n);

    // free-fn round-trip
    const reEncoded = encodeContractStateHex(handle.toBytes());
    expect(reEncoded).toBe(hex);
    const decoded = decodeContractStateHex(hex);
    expect(decoded.length).toBeGreaterThan(0);
  });
});
