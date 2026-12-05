/**
 * Bridges the playground's dev wallet (its keys synced in a worker), Local Simulator
 * accounts, CAIP-372 `window.midnight` browser extensions, and Moonproof
 * Desktop loopback (`127.0.0.1:6301`) into a single standard
 * `MidnightWalletRegistry` (`@moonproof/sdk/wallet`).
 */

import {
  MidnightWalletRegistry,
  announceMidnightProvider,
  builtinMidnightWallets,
  type MidnightSavedAccount,
  type MidnightWalletAdapter,
  type MidnightWalletBalances,
  type TokenType,
  type WalletTransport,
} from "@moonproof/wallet";

import {
  cancelPendingWalletConnect,
  type DevWalletKey,
  type LiveWalletSession,
  type LiveWalletSnapshot,
} from "./live-sdk.ts";
import type { DevAccount } from "./protocol.ts";
import type { NetworkTarget, RemoteNetworkStatus } from "./remote.ts";

const NIGHT_TOKEN_TYPE = "0".repeat(64);

export interface PlaygroundWalletHost {
  getTarget(): NetworkTarget;
  getRemoteStatus(): RemoteNetworkStatus | undefined;
  getSimulatorAccounts(): readonly DevAccount[];
  getActiveSimulatorAccount(): string;
  selectSimulatorAccount(name: string): void;
  createSimulatorAccount(): Promise<DevAccount>;
  getVault(): readonly DevWalletKey[];
  createVaultWallet(name?: string): Promise<DevWalletKey>;
  getLiveSession(): LiveWalletSession | undefined;
  getLiveWallet(): LiveWalletSnapshot | undefined;
  connectDevWallet(profile: DevWalletKey): Promise<LiveWalletSession>;
  connectExtensionWallet(key: string): Promise<LiveWalletSession>;
  disconnectLiveWallet(): void;
}

/** Wraps a `LiveWalletSession` as a standard `@moonproof/sdk/wallet` `WalletTransport`. */
export function liveSessionToWalletTransport(session: LiveWalletSession): WalletTransport {
  const unsupported = (method: string) => () =>
    Promise.reject(new Error(`${method}() is not supported by ${session.name} in browser mode.`));

  return {
    name: session.source === "dev-wallet" ? "in-process" : "injected",
    async getConfiguration() {
      return {
        indexerUri: session.target.indexerUrl,
        indexerWsUri: session.target.indexerUrl.replace(/^http/, "ws"),
        proverServerUri: session.proofServerUrl,
        substrateNodeUri: session.target.nodeWsUrl,
        networkId: session.target.networkId,
      };
    },
    async getConnectionStatus() {
      return { status: "connected", networkId: session.target.networkId };
    },
    async getUnshieldedAddress() {
      const snap = await session.snapshot();
      return { unshieldedAddress: snap.unshieldedAddress };
    },
    async getShieldedAddresses() {
      const snap = await session.snapshot();
      return {
        shieldedAddress: snap.shieldedAddress,
        shieldedCoinPublicKey: snap.coinPublicKey,
        shieldedEncryptionPublicKey: snap.encryptionPublicKey,
      };
    },
    async getDustAddress() {
      const snap = await session.snapshot();
      return { dustAddress: snap.dustAddress };
    },
    async getUnshieldedBalances() {
      const snap = await session.snapshot();
      return { [NIGHT_TOKEN_TYPE]: snap.nightBalance };
    },
    async getShieldedBalances() {
      const snap = await session.snapshot();
      return snap.shieldedBalances as Record<TokenType, bigint>;
    },
    async getDustBalance() {
      const snap = await session.snapshot();
      return { balance: snap.dustBalance, cap: snap.dustCap };
    },
    async getTxHistory() {
      return [];
    },
    async hintUsage() {},
    makeTransfer: unsupported("makeTransfer"),
    makeIntent: unsupported("makeIntent"),
    async balanceUnsealedTransaction(tx: string, options?: { payFees?: boolean }) {
      const res = await session.walletHandle.balanceUnsealedTransaction(
        tx,
        session.source === "dev-wallet" ? true : (options ?? { payFees: true }),
      );
      return typeof res === "string" ? { tx: res } : (res as { tx: string });
    },
    balanceSealedTransaction: unsupported("balanceSealedTransaction"),
    signData: unsupported("signData"),
    async submitTransaction(tx: string) {
      await session.walletHandle.submitTransaction(tx);
    },
    getProvingProvider: unsupported("getProvingProvider"),
    async close() {},
  };
}

