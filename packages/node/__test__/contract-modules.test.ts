/**
 * The cross-contract surface: a `ContractModuleProvider`, built from a
 * registry or a host resolver, rides in the providers bundle so calls
 * through it run the whole call tree. Offline: nothing here reaches a
 * network.
 */
import { test, expect, describe } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";

import {
  ContractModule,
  ContractModuleProvider,
  ContractModuleRegistry,
  ContractProvidersBuilder,
  MidnightProvider,
  PrivateStateProvider,
  ProofProvider,
  PublicDataProvider,
  WalletProvider,
  ZkConfigProvider,
} from "../index.js";

const COUNTER_DIR = join(
  import.meta.dir,
  "..",
  "..",
  "..",
  "crates",
  "test-fixtures",
  "contracts",
  "counter",
);

const counterModule = () =>
  new ContractModule(
    new Uint8Array(readFileSync(join(COUNTER_DIR, "runtime-ir.cbor"))),
    ZkConfigProvider.filesystem(COUNTER_DIR),
  );

const builder = () =>
  new ContractProvidersBuilder()
    .withPrivateState(PrivateStateProvider.inMemory())
    .withPublicData(PublicDataProvider.indexer("http://127.0.0.1:8088"))
    .withZkConfig(ZkConfigProvider.filesystem(COUNTER_DIR))
    .withProof(
      ProofProvider.fromDelegate(async () => {
        throw new Error("not proving offline");
      }),
    )
    .withWallet(WalletProvider.statelessZeroKeys())
    .withMidnight(
      MidnightProvider.fromDelegate(async () => {
        throw new Error("not submitting offline");
      }),
    );

describe("cross-contract modules", () => {
  test("a bundle without modules carries none", () => {
    expect(builder().build().contractModules()).toBeNull();
  });

  test("a registry's modules ride in the bundle", () => {
    const registry = new ContractModuleRegistry();
    registry.insert(Buffer.alloc(32, 7), counterModule());
    const providers = builder()
      .withContractModules(ContractModuleProvider.registry(registry))
      .build();
    expect(providers.contractModules()).not.toBeNull();
  });

  test("an address must be 32 bytes", () => {
    const registry = new ContractModuleRegistry();
    expect(() => registry.insert(Buffer.alloc(31, 7), counterModule())).toThrow(
      "32 bytes",
    );
  });

  test("a module needs a runtime IR", () => {
    expect(
      () => new ContractModule(new Uint8Array([1, 2, 3]), ZkConfigProvider.filesystem(COUNTER_DIR)),
    ).toThrow("runtime IR");
  });

  test("a host resolver rides in the bundle", () => {
    const provider = ContractModuleProvider.fromDelegate(async () => null);
    const providers = builder().withContractModules(provider).build();
    expect(providers.contractModules()).not.toBeNull();
  });
});
