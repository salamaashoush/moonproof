import { afterAll, beforeAll, describe, expect, test } from "bun:test";
import {
  InProcessTransport,
  LoopbackTransport,
  connectWallet,
} from "../src/index.js";
import type { HistoryEntry } from "../src/index.js";

describe("loopback transport", () => {
  const requests: Array<{ method: string; params: unknown }> = [];
  const replies: Record<string, unknown> = {};
  let server: ReturnType<typeof Bun.serve>;

  beforeAll(() => {
    server = Bun.serve({
      port: 0,
      async fetch(req) {
        const body = (await req.json()) as { id: string; method: string; params: unknown };
        requests.push({ method: body.method, params: body.params });
        return Response.json({ id: body.id, result: replies[body.method] ?? null });
      },
    });
  });
  afterAll(() => server.stop(true));

  const transport = () =>
    new LoopbackTransport({
      loopbackUrl: `http://127.0.0.1:${server.port}`,
      origin: "https://dapp.test",
    });

  test("getTxHistory sends the page and returns the wallet's entries", async () => {
    const page: HistoryEntry[] = [
      {
        txHash: "cc",
        txStatus: { status: "finalized", executionStatus: { 0: "Success" } },
      },
    ];
    replies.getTxHistory = page;

    expect(await transport().getTxHistory(1, 10)).toEqual(page);
    expect(requests.at(-1)).toEqual({
      method: "getTxHistory",
      params: { pageNumber: 1, pageSize: 10 },
    });
  });

  test("hintUsage sends the method names and resolves to nothing", async () => {
    expect(
      await transport().hintUsage(["getUnshieldedBalances", "signData"]),
    ).toBeUndefined();
    expect(requests.at(-1)).toEqual({
      method: "hintUsage",
      params: { methodNames: ["getUnshieldedBalances", "signData"] },
    });
  });
});

test("connectWallet refuses the in-process transport without a wallet to run", async () => {
  await expect(connectWallet({ forceTransport: "in-process" })).rejects.toThrow(
    "the in-process transport needs `inProcess`",
  );
});

const INDEXER = "http://127.0.0.1:8088/api/v4/graphql";
const GENESIS_SEED = "0000000000000000000000000000000000000000000000000000000000000001";
const NIGHT = "00".repeat(32);

async function localDevUp(): Promise<boolean> {
  try {
    const r = await fetch(INDEXER, {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ query: "{ block { height } }" }),
      signal: AbortSignal.timeout(1_000),
    });
    return r.ok;
  } catch {
    return false;
  }
}

const live = await localDevUp();

describe.skipIf(!live)("in-process transport against the local network", () => {
  let wallet: InProcessTransport;

  beforeAll(async () => {
    const transport = await connectWallet({
      inProcess: { network: "localdev", seedHex: GENESIS_SEED },
    });
    expect(transport.name).toBe("in-process");
    wallet = transport as InProcessTransport;
  }, 300_000);

  test("answers the read methods from the synced wallet", async () => {
    const config = await wallet.getConfiguration();
    expect(config.networkId).toBe("undeployed");
    expect(config.indexerWsUri).toEndWith("/graphql/ws");
    expect(await wallet.getConnectionStatus()).toEqual({
      status: "connected",
      networkId: "undeployed",
    });
    expect((await wallet.getUnshieldedBalances())[NIGHT]).toBeGreaterThan(0n);
    expect((await wallet.getDustBalance()).balance).toBeGreaterThan(0n);
    expect((await wallet.getDustAddress()).dustAddress).toStartWith("mn_dust_undeployed1");
    const shielded = await wallet.getShieldedAddresses();
    expect(shielded.shieldedCoinPublicKey).toStartWith("mn_shield-cpk_undeployed1");
    const signed = await wallet.signData("hello", { encoding: "text", keyType: "unshielded" });
    expect(signed.data).toBe(Buffer.from("hello").toString("hex"));
    await expect(
      wallet.signData("hello", {
        encoding: "text",
        keyType: "shielded" as "unshielded",
      }),
    ).rejects.toThrow("keyType");
  });

  test(
    "a transfer it makes lands and is finalized in its history",
    async () => {
      const recipient = (await wallet.getUnshieldedAddress()).unshieldedAddress;
      const { tx } = await wallet.makeTransfer([
        { kind: "unshielded", type: NIGHT, value: 1_000_000n, recipient },
      ]);
      await wallet.submitTransaction(tx);

      let page: HistoryEntry[] = [];
      for (let i = 0; i < 360; i += 1) {
        page = await wallet.getTxHistory(0, 10);
        if (page.length > 0 && page[0]!.txStatus.status !== "pending") break;
        await Bun.sleep(500);
      }
      expect(page[0]!.txStatus.status).toBe("finalized");
    },
    300_000,
  );
});
