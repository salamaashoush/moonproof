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

/** What each segment of an included transaction did, by segment id. */
export type ExecutionStatus = Record<number, "Success" | "Failure">;

export type TxStatus =
  | { status: "finalized"; executionStatus: ExecutionStatus }
  | { status: "confirmed"; executionStatus: ExecutionStatus }
  | { status: "pending" }
  | { status: "discarded" };

export interface HistoryEntry {
  /** Hex hash of the transaction. */
  txHash: string;
  txStatus: TxStatus;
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
 * `WalletConnectedAPI & HintUsage` from `@midnightntwrk/dapp-connector-api`
 * 4.1.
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
  getTxHistory(pageNumber: number, pageSize: number): Promise<HistoryEntry[]>;

  /**
   * Tell the wallet which methods the dApp is about to use; the wallet
   * may ask the user for all of them at once and resolves after.
   */
  hintUsage(methodNames: WalletMethodName[]): Promise<void>;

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

/** A method of the connected API a dApp can hint it will use. */
export type WalletMethodName = Exclude<keyof MoonproofWalletAPI, "hintUsage">;

/**
 * Represents a transport implementation — one of in-process, loopback
 * HTTP, or deep-link. Each transport handles its own auth gating;
 * read methods may resolve synchronously while privileged methods
 * await the wallet's approval modal.
 */
export interface WalletTransport extends MoonproofWalletAPI {
  /** Human-readable transport name — for logs / dApp UX hints. */
  readonly name: "in-process" | "injected" | "loopback" | "deep-link";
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
   * A wallet to run in this process with `@moonproof/node`.
   * When set, `connectWallet` uses the in-process transport.
   */
  inProcess?: InProcessWalletOptions;
  /**
   * Specific `window.midnight[key]` provider key (e.g. `"moonproof"` or `"mnLace"`)
   * when using an injected browser wallet extension.
   */
  injectedKey?: string;
  /**
   * Forced transport selection. By default `connectWallet` uses the
   * in-process transport when `inProcess` is set, then an injected
   * `window.midnight` wallet in browsers, then probes loopback,
   * then falls back to deep-link.
   */
  forceTransport?: "in-process" | "injected" | "loopback" | "deep-link";
}

/** Structural network config accepted by in-process wallet transports. */
export interface NetworkConfigLike {
  readonly networkId: string;
  readonly indexerUrl?: string;
  readonly indexerHttpUrl?: string;
  readonly nodeUrl?: string;
  readonly proofServerUrl?: string;
  readonly [key: string]: unknown;
}

/** The wallet the in-process transport opens. */
export interface InProcessWalletOptions {
  /** A preset name (`"localdev"`, `"preview"`, …) or a full `NetworkConfig`. */
  network: string | NetworkConfigLike;
  /** Hex master seed. Exactly one of `seedHex` and `mnemonic`. */
  seedHex?: string;
  mnemonic?: string;
  mnemonicPassphrase?: string;
  /** Prove through this proof server instead of in process. */
  proofServerUrl?: string;
}
