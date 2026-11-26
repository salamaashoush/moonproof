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

/** NIGHT, the native unshielded token. */
export const NIGHT: Token;

/** A compiled contract held in memory. */
export class Artifact implements CompiledContract {
  private constructor();
  /**
   * The contract `name` from its `runtime-ir.cbor` and the verifier key
   * of each provable circuit.
   */
  static fromBytes(
    name: string,
    runtimeIr: Uint8Array,
    verifierKeys: Record<string, Uint8Array>,
  ): Artifact;
  readonly name: string;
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
 * the URL's last path segment.
 */
export function load(url: string | URL, name?: string): Promise<Artifact>;

/** A new in-page simulator: contracts run without proofs, fees or a node. */
export function simulator(): Simulator;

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
