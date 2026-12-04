/**
 * @moonproof/sdk — ZK proof generation SDK for the Midnight blockchain.
 *
 * Drop-in replacement for `@midnightntwrk/midnight-js-http-client-proof-provider`.
 *
 * @example
 * ```ts
 * // Drop-in replacement for official HTTP proof provider
 * // Before: import { httpClientProofProvider } from "@midnightntwrk/midnight-js-http-client-proof-provider";
 * // After:
 * import { httpClientProofProvider } from "@moonproof/sdk";
 *
 * const proofProvider = httpClientProofProvider(url, zkConfigProvider);
 *
 * // Or use the local native prover (same API, no network)
 * import { localProofProvider } from "@moonproof/sdk";
 * const proofProvider = localProofProvider();
 * ```
 *
 * @packageDocumentation
 */

// Types
export type {
  KeyMaterialSource,
  ProvingProvider,
  ProvingProviderConfig,
  ProofProvider,
  ProveTxConfig,
  UnprovenTx,
  UnboundTx,
  CircuitInfo,
} from "./types.js";

// Drop-in factory functions (match @midnightntwrk/midnight-js-http-client-proof-provider)
export {
  httpClientProvingProvider,
  httpClientProofProvider,
} from "./http-provider.js";

export type { HttpProofProviderOptions } from "./http-provider.js";

// Local native prover factory functions
export {
  localProvingProvider,
  localProofProvider,
} from "./local-provider.js";

export type { LocalProofProviderOptions } from "./local-provider.js";

// CLI subprocess prover factory functions — shells out to the
// `moonproof` binary, no NAPI link required.
export { cliProvingProvider, cliProofProvider } from "./cli-provider.js";

export type { CliProofProviderOptions } from "./cli-provider.js";

// App-aware provider (auto-launches Moonproof app via deep link)
export {
  appProvingProvider,
  appProofProvider,
} from "./app-provider.js";

export type { AppProviderOptions } from "./app-provider.js";

// Classes (for advanced use cases: fallback, custom composition)
export { HttpProofProvider } from "./http-provider.js";
export type { HttpClientProofProviderOptions } from "./http-provider.js";
export { LocalProofProvider } from "./local-provider.js";
export { FallbackProofProvider } from "./fallback-provider.js";
export { AppProofProvider } from "./app-provider.js";
export { CliProofProvider } from "./cli-provider.js";

// Lower-level helpers
export { createProofProvider } from "./proof-provider.js";
export { keyMaterialResolver } from "./key-material.js";

// Re-export native prover for direct access
export { MoonproofProver, initTracing } from "@moonproof/node";

// dApp-facing wallet provider — auto-selects loopback / deep-link
// transport so dApps don't branch on environment. Mirrors
// @midnightntwrk/dapp-connector-api's WalletConnectedAPI shape.
export {
  connectWallet,
  LoopbackTransport,
  DeepLinkTransport,
  InProcessTransport,
  InjectedTransport,
  buildDeepLinkUrl,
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
  MidnightWalletRegistry,
  formatDustAmount,
  formatNightAmount,
} from "./wallet/index.js";

export type {
  ConnectedConfiguration,
  ConnectionStatus,
  DesiredInput,
  DesiredOutput,
  ExecutionStatus,
  HistoryEntry,
  InProcessWalletOptions,
  InjectedInitialAPI,
  KeyMaterialProvider,
  MoonproofWalletAPI,
  DappProvingProvider,
  SignDataOptions,
  Signature,
  TokenType,
  TxStatus,
  WalletMethodName,
  WalletProviderOptions,
  WalletTransport,
  DetectedMidnightWallet,
  DetectMidnightWalletsOptions,
  MidnightProviderDetail,
  MidnightSavedAccount,
  MidnightWalletAdapter,
  MidnightWalletKind,
  MidnightConnectionState,
  MidnightWalletAddresses,
  MidnightWalletBalances,
  MidnightWalletRegistryOptions,
  StorageLike,
} from "./wallet/index.js";
