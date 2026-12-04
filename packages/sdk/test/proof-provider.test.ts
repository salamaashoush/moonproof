import { describe, expect, test } from "bun:test";
import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import {
  Transaction,
  ZswapOffer,
  ZswapOutput,
  ZswapSecretKeys,
  createShieldedCoinInfo,
} from "@midnightntwrk/midnight-js-protocol/v9";
import { LEDGER_TRANSACTION_TAGS } from "@midnightntwrk/midnight-js-protocol/version";
import { LedgerTransaction, ProviderEraUnsupportedError } from "@midnightntwrk/midnight-js-types";
import { NodeZkConfigProvider } from "@midnightntwrk/midnight-js-node-zk-config-provider";
import {
  HttpProofProvider,
  createProofProvider,
  httpClientProofProvider,
  localProofProvider,
} from "../src/index.js";
import type { ProofProvider } from "../src/index.js";

const COUNTER = join(import.meta.dir, "../../../crates/test-fixtures/contracts/counter");
const PROOF_SERVER = process.env.MOONPROOF_PROOF_SERVER_URL ?? "http://127.0.0.1:6300";

const vkHash = createHash("sha256")
  .update(readFileSync(join(COUNTER, "keys/increment.verifier")))
  .digest("hex");
const location = (hash: string) => `contract:${"ab".repeat(32)}/increment?vk=${hash}`;

describe("key resolution", () => {
  const provider = new HttpProofProvider(PROOF_SERVER, {
    zkConfigProvider: new NodeZkConfigProvider(COUNTER),
  });

  test("a contract key location resolves by the deployed verifier key", async () => {
    const material = await provider.lookupKey(location(vkHash));
    expect(material?.verifierKey).toEqual(
      new Uint8Array(readFileSync(join(COUNTER, "keys/increment.verifier"))),
    );
  });

  test("artifacts that are not the deployed ones are refused", async () => {
    expect(provider.lookupKey(location("00".repeat(32)))).rejects.toThrow();
  });

  test("a bare circuit id is refused", async () => {
    expect(provider.lookupKey("increment")).rejects.toThrow("neither a contract key location");
  });

  test("built-ins are left to the prover", async () => {
    expect(await provider.lookupKey("midnight/zswap/output")).toBeUndefined();
  });
});

test("a transaction-level provider serves ledger 9 only", () => {
  const proofProvider = createProofProvider(new HttpProofProvider(PROOF_SERVER));
  expect([...proofProvider.supportedEras]).toEqual(["v9"]);
});

test("a ledger-8 transaction is refused before proving", async () => {
  const proofProvider = createProofProvider(new HttpProofProvider(PROOF_SERVER));
  const unproven = LedgerTransaction.fromBytes(
    "v8",
    "Unproven",
    new TextEncoder().encode(`${LEDGER_TRANSACTION_TAGS.v8.Unproven}:`),
  );
  expect(proofProvider.proveTx(unproven)).rejects.toThrow(ProviderEraUnsupportedError);
});

const live = await fetch(`${PROOF_SERVER}/health`, { signal: AbortSignal.timeout(2000) })
  .then((r) => r.ok)
  .catch(() => false);

async function provesALedger9Transaction(proofProvider: ProofProvider) {
  const keys = ZswapSecretKeys.fromSeed(new Uint8Array(32).fill(7));
  const token = "00".repeat(32);
  const coin = createShieldedCoinInfo(token, 1_000n);
  const output = ZswapOutput.new(coin, 0, keys.coinPublicKey, keys.encryptionPublicKey);
  const unproven = Transaction.fromParts("undeployed", ZswapOffer.fromOutput(output, token, 1_000n));
  const proven = await proofProvider.proveTx(LedgerTransaction.seal("v9", "Unproven", unproven), {
    timeout: 120_000,
  });
  expect(proven.era).toBe("v9");
  expect(proven.stage).toBe("Unbound");
  expect(proven.deserialize({ v9: Transaction })).toBeDefined();
}

test.skipIf(!live)("proves a ledger 9 transaction through a proof server", async () => {
  await provesALedger9Transaction(
    httpClientProofProvider(PROOF_SERVER, new NodeZkConfigProvider(COUNTER)),
  );
}, 180_000);

// Fetches the built-in zswap keys and SRS from the Midnight bucket on a cold cache.
test.skipIf(process.env.MOONPROOF_SDK_LOCAL_PROVING !== "1")(
  "proves a ledger 9 transaction in process",
  async () => {
    await provesALedger9Transaction(localProofProvider(new NodeZkConfigProvider(COUNTER)));
  },
  600_000,
);
