// `@moonproof/node` in a browser: the chain API over the same core as
// on Node and Bun, compiled to WebAssembly. Contracts deploy and call on
// an in-page simulator; project contracts load from where they are
// served.

import type {
  Chain as ChainOf,
  CompiledContract,
  Contract as ContractOf,
  ContractShape,
  Receipt as ReceiptOf,
  Simulator,
  Token,
  UntypedContract,
} from "./moonproof";

export type {
  Account,
  CompiledContract,
  ContractEvent,
  ContractShape,
  Contracts,
  Deploy,
  DeployOptions,
  Effects,
  HolderRef,
  JoinOptions,
  Landed,
  Simulator,
  Token,
  UntypedContract,
  Witnesses,
} from "./moonproof";

/** Resolves once the underlying WebAssembly module is instantiated. */
export const ready: Promise<unknown>;

/** NIGHT, the native unshielded token. */
export const NIGHT: Token;

/** A compiled contract held in memory. */
export class Artifact<S extends ContractShape = UntypedContract> implements CompiledContract<S> {
  private constructor();
  readonly __shape?: S;
  /**
   * The contract `name` from its `runtime-ir.cbor` and the verifier key
   * of each provable circuit.
   */
  static fromBytes<S extends ContractShape = UntypedContract>(
    name: string,
    runtimeIr: Uint8Array,
    verifierKeys: Record<string, Uint8Array>,
    baseUrl?: string,
  ): Artifact<S>;
  readonly name: string;
  /** The base URL this artifact was loaded from, when fetched over HTTP. */
  readonly url: string | undefined;
  readonly circuits: string[];
  /** The exported circuits that are proven, and so have keys. */
  readonly provable: string[];
  readonly ledger: string[];
  readonly witnesses: string[];
  /** Release its memory now rather than when it is collected. */
  free(): void;
}

/**
 * Load the compiled contract served at `url`: the directory
 * `moonproof build` writes, holding `compiler/runtime-ir.cbor` (or
 * `runtime-ir.cbor`) and `keys/<circuit>.verifier`. `name` defaults to
 * the URL's last path segment. Pass a generated `<Contract>Shape` type
 * parameter (e.g. `load<BboardShape>("/zk/bboard")`) to type subsequent
 * `chain.deploy` and `chain.join` calls.
 */
export function load<S extends ContractShape = UntypedContract>(
  url: string | URL,
  name?: string,
): Promise<Artifact<S>>;

/** A new in-page simulator: contracts run without proofs, fees or a node. */
export function simulator(): Simulator;

/**
 * The subset of `@midnight-ntwrk/dapp-connector-api`'s `ConnectedAPI`
 * (or `@moonproof/node`'s `ConnectedWallet`) that `connect()` uses to
 * balance and submit contract transactions.
 */
export interface BrowserWalletConnector {
  getConfiguration():
    | Promise<{
        indexerUri: string;
        proverServerUri?: string | null;
        networkId: string;
      }>
    | {
        indexerUri: string;
        proverServerUri?: string | null;
        networkId: string;
      };
  getShieldedAddresses():
    | Promise<{
        shieldedCoinPublicKey: string;
        shieldedEncryptionPublicKey: string;
      }>
    | {
        shieldedCoinPublicKey: string;
        shieldedEncryptionPublicKey: string;
      };
  getUnshieldedAddress():
    | Promise<{ unshieldedAddress: string } | string>
    | { unshieldedAddress: string }
    | string;
  balanceUnsealedTransaction(
    tx: string,
    options?: { payFees?: boolean } | boolean,
  ): Promise<{ tx: string } | string>;
  submitTransaction(tx: string): Promise<void>;
  getUnshieldedBalances?(): Promise<Record<string, bigint | string>>;
}

/** Browser private-state persistence target for `connect()`. */
export type BrowserPrivateStateOption =
  | "memory"
  | "localStorage"
  | "sessionStorage"
  | {
      storage?: {
        getItem(key: string): string | null;
        setItem(key: string, value: string): void;
      };
      prefix?: string;
    };

/** Optional overrides when connecting a browser chain to a wallet. */
export interface BrowserConnectOptions {
  /** Override `wallet.getConfiguration().proverServerUri`. */
  proofServerUrl?: string;
  /** Override `wallet.getConfiguration().indexerUri`. */
  indexerUrl?: string;
  /** Override `wallet.getConfiguration().networkId`. */
  networkId?: string;
  /** Override the base URL used to fetch `keys/*.prover` and `zkir/*.bzkir`. */
  zkConfigUrl?: string | ((contractName: string) => string | undefined);
  /** Display name for the connected wallet's account (defaults to `"wallet"`). */
  accountName?: string;
  /**
   * Private state storage: `"memory"` (default), `"localStorage"`,
   * `"sessionStorage"`, or a custom Web Storage adapter.
   */
  privateState?: BrowserPrivateStateOption;
}

