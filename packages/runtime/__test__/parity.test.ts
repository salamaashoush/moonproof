/**
 * Shared Node NAPI + Browser WASM parity contract suite.
 *
 * Exercises the exact same contract lifecycle (`RuntimeIrHandle`,
 * `IrExecutable.initialize`, `executeCircuit`, `ContractStateHandle`) against
 * BOTH the NAPI native addon (`../index.js`) AND the WebAssembly build
 * (`../wasm/moonproof_runtime_bindings_bg.*`), and asserts byte-for-byte
 * state parity across the two targets.
 */

import { describe, expect, test } from "bun:test";
import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";

import * as napiBackend from "../index.js";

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

const WASM_BIN = join(
  import.meta.dir,
  "..",
  "wasm",
  "moonproof_runtime_bindings_bg.wasm",
);

interface RuntimeBackend {
  name: string;
  version(): string;
  RuntimeIrHandle: {
    fromCbor(bytes: Uint8Array): {
      compilerVersion(): string;
      circuitNames(): string[];
      ledgerFieldNames(): string[];
      witnessNames(): string[];
    };
  };
  Witnesses: new (cb: (args: any) => any) => any;
  IrExecutable: {
    fromCborSlice(bytes: Uint8Array, witnesses: any): {
      provableCircuitIds(): string[];
      circuitNames(): string[];
      ledgerFieldNames(): string[];
      initialize(ctx: any, args: any): Promise<{
        initialContractStateBytes: Uint8Array;
        initialPrivateState: any;
      }>;
      executeCircuit(name: string, ctx: any, stateBytes: Uint8Array, args: any): Promise<{
        nextContractStateBytes: Uint8Array;
        nextPrivateState: any;
        result: any;
      }>;
    };
  };
  ContractStateHandle: {
    fromBytes(bytes: Uint8Array): {
      readCounterField(idx: number): bigint;
      toHex(): string;
      toBytes(): Uint8Array;
    };
    fromHex(hex: string): {
      readCounterField(idx: number): bigint;
      toHex(): string;
    };
  };
  encodeContractStateHex(bytes: Uint8Array): string;
  decodeContractStateHex(hex: string): Uint8Array;
}

async function loadWasmBackend(): Promise<RuntimeBackend | null> {
  if (!existsSync(WASM_BIN)) {
    return null;
  }
  const bg = await import("../wasm/moonproof_runtime_bindings_bg.js");
  const wasmBytes = readFileSync(WASM_BIN);
  const { instance } = await WebAssembly.instantiate(wasmBytes, {
    "./moonproof_runtime_bindings_bg.js": bg as unknown as WebAssembly.ModuleImports,
  });
  bg.__wbg_set_wasm(instance.exports);
  const start = (instance.exports as Record<string, unknown>).__wbindgen_start;
  if (typeof start === "function") {
    (start as () => void)();
  }
  return {
    name: "wasm",
    version: bg.version,
    RuntimeIrHandle: bg.RuntimeIrHandle as unknown as RuntimeBackend["RuntimeIrHandle"],
    Witnesses: bg.Witnesses as unknown as RuntimeBackend["Witnesses"],
    IrExecutable: bg.IrExecutable as unknown as RuntimeBackend["IrExecutable"],
    ContractStateHandle:
      bg.ContractStateHandle as unknown as RuntimeBackend["ContractStateHandle"],
    encodeContractStateHex: bg.encodeContractStateHex,
    decodeContractStateHex: bg.decodeContractStateHex,
  };
}

async function runCounterWorkflow(
  backend: RuntimeBackend,
  sharedInitialState?: Uint8Array,
) {
  expect(backend.version()).toMatch(/^\d+\.\d+\.\d+/);

  const ir = backend.RuntimeIrHandle.fromCbor(CBOR);
  expect(ir.circuitNames()).toContain("increment");
  expect(ir.ledgerFieldNames()).toEqual(["round"]);
  expect(ir.witnessNames()).toEqual([]);

  const witnesses = new backend.Witnesses(() => {
    throw new Error("counter has no witnesses");
  });
  const exec = backend.IrExecutable.fromCborSlice(CBOR, witnesses);
  expect(exec.provableCircuitIds()).toEqual(["increment"]);

  const coinPk = new Uint8Array(32).fill(1);
  const init = await exec.initialize(
    {
      initialPrivateState: null,
      coinPublicKeyBytes: coinPk,
      signingKeyBytes: undefined,
    },
    null,
  );
  const h0 = backend.ContractStateHandle.fromBytes(init.initialContractStateBytes);
  expect(h0.readCounterField(0)).toBe(0n);

  const startBytes = sharedInitialState ?? init.initialContractStateBytes;
  const contractAddress = new Uint8Array(32).fill(7);
  const call1 = await exec.executeCircuit(
    "increment",
    {
      contractAddressBytes: contractAddress,
      privateState: null,
      coinPublicKeyBytes: coinPk,
      currentTimeSecs: 0,
      ledgerParametersBytes: undefined,
    },
    startBytes,
    null,
  );
  const h1 = backend.ContractStateHandle.fromBytes(call1.nextContractStateBytes);
  expect(h1.readCounterField(0)).toBe(1n);

  const hex1 = h1.toHex();
  expect(backend.ContractStateHandle.fromHex(hex1).readCounterField(0)).toBe(1n);
  expect(backend.encodeContractStateHex(h1.toBytes())).toBe(hex1);
  expect(backend.decodeContractStateHex(hex1).length).toBeGreaterThan(0);

  return {
    initialStateBytes: init.initialContractStateBytes,
    afterIncrementHex: hex1,
  };
}

describe("Node NAPI vs Browser WASM runtime parity", () => {
  test("NAPI and WASM execute counter identically", async () => {
    const napi: RuntimeBackend = {
      name: "napi",
      version: napiBackend.version,
      RuntimeIrHandle: napiBackend.RuntimeIrHandle as unknown as RuntimeBackend["RuntimeIrHandle"],
      Witnesses: napiBackend.Witnesses as unknown as RuntimeBackend["Witnesses"],
      IrExecutable: napiBackend.IrExecutable as unknown as RuntimeBackend["IrExecutable"],
      ContractStateHandle:
        napiBackend.ContractStateHandle as unknown as RuntimeBackend["ContractStateHandle"],
      encodeContractStateHex: napiBackend.encodeContractStateHex,
      decodeContractStateHex: napiBackend.decodeContractStateHex,
    };

    const napiResult = await runCounterWorkflow(napi);
    const wasm = await loadWasmBackend();
    if (!wasm) {
      console.warn("WASM artifact not built; verified NAPI side only");
      return;
    }
    const wasmResult = await runCounterWorkflow(wasm, napiResult.initialStateBytes);
    expect(wasmResult.afterIncrementHex).toBe(napiResult.afterIncrementHex);
  });
});