/** Wraps the local WASM simulator account as a standard `WalletTransport`. */
export function simulatorAccountToWalletTransport(host: PlaygroundWalletHost): WalletTransport {
  const current = (): DevAccount => {
    const name = host.getActiveSimulatorAccount();
    return (
      host.getSimulatorAccounts().find((a) => a.name === name) ??
      host.getSimulatorAccounts()[0] ?? {
        name: "alice",
        unshieldedAddress: "mn_addr_undeployed1alice",
        shieldedAddress: "mn_shield-addr_undeployed1alice",
        coinPublicKey: "00".repeat(32),
        nightBalance: 1_000_000,
        dustBalance: 50_000,
      }
    );
  };
  const unsupported = (method: string) => () =>
    Promise.reject(new Error(`${method}() is only available on live Midnight networks.`));

  return {
    name: "in-process",
    async getConfiguration() {
      return {
        indexerUri: "wasm://local-simulator",
        indexerWsUri: "wasm://local-simulator",
        proverServerUri: "wasm://in-process-simulator",
        substrateNodeUri: "wasm://local-simulator",
        networkId: "simulator",
      };
    },
    async getConnectionStatus() {
      return { status: "connected", networkId: "simulator" };
    },
    async getUnshieldedAddress() {
      return { unshieldedAddress: current().unshieldedAddress };
    },
    async getShieldedAddresses() {
      const acct = current();
      return {
        shieldedAddress: acct.shieldedAddress,
        shieldedCoinPublicKey: acct.coinPublicKey,
        shieldedEncryptionPublicKey: acct.coinPublicKey,
      };
    },
    async getDustAddress() {
      return { dustAddress: current().unshieldedAddress.replace(/^mn_addr_/, "mn_dust_") };
    },
    async getUnshieldedBalances() {
      return { [NIGHT_TOKEN_TYPE]: BigInt(Math.round(current().nightBalance)) };
    },
    async getShieldedBalances() {
      return {};
    },
    async getDustBalance() {
      const dust = BigInt(Math.round(current().dustBalance));
      return { balance: dust, cap: dust };
    },
    async getTxHistory() {
      return [];
    },
    async hintUsage() {},
    makeTransfer: unsupported("makeTransfer"),
    makeIntent: unsupported("makeIntent"),
    balanceUnsealedTransaction: unsupported("balanceUnsealedTransaction"),
    balanceSealedTransaction: unsupported("balanceSealedTransaction"),
    signData: unsupported("signData"),
    submitTransaction: unsupported("submitTransaction"),
    getProvingProvider: unsupported("getProvingProvider"),
    async close() {},
  };
}