/**
 * Connect to a Midnight network using a connected wallet (standard dApp
 * connector API or `@moonproof/node`'s `ConnectedWallet`), proving
 * through an HTTP proof server and fetching contract ZK keys by URL.
 */
export function connect(
  wallet: BrowserWalletConnector,
  options?: BrowserConnectOptions,
): Promise<Chain>;

/** A deployed contract, calling its circuits as one account. */
export type Contract<S extends ContractShape = UntypedContract, PS = unknown> = ContractOf<S, PS>;
/** The class every deployed contract is an instance of. */
export const Contract: abstract new () => ContractOf<any, any>;

/** What a circuit call returned and did. */
export type Receipt<R = unknown> = ReceiptOf<R>;
/** The class every receipt is an instance of. */
export const Receipt: abstract new () => ReceiptOf;

/** A chain to deploy contracts on. */
export type Chain = ChainOf;
/** The class every chain is an instance of. */
export const Chain: abstract new () => ChainOf;

export type * from "./indexer";

export {
  version,
  // Indexer
  IndexerClient,
  BlockStream,
  ContractActionStream,
  DustGenerationsStream,
  DustLedgerEventStream,
  DustNullifierStream,
  ShieldedNullifierStream,
  ShieldedTxStream,
  UnshieldedTxStream,
  ZswapLedgerEventStream,
  openBlockSubscription,
  openContractActionSubscription,
  openDustGenerationsSubscription,
  openDustLedgerEventSubscription,
  openDustNullifierSubscription,
  openShieldedNullifierSubscription,
  openShieldedTxSubscription,
  openUnshieldedTxSubscription,
  openZswapLedgerEventSubscription,
  // Wallet classes & enums
  Role,
  UpdateStatus,
  HdWallet,
  MidnightBech32M,
  ShieldedCoinPublicKey,
  ShieldedEncryptionPublicKey,
  ShieldedEncryptionSecretKey,
  ShieldedAddress,
  UnshieldedAddress,
  DustAddress,
  ZswapSecretKeys,
  DustSecretKey,
  DustPublicKey,
  DustParameters,
  ShieldedState,
  UnshieldedState,
  DustState,
  FacadeState,
  Wallet,
  ConnectedWallet,
  // Wallet functions
  networkIdMainNet,
  networkIdTestNet,
  networkIdDevNet,
  networkIdUndeployed,
  networkIdQaNet,
  networkIdPreview,
  networkIdPreProd,
  networkIdCustom,
  protocolVersionMinSupported,
  protocolVersionMaxSupported,
  syncProgressDefault,
  listNetworkPresets,
  networkPreset,
  networkFaucetUrl,
  networkIsMainnet,
  networkIsFundClass,
  makeTokenType,
  parseAmount,
  normalizeAmount,
  amountFromU128,
  amountFromI128,
  amountTryToU128,
  amountTryToI128,
  amountIsPositive,
  amountIsNegative,
  amountIsZero,
  amountAbs,
  amountCheckedAdd,
  amountCheckedSub,
  amountCheckedMul,
  amountCheckedNeg,
  transactionCostModelZero,
  genesisMintWalletSeedHex,
  primarySegmentId,
  buildTransferRecipe,
  revertTransaction,
  revertFailedSegments,
  signTransferRecipe,
  balanceDustFee,
  serializeFinalizedTransaction,
  fetchChainParameters,
  submitFinalized,
  buildInitSwapRecipe,
  buildRegistrationRecipe,
  buildDeregistrationRecipe,
  foldDustEvents,
  foldShieldedTicks,
  foldUnshieldedTicks,
  finalizeUnprovenTransaction,
  facadeProgressIsConnected,
  facadeProgressIsStrictlyComplete,
  facadeProgressIsCompleteWithin,
  facadeProgressMinAppliedIndex,
  facadeProgressMaxHighestIndex,
} from "./index";

export type {
  HDWallet,
  MidnightBech32m,
  BalanceSummary,
  ChainParameters,
  CombinedTokenTransfer,
  ConnectedWalletOptions,
  ConnectorConfiguration,
  DappHistoryEntry,
  DappSignature,
  DappTxStatus,
  DesiredInput,
  DesiredOutput,
  DustBalance,
  DustStateChangesBytes,
  FacadeSyncProgress,
  FinalizedTransactionRecipe,
  MakeIntentOptions,
  NetworkConfig,
  NetworkId,
  ProtocolVersion,
  RegistrationParams,
  RoleSecretKey,
  ShieldedAddresses,
  ShieldedTokenTransfer,
  SignDataOptions,
  SignedDataOutput,
  SignedRegistrationRecipe,
  SimpleCoin,
  SubmissionEventResult,
  SwapOptions,
  SwapSigningKeys,
  SyncProgress,
  TokenType,
  TransactionCostModel,
  TransferOptions,
  TransferSigningKeys,
  UnprovenTransactionRecipe,
  UnshieldedTokenTransfer,
  UnshieldedUpdate,
  UnshieldedUtxo,
  UtxoId,
  UtxoMeta,
  UtxoWithMeta,
} from "./index";
