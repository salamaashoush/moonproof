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
} from "./provider.js";
export { buildDeepLinkUrl } from "./transports/deep-link.js";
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
