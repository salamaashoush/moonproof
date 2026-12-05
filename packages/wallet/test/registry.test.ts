import { describe, expect, test } from "bun:test";
import {
  MidnightWalletRegistry,
  builtinMidnightWallets,
  createUniversalPairingSession,
  dustText,
  formatDustAmount,
  formatNightAmount,
  nightText,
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

  test("detect() coalesces concurrent calls and caches loopback probes until force: true", async () => {
    let loopbackProbes = 0;
    let embeddedProbes = 0;
    let loopbackOnline = false;

    const loopbackAdapter: MidnightWalletAdapter = {
      id: "moonproof-desktop",
      name: "Moonproof Desktop",
      kind: "loopback",
      async detect() {
        loopbackProbes++;
        await new Promise((r) => setTimeout(r, 15));
        return loopbackOnline;
      },
      async connect(networkId) {
        return mockTransport(networkId);
      },
    };

    const embeddedAdapter: MidnightWalletAdapter = {
      id: "embedded-wallet",
      name: "Embedded",
      kind: "embedded",
      async detect() {
        embeddedProbes++;
        return true;
      },
      async connect(networkId) {
        return mockTransport(networkId);
      },
    };

    const registry = new MidnightWalletRegistry([loopbackAdapter, embeddedAdapter], {
      discover: false,
      includeBuiltins: false,
      storage: null,
      loopbackProbeCacheMs: 15_000,
    });

    // 8 concurrent detect() calls must coalesce into 1 probe each.
    const batch = await Promise.all(Array.from({ length: 8 }, () => registry.detect()));
    expect(loopbackProbes).toBe(1);
    expect(embeddedProbes).toBe(1);
    for (const res of batch) {
      expect(res.find((w) => w.wallet.id === "moonproof-desktop")?.available).toBe(false);
      expect(res.find((w) => w.wallet.id === "embedded-wallet")?.available).toBe(true);
    }

    // Sequential detect() within TTL reuses cached loopback result without re-probing loopback.
    loopbackOnline = true;
    const second = await registry.detect();
    expect(loopbackProbes).toBe(1);
    expect(embeddedProbes).toBe(2);
    expect(second.find((w) => w.wallet.id === "moonproof-desktop")?.available).toBe(false);

    // Forced detect({ force: true }) bypasses cache and sees updated loopback state.
    const forced = await registry.detect({ force: true });
    expect(loopbackProbes).toBe(2);
    expect(forced.find((w) => w.wallet.id === "moonproof-desktop")?.available).toBe(true);

    // Subsequent normal detect() sees the newly cached true result.
    const third = await registry.detect();
    expect(loopbackProbes).toBe(2);
    expect(third.find((w) => w.wallet.id === "moonproof-desktop")?.available).toBe(true);
  });
});

describe("exact amount text", () => {
  test("NIGHT from STARs keeps every digit and drops trailing zeros", () => {
    expect(nightText(0n)).toBe("0");
    expect(nightText(1n)).toBe("0.000001");
    expect(nightText(1_500_000n)).toBe("1.5");
    expect(nightText(123_456_789_000_001n)).toBe("123456789.000001");
    expect(nightText(-2_000_000n)).toBe("-2");
  });

  test("DUST from SPECKs past the range of a double", () => {
    expect(dustText(10n ** 15n)).toBe("1");
    expect(dustText(12_345_678_901_234_567_890_123n)).toBe("12345678.901234567890123");
    expect(dustText(1n)).toBe("0.000000000000001");
  });
});