export function createPlaygroundWalletRegistry(host: PlaygroundWalletHost): {
  readonly registry: MidnightWalletRegistry;
  syncFromHost(): void;
  dispose(): void;
} {
  const devWalletAdapter: MidnightWalletAdapter = {
    id: "moonproof-dev-wallet",
    name: "Playground Dev Wallet",
    kind: "embedded",
    rdns: "com.moonproof.playground",
    apiVersion: "4.1.0",
    description: "Built-in Midnight WASM wallet (runs in background Web Worker)",
    async detect() {
      return true;
    },
    listAccounts(): readonly MidnightSavedAccount[] {
      const target = host.getTarget();
      if (target.kind === "local") {
        const activeName = host.getActiveSimulatorAccount();
        return host.getSimulatorAccounts().map((a) => ({
          id: a.name,
          label: a.name,
          address: a.unshieldedAddress,
          subtitle: `${a.nightBalance.toLocaleString()} NIGHT`,
          isActive: a.name === activeName,
        }));
      }
      const activeWalletId = host.getLiveWallet()?.walletId;
      return host.getVault().map((p) => ({
        id: p.id,
        label: p.name,
        subtitle: p.kind === "mnemonic" ? "24-word BIP39 mnemonic" : "32-byte HD seed",
        isActive: p.id === activeWalletId,
      }));
    },
    async createAccount(label?: string): Promise<MidnightSavedAccount> {
      const target = host.getTarget();
      if (target.kind === "local") {
        const created = await host.createSimulatorAccount();
        return {
          id: created.name,
          label: created.name,
          address: created.unshieldedAddress,
          subtitle: `${created.nightBalance.toLocaleString()} NIGHT`,
        };
      }
      const profile = await host.createVaultWallet(label);
      return {
        id: profile.id,
        label: profile.name,
        subtitle: profile.kind === "mnemonic" ? "24-word BIP39 mnemonic" : "32-byte HD seed",
      };
    },
    activeAccountLabel() {
      const target = host.getTarget();
      if (target.kind === "local") return host.getActiveSimulatorAccount();
      return host.getLiveWallet()?.name ?? null;
    },
    async connect(_networkId: string, options?: { readonly accountId?: string }) {
      const target = host.getTarget();
      if (target.kind === "local") {
        if (options?.accountId) {
          host.selectSimulatorAccount(options.accountId);
        }
        return simulatorAccountToWalletTransport(host);
      }
      const remote = host.getRemoteStatus();
      if (remote?.state === "needs-key") {
        throw new Error(
          `${target.label} requires a Blockfrost project_id API key. Add it in the Network Switcher first.`,
        );
      }
      // The key open in the playground is the one an app connects to: it has
      // synced already, and opening another would sync it from the start.
      const open = host.getLiveSession();
      const wanted = options?.accountId;
      if (open !== undefined && (wanted === undefined || wanted === host.getLiveWallet()?.walletId)) {
        return liveSessionToWalletTransport(open);
      }
      const chosen = wanted === undefined ? undefined : host.getVault().find((p) => p.id === wanted);
      if (chosen === undefined) {
        throw new Error(
          `No dev wallet key is open on ${target.label}. Open one from the playground's wallet menu, then connect again.`,
        );
      }
      return liveSessionToWalletTransport(await host.connectDevWallet(chosen));
    },
    cancelConnect() {
      cancelPendingWalletConnect();
    },
    async disconnect() {
      if (host.getTarget().kind === "remote") {
        host.disconnectLiveWallet();
      }
    },
  };

  // Wrap all built-in Midnight ecosystem extensions (Moonproof Extension, Lace, 1AM,
  // GeroWallet, Eternl, NuFi, Ctrl) + Moonproof Desktop so connecting via the modal
  // also syncs Playground's liveSession on remote networks.
  const ecosystemAdapters = builtinMidnightWallets().map((base): MidnightWalletAdapter => {
    if (base.kind !== "injected") return base;
    return {
      ...base,
      async connect(networkId: string) {
        const target = host.getTarget();
        if (target.kind === "remote") {
          const key = base.providerKey ?? base.id;
          const sess = await host.connectExtensionWallet(key);
          return liveSessionToWalletTransport(sess);
        }
        return base.connect(networkId);
      },
      async disconnect() {
        if (host.getTarget().kind === "remote") {
          host.disconnectLiveWallet();
        }
      },
    };
  });

  const registry = new MidnightWalletRegistry([devWalletAdapter, ...ecosystemAdapters], {
    discover: true,
    includeBuiltins: false,
    storage: null,
  });

  // Announce the playground's dev wallet on `window.midnight["moonproof-playground"]`
  // per CAIP-372 so standard Midnight dApps inspecting `window.midnight` also find it.
  const stopAnnounce = announceMidnightProvider("moonproof-playground", {
    name: "Playground Dev Wallet",
    rdns: "com.moonproof.playground",
    apiVersion: "4.1.0",
    connect: async (networkId: string) => {
      const transport = await devWalletAdapter.connect(networkId);
      return transport as unknown as Record<string, unknown>;
    },
  });

  // Stable transport references so balance/account refreshes never change
  // `useWallet().transport` identity and re-trigger dApp `useEffect([transport])` hooks.
  const stableSimTransport = simulatorAccountToWalletTransport(host);
  const liveTransportCache = new WeakMap<LiveWalletSession, WalletTransport>();
  const getLiveTransport = (sess: LiveWalletSession): WalletTransport => {
    let cached = liveTransportCache.get(sess);
    if (!cached) {
      cached = liveSessionToWalletTransport(sess);
      liveTransportCache.set(sess, cached);
    }
    return cached;
  };

  const syncFromHost = () => {
    const target = host.getTarget();
    if (target.kind === "local") {
      const activeName = host.getActiveSimulatorAccount();
      const acct =
        host.getSimulatorAccounts().find((a) => a.name === activeName) ??
        host.getSimulatorAccounts()[0];
      if (!acct) return;
      const transport = stableSimTransport;
      const night = BigInt(Math.round(acct.nightBalance));
      const dust = BigInt(Math.round(acct.dustBalance));
      const balances: MidnightWalletBalances = {
        night,
        dust,
        dustCap: dust,
        unshielded: { [NIGHT_TOKEN_TYPE]: night },
        shielded: {},
      };
      registry.syncExternalConnection({
        connected: true,
        walletId: "moonproof-dev-wallet",
        transport,
        networkId: "simulator",
        configuration: {
          indexerUri: "wasm://local-simulator",
          indexerWsUri: "wasm://local-simulator",
          proverServerUri: "wasm://in-process-simulator",
          substrateNodeUri: "wasm://local-simulator",
          networkId: "simulator",
        },
        addresses: {
          unshieldedAddress: acct.unshieldedAddress,
          shieldedAddress: acct.shieldedAddress,
          dustAddress: acct.unshieldedAddress.replace(/^mn_addr_/, "mn_dust_"),
          shieldedCoinPublicKey: acct.coinPublicKey,
          shieldedEncryptionPublicKey: acct.coinPublicKey,
        },
        balances,
        accountLabel: acct.name,
      });
      return;
    }

    const sess = host.getLiveSession();
    const snap = host.getLiveWallet();
    if (!sess || !snap) {
      registry.syncExternalConnection({ connected: false });
      return;
    }

    const transport = getLiveTransport(sess);
    registry.syncExternalConnection({
      connected: true,
      walletId: sess.source === "dev-wallet" ? "moonproof-dev-wallet" : sess.walletId,
      transport,
      networkId: sess.target.networkId,
      configuration: {
        indexerUri: sess.target.indexerUrl,
        indexerWsUri: sess.target.indexerUrl.replace(/^http/, "ws"),
        proverServerUri: sess.proofServerUrl,
        substrateNodeUri: sess.target.nodeWsUrl,
        networkId: sess.target.networkId,
      },
      addresses: {
        unshieldedAddress: snap.unshieldedAddress,
        shieldedAddress: snap.shieldedAddress,
        dustAddress: snap.dustAddress,
        shieldedCoinPublicKey: snap.coinPublicKey,
        shieldedEncryptionPublicKey: snap.encryptionPublicKey,
      },
      balances: {
        night: snap.nightBalance,
        dust: snap.dustBalance,
        dustCap: snap.dustCap,
        unshielded: { [NIGHT_TOKEN_TYPE]: snap.nightBalance },
        shielded: snap.shieldedBalances,
      },
      accountLabel: snap.name,
    });
  };

  return {
    registry,
    syncFromHost,
    dispose() {
      stopAnnounce();
      registry.dispose();
    },
  };
}
