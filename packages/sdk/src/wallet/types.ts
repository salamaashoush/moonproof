/**
 * Type surface for the dApp-facing Moonproof wallet provider.
 *
 * Mirrors `@midnight-ntwrk/dapp-connector-api` v4's `WalletConnectedAPI`
 * so an existing midnight-js dApp can swap in `@moonproof/sdk`'s
 * `WalletProvider` (or the dedicated compat shim
 * `@moonproof/midnight-js-provider`) with no method renames.
 *
 * This file defines the surface; transports implement it and a
 * factory selects the appropriate transport at runtime
 * (in-process / loopback / deep-link).
 */

/** Token type identifier (hex string per Midnight ledger conventions). */
export type TokenType = string;

export interface DesiredOutput {
  kind: "shielded" | "unshielded";
  type: TokenType;
  value: bigint;
  recipient: string;
}

export interface DesiredInput {
  kind: "shielded" | "unshielded";
  type: TokenType;
  value: bigint;
}

export interface SignDataOptions {
  encoding: "hex" | "base64" | "text";
  keyType: "unshielded";
}

export interface Signature {
  data: string;
  /** 64-byte `r || s`, hex. */
  signature: string;
  /** 32-byte x-only key for `schnorr_bip340`, 33-byte SEC1 compressed for ECDSA, hex. */
  verifyingKey: string;
  /** Absent means `schnorr_bip340` (dapp-connector-api 4.1). */
  scheme?: "ecdsa_secp256k1_sha256" | "schnorr_bip340";
}

export interface ConnectedConfiguration {
  indexerUri: string;
  indexerWsUri: string;
  proverServerUri?: string;
  substrateNodeUri: string;
  networkId: string;
}

export type ConnectionStatus =
  | { status: "connected"; networkId: string }
  | { status: "disconnected" };

export interface KeyMaterialProvider {
  getZKIR(circuitKeyLocation: string): Promise<Uint8Array>;
  getProverKey(circuitKeyLocation: string): Promise<Uint8Array>;
  getVerifierKey(circuitKeyLocation: string): Promise<Uint8Array>;
}

export interface ProvingProvider {
  check(
    serializedPreimage: Uint8Array,
    keyLocation: string,
  ): Promise<(bigint | undefined)[]>;
  prove(
    serializedPreimage: Uint8Array,
    keyLocation: string,
    overwriteBindingInput?: bigint,
  ): Promise<Uint8Array>;
}

/**
 * Subset of `WalletConnectedAPI` Moonproof v1 implements. Extends as
 * the wallet-session surface gains methods.
 *
 * Privileged methods (`makeTransfer` / `signData` / `submitTransaction`
 * / etc.) always pop the wallet's approval modal — the call hangs
 * until the user resolves.
 */
export interface MoonproofWalletAPI {
  // Connection / metadata.
  getConfiguration(): Promise<ConnectedConfiguration>;
  getConnectionStatus(): Promise<ConnectionStatus>;

  // Read-only.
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

  // Privileged.
  makeTransfer(
    desiredOutputs: DesiredOutput[],
    options?: { payFees?: boolean },
  ): Promise<{ tx: string }>;
  makeIntent(
    desiredInputs: DesiredInput[],
    desiredOutputs: DesiredOutput[],
    options: { intentId: number | "random"; payFees: boolean },
  ): Promise<{ tx: string }>;
  balanceUnsealedTransaction(
    tx: string,
    options?: { payFees?: boolean },
  ): Promise<{ tx: string }>;
  balanceSealedTransaction(
    tx: string,
    options?: { payFees?: boolean },
  ): Promise<{ tx: string }>;
  signData(data: string, options: SignDataOptions): Promise<Signature>;
  submitTransaction(tx: string): Promise<void>;
  getProvingProvider(km: KeyMaterialProvider): Promise<ProvingProvider>;
}

/**
 * Represents a transport implementation — one of in-process, loopback
 * HTTP, or deep-link. Each transport handles its own auth gating;
 * read methods may resolve synchronously while privileged methods
 * await the wallet's approval modal.
 */
export interface WalletTransport extends MoonproofWalletAPI {
  /** Human-readable transport name — for logs / dApp UX hints. */
  readonly name: "in-process" | "loopback" | "deep-link";
  /** Disposes any IPC / connection state. Idempotent. */
  close(): Promise<void>;
}

/**
 * Options accepted by `connectWallet` / transport-specific factories.
 */
export interface WalletProviderOptions {
  /**
   * Origin string the wallet should attribute requests to. Defaults
   * to `globalThis.location?.origin` in the browser, otherwise the
   * dApp's package name.
   */
  origin?: string;
  /** Network the dApp wants to connect against. */
  networkId?: string;
  /**
   * Loopback URL override (for self-hosted scenarios). Defaults to
   * `http://127.0.0.1:6301`.
   */
  loopbackUrl?: string;
  /**
   * Deep-link callback URL. Required for the deep-link transport —
   * the wallet redirects here after each call, with `?id=…&result=…`
   * (or `&error=…`). The dApp must implement a route at this URL
   * that resolves the corresponding pending Promise.
   */
  deepLinkCallback?: string;
  /**
   * Forced transport selection. By default `connectWallet` probes
   * transports in priority order (in-process → loopback → deep-link).
   */
  forceTransport?: "in-process" | "loopback" | "deep-link";
}
