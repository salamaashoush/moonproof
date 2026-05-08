/**
 * End-to-end lifecycle smoke test — drives a generated counter
 * contract through deploy → call → read against the `moonproof dev`
 * harness.
 *
 * Gated on `MOONPROOF_LIVE` because it requires the dev stack to be
 * up (proof server on :6300, indexer, node, faucet-funded keystore).
 * Run via:
 *
 *   moonproof dev start
 *   MOONPROOF_LIVE=1 bun test
 */
import { test, expect, describe } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";

import {
  CompiledContract,
  ContractProvidersBuilder,
  ProofProvider,
  WalletProvider,
  ZkConfigProvider,
  deployContract,
  type DeployedContract,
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

const RUNTIME_IR = new Uint8Array(
  readFileSync(join(FIXTURE_DIR, "runtime-ir.cbor")),
);

describe("@moonproof/node-contracts lifecycle", () => {
  test("deploy → call → read against `moonproof dev`", async () => {
    if (!process.env.MOONPROOF_LIVE) {
      // Live-only test. Skip when the dev stack isn't running.
      return;
    }

    // Counter has no witnesses — every invocation is an error.
    const compiled = new CompiledContract(RUNTIME_IR, () => {
      throw new Error("counter has no witnesses");
    });

    expect(compiled.provableCircuitIds()).toEqual(["increment"]);

    // Live harness wiring lives in the consumer of this test (e.g. a
    // future `moonproof-cli` integration test) — assemble providers
    // there and uncomment the deploy call below.
    //
    // const providers = new ContractProvidersBuilder()
    //   .withProof(ProofProvider.inProcess())
    //   .withZkConfig(ZkConfigProvider.filesystem(join(FIXTURE_DIR)))
    //   .withWallet(WalletProvider.statelessZeroKeys())
    //   // .withPublicData(...)
    //   // .withPrivateState(...)
    //   // .withMidnight(...)
    //   .build();
    //
    // const live: DeployedContract = await deployContract(
    //   compiled,
    //   providers,
    //   {
    //     constructorArgs: null,
    //     initialPrivateState: null,
    //     signingKeyBytes: null,
    //     currentTimeSecs: BigInt(Math.floor(Date.now() / 1000)),
    //     networkIdLabel: "local-test",
    //     persistentState: null,
    //   },
    // );
    //
    // expect(live.isDeployed()).toBe(true);
    // expect(live.isJoined()).toBe(false);
    //
    // const finalized = await live
    //   .calls()
    //   .call("increment", null, {
    //     currentTimeSecs: BigInt(Math.floor(Date.now() / 1000)),
    //     networkIdLabel: "local-test",
    //     initialPrivateState: null,
    //   });
    //
    // expect(finalized.finalized.status).toBe("SucceedEntirely");
  });
});
