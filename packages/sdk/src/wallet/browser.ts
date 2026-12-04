/**
 * Browser entry point for `@moonproof/sdk/wallet` — zero `node:*` imports.
 * Exports `connectWallet` (auto-selecting injected / loopback / deep-link),
 * CAIP-372 `window.midnight` discovery, and `MidnightWalletRegistry`.
 */

import { DeepLinkTransport } from "./transports/deep-link.js";
import { InjectedTransport } from "./transports/injected.js";
import { LoopbackTransport } from "./transports/loopback.js";
import type { WalletProviderOptions, WalletTransport } from "./types.js";

export async function connectWallet(
  opts: WalletProviderOptions = {},
): Promise<WalletTransport> {
  const force = opts.forceTransport;
  if (force === "injected") {
    return InjectedTransport.open(opts);
  }
  if (force === "loopback") {
    return new LoopbackTransport(opts);
  }
  if (force === "deep-link") {
    return new DeepLinkTransport(opts);
  }
  if (force === "in-process") {
    throw new Error(
      "In-process Node N-API wallet transport is not available in browsers. Use an injected wallet (window.midnight), loopback, or the browser WASM worker.",
    );
  }

  if (InjectedTransport.hasProvider(opts.injectedKey)) {
    return InjectedTransport.open(opts);
  }
  if (await LoopbackTransport.probe(opts)) {
    return new LoopbackTransport(opts);
  }
  if (opts.deepLinkCallback) {
    return new DeepLinkTransport(opts);
  }
  throw new Error(
    "Midnight wallet not detected. Connect Lace Midnight or Moonproof Wallet (window.midnight), or start Moonproof Desktop (127.0.0.1:6301).",
  );
}

export { LoopbackTransport, DeepLinkTransport, InjectedTransport };
export { buildDeepLinkUrl } from "./transports/deep-link.js";
export type { InjectedInitialAPI } from "./transports/injected.js";
export {
  DEFAULT_READ_HINTS,
  MIDNIGHT_ANNOUNCE_PROVIDER_EVENT,
  MIDNIGHT_REQUEST_PROVIDER_EVENT,
  announceMidnightProvider,
  builtinMidnightWallets,
  createUniversalPairingSession,
  ctrlWalletAdapter,
  discoverMidnightProviders,
  eternlWalletAdapter,
  geroWalletAdapter,
  injectedWalletAdapter,
  laceWalletAdapter,
  loopbackWalletAdapter,
  moonproofExtensionAdapter,
  moonproofUniversalAdapter,
  nufiWalletAdapter,
  oneAmWalletAdapter,
  type DetectedMidnightWallet,
  type MidnightProviderDetail,
  type MidnightSavedAccount,
  type MidnightWalletAdapter,
  type MidnightWalletKind,
  type UniversalPairingSession,
} from "./discovery.js";
export {
  MidnightWalletRegistry,
  formatDustAmount,
  formatNightAmount,
  type DetectMidnightWalletsOptions,
  type MidnightConnectionState,
  type MidnightWalletAddresses,
  type MidnightWalletBalances,
  type MidnightWalletRegistryOptions,
  type StorageLike,
} from "./registry.js";
export type {
  ConnectedConfiguration,
  ConnectionStatus,
  DesiredInput,
  DesiredOutput,
  ExecutionStatus,
  HistoryEntry,
  InProcessWalletOptions,
  KeyMaterialProvider,
  MoonproofWalletAPI,
  ProvingProvider as DappProvingProvider,
  SignDataOptions,
  Signature,
  TokenType,
  TxStatus,
  WalletMethodName,
  WalletProviderOptions,
  WalletTransport,
} from "./types.js";
