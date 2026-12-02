import { describe, expect, test } from "bun:test";
import {
  MidnightWalletRegistry,
  builtinMidnightWallets,
  createUniversalPairingSession,
  formatDustAmount,
  formatNightAmount,
  type MidnightWalletAdapter,
  type WalletTransport,
} from "../src/index.js";

function mockTransport(networkId: string): WalletTransport {
  const unsupported = () => Promise.reject(new Error("unsupported"));
  return {
    name: "injected",
    async getConfiguration() {
      return {
        indexerUri: "https://indexer.preview.midnight.network/api/v3/graphql",
        indexerWsUri: "wss://indexer.preview.midnight.network/api/v3/graphql/ws",
        proverServerUri: "https://proof-server.preview.midnight.network",
        substrateNodeUri: "wss://rpc.preview.midnight.network",
        networkId,
      };
    },
    async getConnectionStatus() {
      return { status: "connected", networkId };
    },
    async getUnshieldedAddress() {
      return { unshieldedAddress: "mn_addr_preview1testwallet0001" };
    },
    async getShieldedAddresses() {
      return {
        shieldedAddress: "mn_shield-addr_preview1testwallet0001",
        shieldedCoinPublicKey: "aa".repeat(32),
        shieldedEncryptionPublicKey: "bb".repeat(32),
      };
    },
    async getDustAddress() {
      return { dustAddress: "mn_dust_preview1testwallet0001" };
    },
    async getUnshieldedBalances() {
      return { ["0".repeat(64)]: 12_500_000n };
    },
    async getShieldedBalances() {
      return {};
    },
    async getDustBalance() {
      return { balance: 25_000_000_000_000_000n, cap: 50_000_000_000_000_000n };
    },
    async getTxHistory() {
      return [];
    },
    async hintUsage() {},
    makeTransfer: unsupported,
    makeIntent: unsupported,
    balanceUnsealedTransaction: unsupported,
    balanceSealedTransaction: unsupported,
    signData: unsupported,
    submitTransaction: unsupported,
    getProvingProvider: unsupported,
    async close() {},
  };
}

describe("MidnightWalletRegistry", () => {
  test("detects, connects, exposes addresses/balances, and disconnects cleanly", async () => {
    let disconnected = false;
    const adapter: MidnightWalletAdapter = {
      id: "mock-wallet",
      name: "Mock Midnight Wallet",
      kind: "embedded",
      async detect() {
        return true;
      },
      async connect(networkId) {
        return mockTransport(networkId);
      },
      async disconnect() {
        disconnected = true;
      },
    };

    const registry = new MidnightWalletRegistry([adapter], {
      discover: false,
      includeBuiltins: false,
      storage: null,
    });

    const detected = await registry.detect();
    expect(detected).toHaveLength(1);
    expect(detected[0]?.available).toBe(true);

    let notifications = 0;
    const unsub = registry.onChange(() => {
      notifications++;
    });

    await registry.connect("mock-wallet", "preview");
    expect(registry.status).toBe("connected");
    expect(registry.networkId).toBe("preview");
    expect(registry.addresses?.unshieldedAddress).toBe("mn_addr_preview1testwallet0001");
    expect(registry.balances?.night).toBe(12_500_000n);
    expect(formatNightAmount(registry.balances!.night, "preview")).toBe("12.5 NIGHT");
    expect(formatDustAmount(registry.balances!.dust, "preview")).toBe("25.00 DUST");
    expect(notifications).toBeGreaterThanOrEqual(2);

    await registry.disconnect();
    unsub();
    expect(disconnected).toBe(true);
    expect(registry.status).toBe("disconnected");
    expect(registry.addresses).toBeNull();
  });

  test("cancelConnect aborts a slow connection cooperatively", async () => {
    let cancelled = false;
    let resolveConnect!: (t: WalletTransport) => void;
    const adapter: MidnightWalletAdapter = {
      id: "slow-wallet",
      name: "Slow Sync Wallet",
      kind: "embedded",
      async detect() {
        return true;
      },
      connect() {
        return new Promise((resolve) => {
          resolveConnect = resolve;
        });
      },
      cancelConnect() {
        cancelled = true;
      },
    };

    const registry = new MidnightWalletRegistry([adapter], {
      discover: false,
      includeBuiltins: false,
      storage: null,
    });

    const pending = registry.connect("slow-wallet", "preview");
    expect(registry.status).toBe("connecting");
    registry.cancelConnect();
    expect(cancelled).toBe(true);
    expect(registry.status).toBe("disconnected");

    resolveConnect(mockTransport("preview"));
    await expect(pending).rejects.toThrow(/cancelled/i);
  });

  test("builtinMidnightWallets includes all Midnight ecosystem wallets and universal pairing", () => {
    const wallets = builtinMidnightWallets();
    const ids = wallets.map((w) => w.id);
    expect(ids).toContain("moonproof");
    expect(ids).toContain("moonproof-desktop");
    expect(ids).toContain("moonproof-mobile");
    expect(ids).toContain("mnLace");
    expect(ids).toContain("1am");
    expect(ids).toContain("gero");
    expect(ids).toContain("eternl");
    expect(ids).toContain("nufi");
    expect(ids).toContain("ctrl");

    const pairing = createUniversalPairingSession({
      networkId: "preview",
      origin: "https://dapp.example",
    });
    expect(pairing.uri.startsWith("moonproof://pair?")).toBe(true);
    expect(pairing.uri).toContain("network=preview");
    expect(pairing.sessionId).toHaveLength(32);
    expect(pairing.publicKeyHex).toHaveLength(64);
  });
});
