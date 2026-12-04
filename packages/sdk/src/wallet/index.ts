/**
 * `@moonproof/sdk/wallet` — dApp-facing wallet provider surface.
 *
 * See `connectWallet` for the auto-selecting entry point. The
 * underlying `WalletConnectedAPI`-shaped surface is documented in
 * [`types.ts`](./types).
 */

export {
  connectWallet,
  LoopbackTransport,
  DeepLinkTransport,
  InProcessTransport,
  InjectedTransport,
} from "./provider.js";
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
