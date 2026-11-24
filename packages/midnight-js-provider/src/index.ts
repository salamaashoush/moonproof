/**
 * `@moonproof/midnight-js-provider` — drop-in shim that adapts a
 * Moonproof `WalletTransport` into the standard
 * `@midnight-ntwrk/dapp-connector-api`'s `InitialAPI` + `ConnectedAPI`
 * surface.
 *
 * **For midnight-js dApps**: replace your `window.midnight['lace-mn']`
 * (or whichever wallet you previously detected) with the result of
 * `moonproofMidnightProvider()`. The returned object has the exact
 * same method names and signatures `@midnightntwrk/dapp-connector-api`
 * 4.1 defines.
 *
 * @example
 * ```ts
 * import { moonproofMidnightProvider } from "@moonproof/midnight-js-provider";
 *
 * const initial = await moonproofMidnightProvider({
 *   networkId: "undeployed",
 *   deepLinkCallback: "https://my-dapp.com/wallet-callback",
 * });
 * const api = await initial.connect("undeployed");
 * const { unshieldedAddress } = await api.getUnshieldedAddress();
 * ```
 */

import { connectWallet } from "@moonproof/sdk";
import type {
  WalletProviderOptions,
  WalletTransport,
  ConnectedConfiguration,
  ConnectionStatus,
  DesiredInput,
  DesiredOutput,
  DappProvingProvider,
  HistoryEntry,
  KeyMaterialProvider,
  SignDataOptions,
  Signature,
  TokenType,
  WalletMethodName,
} from "@moonproof/sdk";

/** The `@midnightntwrk/dapp-connector-api` version this shim implements. */
export const API_VERSION = "4.1.0";

const RDNS = "com.moonproof.wallet";
const NAME = "Moonproof Wallet";
const ICON =
  "data:image/svg+xml;utf8," +
  encodeURIComponent(
    `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64">` +
      `<defs><linearGradient id="g" x1="0%" y1="0%" x2="100%" y2="100%">` +
      `<stop offset="0%" stop-color="#6750A4"/><stop offset="100%" stop-color="#8E72D9"/>` +
      `</linearGradient></defs>` +
      `<rect width="64" height="64" rx="14" fill="url(#g)"/>` +
      `<path d="M22 24a14 14 0 1 0 18 18 12 12 0 0 1-18-18z" fill="#fff"/>` +
      `</svg>`,
  );

/** Mirror of `@midnight-ntwrk/dapp-connector-api`'s `InitialAPI`. */
export interface MoonproofInitialAPI {
  rdns: string;
  name: string;
  icon: string;
  apiVersion: string;
  connect(networkId: string): Promise<MoonproofConnectedAPI>;
}

/** Mirror of the standard `WalletConnectedAPI & HintUsage`. */
export interface MoonproofConnectedAPI {
  getShieldedBalances(): Promise<Record<TokenType, bigint>>;
  getUnshieldedBalances(): Promise<Record<TokenType, bigint>>;
  getDustBalance(): Promise<{ cap: bigint; balance: bigint }>;
  getShieldedAddresses(): Promise<{
    shieldedAddress: string;
    shieldedCoinPublicKey: string;
    shieldedEncryptionPublicKey: string;
  }>;
  getUnshieldedAddress(): Promise<{ unshieldedAddress: string }>;
  getDustAddress(): Promise<{ dustAddress: string }>;
  getTxHistory(pageNumber: number, pageSize: number): Promise<HistoryEntry[]>;
  balanceUnsealedTransaction(
    tx: string,
    options?: { payFees?: boolean },
  ): Promise<{ tx: string }>;
  balanceSealedTransaction(
    tx: string,
    options?: { payFees?: boolean },
  ): Promise<{ tx: string }>;
  makeTransfer(
    desiredOutputs: DesiredOutput[],
    options?: { payFees?: boolean },
  ): Promise<{ tx: string }>;
  makeIntent(
    desiredInputs: DesiredInput[],
    desiredOutputs: DesiredOutput[],
    options: { intentId: number | "random"; payFees: boolean },
  ): Promise<{ tx: string }>;
  signData(data: string, options: SignDataOptions): Promise<Signature>;
  submitTransaction(tx: string): Promise<void>;
  getProvingProvider(km: KeyMaterialProvider): Promise<DappProvingProvider>;
  getConfiguration(): Promise<ConnectedConfiguration>;
  getConnectionStatus(): Promise<ConnectionStatus>;
  hintUsage(methodNames: WalletMethodName[]): Promise<void>;
}

/**
 * Build the InitialAPI. The transport is created lazily in
 * `connect()` so the dApp can call this at module load without
 * eagerly probing.
 */
export async function moonproofMidnightProvider(
  opts: WalletProviderOptions = {},
): Promise<MoonproofInitialAPI> {
  return {
    rdns: RDNS,
    name: NAME,
    icon: ICON,
    apiVersion: API_VERSION,
    connect: async (networkId: string) => {
      const transport = await connectWallet({ ...opts, networkId });
      // Connect call ensures the dApp landed on the right network +
      // primes the per-origin allow-list inside the wallet.
      await transport.getConnectionStatus().catch(() => undefined);
      return connectedAPI(transport, networkId);
    },
  };
}

/**
 * The connected API over an already-open transport. `networkId` stands
 * in for a connection status that does not name its network.
 */
export function connectedAPI(t: WalletTransport, networkId: string): MoonproofConnectedAPI {
  return {
    getShieldedBalances: () => t.getShieldedBalances(),
    getUnshieldedBalances: () => t.getUnshieldedBalances(),
    getDustBalance: () => t.getDustBalance(),
    getShieldedAddresses: () => t.getShieldedAddresses(),
    getUnshieldedAddress: () => t.getUnshieldedAddress(),
    getDustAddress: () => t.getDustAddress(),
    getTxHistory: (pageNumber, pageSize) => t.getTxHistory(pageNumber, pageSize),
    balanceUnsealedTransaction: (tx, options) =>
      t.balanceUnsealedTransaction(tx, options),
    balanceSealedTransaction: (tx, options) =>
      t.balanceSealedTransaction(tx, options),
    makeTransfer: (desiredOutputs, options) =>
      t.makeTransfer(desiredOutputs, options),
    makeIntent: (desiredInputs, desiredOutputs, options) =>
      t.makeIntent(desiredInputs, desiredOutputs, options),
    signData: (data, options) => t.signData(data, options),
    submitTransaction: (tx) => t.submitTransaction(tx),
    getProvingProvider: (km) => t.getProvingProvider(km),
    getConfiguration: () => t.getConfiguration(),
    getConnectionStatus: async () => {
      const status = await t.getConnectionStatus();
      // Pin networkId on the status reply for callers that pass
      // through unchanged.
      if ("networkId" in status) return status;
      return { status: "connected", networkId } as ConnectionStatus;
    },
    hintUsage: (methodNames) => t.hintUsage(methodNames),
  };
}

/**
 * Convenience: in browser environments, install the provider on
 * `window.midnight['moonproof']` per CAIP-372. Returns the same
 * InitialAPI for the caller.
 */
export async function installWindowMidnight(
  opts: WalletProviderOptions = {},
): Promise<MoonproofInitialAPI> {
  const initial = await moonproofMidnightProvider(opts);
  // eslint-disable-next-line @typescript-eslint/no-explicit-any
  const w = globalThis as any;
  if (typeof w !== "undefined") {
    w.midnight = w.midnight ?? {};
    w.midnight["moonproof"] = initial;
  }
  return initial;
}
