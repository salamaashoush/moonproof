import { describe, expect, test } from "bun:test";
import type { HistoryEntry, WalletMethodName, WalletTransport } from "@moonproof/sdk";
import { API_VERSION, connectedAPI, moonproofMidnightProvider } from "../src/index.js";

/** A transport that records the calls it gets and answers from `replies`. */
function recordingTransport(replies: Record<string, unknown>) {
  const calls: Array<{ method: string; args: unknown[] }> = [];
  const transport = new Proxy(
    {},
    {
      get(_target, method: string) {
        if (method === "name") return "loopback";
        return async (...args: unknown[]) => {
          calls.push({ method, args });
          return replies[method];
        };
      },
    },
  ) as WalletTransport;
  return { transport, calls };
}

describe("connectedAPI", () => {
  test("getTxHistory asks the wallet for the page", async () => {
    const page: HistoryEntry[] = [
      { txHash: "aa", txStatus: { status: "pending" } },
      {
        txHash: "bb",
        txStatus: { status: "finalized", executionStatus: { 0: "Success", 1: "Failure" } },
      },
    ];
    const { transport, calls } = recordingTransport({ getTxHistory: page });

    const history = await connectedAPI(transport, "undeployed").getTxHistory(2, 25);

    expect(history).toEqual(page);
    expect(calls).toEqual([{ method: "getTxHistory", args: [2, 25] }]);
  });

  test("hintUsage hands the method names to the wallet", async () => {
    const { transport, calls } = recordingTransport({ hintUsage: undefined });
    const names: WalletMethodName[] = ["getDustBalance", "makeIntent"];

    await connectedAPI(transport, "undeployed").hintUsage(names);

    expect(calls).toEqual([{ method: "hintUsage", args: [names] }]);
  });

  test("a hint the wallet refuses rejects", async () => {
    const transport = {
      hintUsage: async () => {
        throw new Error("Moonproof rpc -32001: user rejected");
      },
    } as unknown as WalletTransport;

    await expect(
      connectedAPI(transport, "undeployed").hintUsage(["getShieldedBalances"]),
    ).rejects.toThrow("user rejected");
  });
});

test("the initial API reports the connector version it implements", async () => {
  const initial = await moonproofMidnightProvider();
  expect(initial.apiVersion).toBe(API_VERSION);
  expect(API_VERSION).toBe("4.1.0");
});
