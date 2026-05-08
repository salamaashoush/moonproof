/* auto-injected header — extends the napi-generated `index.d.ts` */

/**
 * Dynamic value enum surfaced to JS as native types:
 * `null` / `boolean` / `bigint` / `string` / `Uint8Array` /
 * `Array<RuntimeValue>` / `{ [k: string]: RuntimeValue }`.
 *
 * Mirrors `moonproof_runtime_ir::RuntimeValue`. Bytes ride as
 * `Uint8Array` (works on both Node and browsers; `Buffer` is a
 * `Uint8Array` subclass so passing a `Buffer` is also accepted).
 * Int rides as `bigint`, Object rides as plain object, Array rides
 * as JS array.
 */
export type RuntimeValue =
  | null
  | boolean
  | bigint
  | string
  | Uint8Array
  | Array<RuntimeValue>
  | { [key: string]: RuntimeValue };export declare class ContractRuntimeState {
  /**
   * Construct from a contract address (32 raw bytes OR
   * tagged-serialized) and an initial [`ContractStateHandle`].
   */
  constructor(addressBytes: Uint8Array, initialState: ContractStateHandle)
  /**
   * Lower-case 64-char hex of the contract address — matches the
   * indexer's wire convention.
   */
  addressHex(): string
  /** Tagged-serialized contract address bytes. */
  addressBytes(): Uint8Array
  /** Current (latest-observed) `ContractState` as a [`ContractStateHandle`]. */
  currentState(): ContractStateHandle
  /** Tx id of the most recently folded `contractAction` tick, if any. */
  lastObservedTxId(): number | null
  /** Block height of the most recently folded tick, if any. */
  lastObservedBlockHeight(): number | null
  /**
   * Fold a newly-observed `contractAction` tick — updates the
   * state and the `(tx_id, block_height)` markers if the new
   * values are monotonically newer.
   */
  applyObserved(newState: ContractStateHandle, txId: number, blockHeight: number): void
}

export declare class ContractStateHandle {
  /** Construct from a hex-encoded tagged-serialized `ContractState`. Schema-less. */
  static fromHex(hexStr: string): ContractStateHandle
  /**
   * Construct from tagged-serialized bytes (the indexer's
   * `contractAction.state` field after hex-decode). Schema-less —
   * use `fromBytesWithSchemas` if you intend to call
   * `readCellField` / `readMapField` / `readSetField` /
   * `readListField`.
   */
  static fromBytes(bytes: Uint8Array): ContractStateHandle
  /**
   * Construct from tagged-serialized bytes plus the executable's
   * parsed-once ledger schemas. Required for typed `readCellField`
   * / `readMapField` / `readSetField` / `readListField` dispatch.
   */
  static fromBytesWithSchemas(bytes: Uint8Array, schemas: LedgerSchemas): ContractStateHandle
  /** Hex-encoded variant of `fromBytesWithSchemas`. */
  static fromHexWithSchemas(hexStr: string, schemas: LedgerSchemas): ContractStateHandle
  toHex(): string
  toBytes(): Uint8Array
  /**
   * Read a `Counter`-storage ledger field at `index`. Always 8-byte
   * unsigned integer; returns `BigInt`. Schema-independent.
   */
  readCounterField(index: number): bigint
  /**
   * Read a `Cell<T>`-storage ledger field at `index`. Requires
   * schemas bound via `fromBytesWithSchemas`.
   */
  readCellField(index: number): RuntimeValue
  /**
   * Read a `Map<K, V>`-storage ledger field at `index`. Returns one
   * `MapEntry` per stored key. An empty value buffer (the on-chain
   * `Set<T>` pattern: `Map<T, Null>`) decodes as
   * `moonproof_runtime_ir::RuntimeValue::Null`. Requires schemas
   * bound via `fromBytesWithSchemas`.
   */
  readMapField(index: number): Array<MapEntry>
  /** Read a `Set<T>`-storage ledger field at `index`. Requires schemas bound. */
  readSetField(index: number): Array<RuntimeValue>
  /** Read a `List<T>`-storage ledger field at `index`. Requires schemas bound. */
  readListField(index: number): Array<RuntimeValue>
  /** Read a `MerkleTree<depth, T>`-storage ledger field at `index`. */
  readMerkleTreeField(index: number): MerkleTreeSnapshot
  /**
   * Read a `HistoricMerkleTree<depth, T>`-storage ledger field at
   * `index`.
   */
  readHistoricMerkleTreeField(index: number): HistoricMerkleTreeSnapshot
  /**
   * Untyped read — returns the inline `StateValue` at `index`
   * reified as a `RuntimeValue` via the descriptor walker. Useful
   * for tooling / introspection where the caller passes the
   * descriptor JSON externally.
   */
  projectFieldAsRuntimeValue(index: number, descriptorJson: string): RuntimeValue
}

/**
 * Opaque handle around the executable's parsed-once
 * `Vec<LedgerFieldSchema>`. JS code only passes it through —
 * `ContractStateHandle.fromBytesWithSchemas` consumes it, no
 * JS-side introspection required.
 */
export declare class LedgerSchemas {}

export declare class IrExecutable {
  /**
   * Build from a parsed `runtime-ir.cbor` byte slice plus a JS
   * witnesses dispatcher.
   */
  static fromCborSlice(cbor: Uint8Array, witnesses: Witnesses): IrExecutable
  /**
   * Build from a path on disk (Node-only convenience). Browser
   * callers should use [`from_cbor_slice`] with a fetched buffer.
   */
  static fromPath(path: string, witnesses: Witnesses): IrExecutable
  /**
   * Attach per-circuit verifier keys. Required for the resulting
   * deploy to pass `Transaction::well_formed` against a real
   * ledger. Map keys are circuit names matching `circuits[].name` /
   * `register-operations` in the IR.
   */
  setVerifierKeys(keys: Record<string, Uint8Array>): void
  /** Names of the IR's provable circuits (exported AND proof-bearing). */
  provableCircuitIds(): Array<string>
  /** All circuit names declared by the IR (provable + helpers). */
  circuitNames(): Array<string>
  /** All witness names declared by the IR. */
  witnessNames(): Array<string>
  /**
   * All ledger field names declared by the IR (in declaration
   * order — index N corresponds to field N).
   */
  ledgerFieldNames(): Array<string>
  /**
   * Opaque handle to the parsed-once ledger schemas. Pass into
   * `ContractStateHandle.fromBytesWithSchemas` to build a
   * schema-aware state handle whose `read*Field` methods need no
   * descriptor-JSON arg.
   */
  ledgerSchemas(): LedgerSchemas
  /**
   * Run the contract's constructor off-chain. `args` follow the
   * IR's constructor argument signature: pass `null` for a no-arg
   * constructor, an array for positional, or an object keyed by
   * argument name for named.
   */
  initialize(ctx: NapiConstructorContext, args: RuntimeValue): Promise<NapiInitializeResult>
  /**
   * Run a provable circuit off-chain. `args` follow the circuit's
   * argument signature.
   */
  executeCircuit(circuitName: string, ctx: NapiCircuitCallContext, contractStateBytes: Uint8Array, args: RuntimeValue): Promise<NapiExecuteCircuitResult>
}

export declare class RuntimeIrHandle {
  /** Load a `runtime-ir.cbor` from a UTF-8 file path. */
  static fromPath(path: string): RuntimeIrHandle
  /** Parse an in-memory CBOR byte buffer. */
  static fromCbor(bytes: Uint8Array): RuntimeIrHandle
  /** Top-level metadata block. */
  contractMetadata(): ContractMetadata
  compilerVersion(): string
  schemaVersion(): number
  languageVersion(): string
  runtimeVersion(): string
  /** Names of every circuit declared in the IR. */
  circuitNames(): Array<string>
  /** Names of every witness declared in the IR. */
  witnessNames(): Array<string>
  /** Names of every ledger field declared in the IR. */
  ledgerFieldNames(): Array<string>
  /** Names of every native declared in the IR. */
  nativeNames(): Array<string>
  /** Typed signatures of every circuit. */
  circuitSignatures(): Array<CircuitSignature>
  /** Typed signatures of every witness. */
  witnessSignatures(): Array<WitnessSignature>
  /** Typed signatures of every native. */
  nativeSignatures(): Array<NativeSignature>
  /** Ledger schema fields. */
  ledgerFields(): Array<LedgerFieldInfo>
  /** Named type descriptors. */
  descriptorEntries(): Array<DescriptorEntry>
  /** Look up a named descriptor. */
  descriptorByName(name: string): string | null
  /** JSON-encoded constructor block. */
  constructorJson(): string
  /** Argument signatures for the contract's constructor. */
  constructorArguments(): Array<ArgumentSignature>
}

/**
 * Opaque handle around an on-chain `StateValue` enum (Cell / Map /
 * Array / BoundedMerkleTree / Null). Callers obtain instances via
 * [`field_at`] from a [`ContractStateHandle`].
 */
export declare class StateValueHandle {
  /**
   * Discriminant of the underlying `StateValue` — one of
   * `"Cell"` / `"Map"` / `"Array"` / `"BoundedMerkleTree"` /
   * `"Null"` / `"Other"`. `StateValue` is `non_exhaustive` upstream;
   * new variants surface as `"Other"` until the binding is updated.
   */
  kind(): string
  /**
   * Decode this StateValue as a `Counter` cell — fails if the
   * underlying shape isn't `StateValue::Cell`.
   */
  asCounterAtoms(): AtomBuffer
  /** Decode this StateValue as a `Cell<T>` cell. */
  asCellAtoms(): AtomBuffer
  /**
   * Decode this StateValue as a `Map<K, V>` cell — one entry per
   * stored key.
   */
  asMapEntries(): Array<MapEntryAtoms>
  /**
   * Decode this StateValue as a `Set<T>` cell — one entry per
   * element.
   */
  asSetEntries(): Array<AtomBuffer>
  /** Decode this StateValue as a `List<T>` cell. */
  asListEntries(): Array<AtomBuffer>
  /** Decode this StateValue as a `MerkleTree<depth, T>` snapshot. */
  asMerkleTreeSnapshot(): MerkleTreeSnapshot
  /** Decode this StateValue as a `HistoricMerkleTree<depth, T>` snapshot. */
  asHistoricMerkleTreeSnapshot(): HistoricMerkleTreeSnapshot
}

/**
 * JS-supplied witness dispatcher. Construct with a synchronous
 * callback that routes by `witnessName` and returns the witness's
 * `{ observed, nextPrivateState }` directly (NOT a Promise — wasm
 * can't sync-await Promises and we keep the JS contract uniform
 * across both backends). Pass to
 * [`crate::napi::executable::IrExecutable::from_cbor_slice`].
 */
export declare class Witnesses {
  constructor(invoke: (arg: WitnessInvokeArgs) => WitnessInvocation)
}

/**
 * Encode a `ContractAddress` (as tagged-serialize bytes) to its
 * canonical hex form.
 */
export declare function addressToHex(addressBytes: Uint8Array): string

export interface ArgumentSignature {
  name: string
  typeJson: string
}

/**
 * Sequence of [`midnight_base_crypto::fab::ValueAtom`] values surfaced
 * to JS as one `Uint8Array` per atom. Empty buffer = canonical `Null`
 * representation in inlined positions (e.g. a `Map<K, Null>`-backed
 * `Set` value slot).
 */
export interface AtomBuffer {
  atoms: Array<Uint8Array>
}

/**
 * Reconstruct an [`AlignedValue`] from an [`AtomBuffer`] (the shape
 * produced by storage-shape readers). Returns the tagged-serialize
 * bytes.
 */
export declare function atomBufferToAligned(descriptorJson: string, buf: AtomBuffer): Uint8Array

export interface BlockHash {
  value: string
}

export interface CircuitId {
  value: string
}

export interface CircuitSignature {
  name: string
  internalName: string
  exported: boolean
  pure: boolean
  proof: boolean
  arguments: Array<ArgumentSignature>
  resultTypeJson: string
}

export interface CoinPublicKey {
  bytes: Uint8Array
}

/**
 * Contract-address wrapper — the descriptor-projection shape; distinct
 * from [`midnight_coin_structure::contract::ContractAddress`].
 */
export interface CompactContractAddress {
  bytes: Uint8Array
}

/** Summary view of a `HistoricMerkleTree<depth, T>` field. */
export interface CompactHistoricMerkleTreeView {
  live: CompactMerkleTreeView
  history: Array<CompactMerkleTreeView>
}

/** Typed wrapper over a `List<T>` snapshot. */
export interface CompactList {
  elements: Array<RuntimeValue>
}

/**
 * Typed wrapper over a `Map<K, V>` ledger snapshot. Entries carry
 * `RuntimeValue`-typed keys and values.
 */
export interface CompactMap {
  entries: Array<MapEntry>
}

/** Summary view of a `MerkleTree<depth, T>` field. */
export interface CompactMerkleTreeView {
  /**
   * 32 bytes when populated; empty buffer when the tree has no
   * leaves (matches the Rust source's `Vec<u8>` byte-honest shape).
   */
  root: Uint8Array
  height: number
}

/** Recipient of a coin produced by a circuit. */
export interface CompactRecipient {
  isLeft: boolean
  left: CompactZswapCoinPublicKey
  right: CompactContractAddress
}

/** Typed wrapper over a `Set<T>` snapshot. */
export interface CompactSet {
  elements: Array<RuntimeValue>
}

/** Shielded coin descriptor. */
export interface CompactShieldedCoinInfo {
  nonce: Uint8Array
  color: Uint8Array
  /**
   * On-chain `value` is `u128`; surfaced as `BigInt` to preserve
   * full range without truncation.
   */
  value: bigint
}

/** Shielded-coin recipient. */
export interface CompactShieldedCoinRecipient {
  isLeft: boolean
  left: CompactZswapCoinPublicKey
  right: CompactContractAddress
}

/** Coin public-key wrapper. */
export interface CompactZswapCoinPublicKey {
  bytes: Uint8Array
}

/**
 * Compact-runtime-side zswap local state. Mirrors the TS shape:
 * `{ coinPublicKey, currentIndex, inputs, outputs }`.
 */
export interface CompactZswapLocalState {
  coinPublicKeyBytes: Uint8Array
  currentIndex: bigint
  inputsBytes: Array<Uint8Array>
  outputs: Array<CompactZswapOutput>
}

/**
 * One output the circuit emitted — coin info + recipient pair as
 * tagged-serialize bytes (same wire shape upstream midnight uses).
 */
export interface CompactZswapOutput {
  coinInfoBytes: Uint8Array
  recipientBytes: Uint8Array
}

/**
 * Encode a `ContractAddress` directly from its 32 raw bytes (the
 * shape `moonproof_runtime::contract_address_to_hex` produces).
 */
export declare function contractAddressToHex(addressBytes: Uint8Array): string

export interface ContractMetadata {
  schemaVersion: number
  compilerVersion: string
  languageVersion: string
  runtimeVersion: string
  circuitCount: number
  witnessCount: number
  nativeCount: number
  ledgerFieldCount: number
  descriptorCount: number
  externalContractCount: number
  pureCircuitCount: number
}

/**
 * Decode a tagged-serialized [`AlignedValue`] back into a
 * [`RuntimeValue`] under the typed descriptor. Inverse of
 * [`encode_literal`].
 */
export declare function decodeAlignedValueFull(descriptorJson: string, alignedValueBytes: Uint8Array): RuntimeValue

/**
 * Parse a 64-hex-char address into the raw 32 bytes — inverse of
 * [`contract_address_to_hex`].
 */
export declare function decodeContractAddress(hexStr: string): Uint8Array

/**
 * Decode a hex-encoded `ContractState<InMemoryDB>` into its
 * canonical tagged-serialize bytes.
 */
export declare function decodeContractStateHex(stateHex: string): Uint8Array

export interface DescriptorEntry {
  name: string
  descriptorJson: string
}

/**
 * Empty zswap local state pinned to `coin_public_key_bytes` (32 raw
 * bytes). Mirrors `CompactZswapLocalState::empty(coin_public_key)`.
 */
export declare function emptyCompactZswapLocalState(coinPublicKeyBytes: Uint8Array): CompactZswapLocalState

/** Encode a boolean. */
export declare function encodeBool(value: RuntimeValue): Uint8Array

/** Encode a fixed-length `Bytes<N>` value. */
export declare function encodeBytes(length: number, value: RuntimeValue): Uint8Array

/**
 * Encode a tagged-serialized `ContractState<InMemoryDB>` byte
 * stream as the hex form the indexer's
 * `contractAction.state` field uses.
 */
export declare function encodeContractStateHex(stateBytes: Uint8Array): string

/**
 * Encode the IR's "default value" for the descriptor — useful for
 * producing zero-state baselines.
 */
export declare function encodeDefault(descriptorJson: string): Uint8Array

/** Encode a `Field` (32-byte BLS scalar). */
export declare function encodeField(value: RuntimeValue): Uint8Array

/**
 * Encode a [`RuntimeValue`] under the typed descriptor into the
 * canonical [`AlignedValue`] shape the on-chain VM consumes.
 * Result is the tagged-serialize bytes — JS callers hand those
 * straight back to any `*_bytes`-shaped API.
 */
export declare function encodeLiteral(descriptorJson: string, value: RuntimeValue): Uint8Array

/**
 * Encode an unsigned integer under a `Uint` descriptor's `maxval`.
 * `maxval_decimal` is the decimal-string repr of the IR's `IntLit`
 * upper bound (e.g. `"65535"` for a `Uint<0..65535>`).
 */
export declare function encodeUint(maxvalDecimal: string, value: RuntimeValue): Uint8Array

export interface EncPublicKey {
  bytes: Uint8Array
}

/**
 * Pull the cell at `index` from the contract's root state array.
 * The caller already holds a [`ContractStateHandle`]; this returns
 * the inline child as a [`StateValueHandle`] for downstream walking.
 */
export declare function fieldAt(state: ContractStateHandle, index: number): StateValueHandle

export interface HistoricMerkleTreeSnapshot {
  live: MerkleTreeSnapshot
  history: Array<MerkleTreeSnapshot>
}

/**
 * Project a [`moonproof_runtime_ir::RuntimeValue::Int`] (or numeric string) into a `u128`
 * — used by encoders that need a width-typed integer.
 */
export declare function jsonAsU128(value: RuntimeValue): bigint

/**
 * Point in the embedded elliptic curve. Field elements are
 * little-endian 32-byte BLS-scalar repr.
 */
export interface JubjubPoint {
  x: Uint8Array
  y: Uint8Array
}

export interface LedgerFieldInfo {
  name: string
  exported: boolean
  indexJson: string
  storageJson: string
}

export interface MapEntry {
  key: RuntimeValue
  value: RuntimeValue
}

/**
 * One key/value pair fed into [`walk_map`] — atoms still raw, so the
 * walker can apply the typed descriptors after lookup.
 */
export interface MapEntryAtoms {
  key: AtomBuffer
  value: AtomBuffer
}

/** Hash value of a Merkle tree. */
export interface MerkleTreeDigest {
  field: Uint8Array
}

/**
 * Path demonstrating inclusion in a Merkle tree. The `leaf` is the
 * generic parameter erased through `RuntimeValue` so a single record
 * type covers every monomorphization.
 */
export interface MerkleTreePath {
  leaf: RuntimeValue
  path: Array<MerkleTreePathEntry>
}

/** Entry in a Merkle path. */
export interface MerkleTreePathEntry {
  sibling: MerkleTreeDigest
  goesLeft: boolean
}

export interface MerkleTreeSnapshot {
  root: Uint8Array
  height: number
}

/** Fields needed to run a circuit off-chain. */
export interface NapiCircuitCallContext {
  contractAddressBytes: Uint8Array
  privateState: RuntimeValue
  coinPublicKeyBytes: Uint8Array
  currentTimeSecs: number
  /**
   * Optional tagged-serialized `LedgerParameters`. When `None` the
   * executable uses [`INITIAL_PARAMETERS`].
   */
  ledgerParametersBytes?: Uint8Array
}

/**
 * Fields needed to run a contract's constructor off-chain. The
 * caller supplies a coin public-key (theirs, the deploying wallet's)
 * and an initial private state. Signing key is optional — when not
 * provided, the executable uses a random key, which is fine for
 * off-chain compute (no on-chain authority is registered).
 */
export interface NapiConstructorContext {
  initialPrivateState: RuntimeValue
  coinPublicKeyBytes: Uint8Array
  signingKeyBytes?: Uint8Array
}

/** Result of running a provable circuit off-chain. */
export interface NapiExecuteCircuitResult {
  /**
   * Tagged-serialized post-execution `ContractState`. Wrap with
   * `ContractStateHandle.fromBytes`.
   */
  nextContractStateBytes: Uint8Array
  nextPrivateState: RuntimeValue
  result: RuntimeValue
  /** Field-element representation of the circuit arguments. */
  inputBytes: Uint8Array
  /** Field-element representation of the circuit output. */
  outputBytes: Uint8Array
}

/** Result of running a contract's constructor off-chain. */
export interface NapiInitializeResult {
  /**
   * Tagged-serialized initial `ContractState`. Wrap with
   * `ContractStateHandle.fromBytes` to read ledger fields.
   */
  initialContractStateBytes: Uint8Array
  initialPrivateState: RuntimeValue
}

export interface NativeSignature {
  name: string
  hostSymbol: string
  class: string
  arguments: Array<ArgumentSignature>
  resultTypeJson: string
}

export interface PrivateStateId {
  value: string
}

/**
 * Project an [`AtomBuffer`] through the descriptor walker for
 * **display purposes only**. Same projector the IR executor uses for
 * popeq results — display shape and on-chain shape stay in lockstep.
 */
export declare function projectAtomsAsJson(descriptorJson: string, buf: AtomBuffer): RuntimeValue

export interface ProverKey {
  bytes: Uint8Array
}

export interface TransactionHash {
  value: string
}

export interface TransactionId {
  value: string
}

/**
 * Inspect a JSON-encoded TypeDescriptor and return its variant tag
 * — useful for hosts that want to dispatch on the type kind without
 * parsing the entire descriptor tree.
 */
export declare function typeDescriptorKind(typeJson: string): string

/**
 * If the JSON-encoded TypeDescriptor is a named variant
 * (`Struct` / `Enum` / `Alias` / `Contract` / `Opaque`), return
 * its name; `null` otherwise.
 */
export declare function typeDescriptorName(typeJson: string): string | null

export interface VerifierKey {
  bytes: Uint8Array
}

/**
 * Returns the package version. Useful for wiring assertions in
 * integration tests that pin against a known build.
 */
export declare function version(): string

/** Walk a `Cell<T>` snapshot — typed by the inline descriptor. */
export declare function walkCell(descriptorJson: string, buf: AtomBuffer): RuntimeValue

/**
 * Walk a `Counter` snapshot — always 8-byte unsigned. Returns the
 * projected [`moonproof_runtime_ir::RuntimeValue::Int`].
 */
export declare function walkCounter(buf: AtomBuffer): RuntimeValue

/** Walk a `HistoricMerkleTree<depth, T>` snapshot. */
export declare function walkHistoricMerkleTree(snap: HistoricMerkleTreeSnapshot): RuntimeValue

/** Walk a `List<T>` snapshot. */
export declare function walkList(descriptorJson: string, entries: Array<AtomBuffer>): Array<RuntimeValue>

/**
 * Walk a `Map<K, V>` snapshot. Values use the descriptor walker — an
 * empty atom buffer in the value slot decodes as
 * [`moonproof_runtime_ir::RuntimeValue::Null`], matching the on-chain
 * `Set<T>` = `Map<T, Null>` pattern.
 */
export declare function walkMap(keyDescriptorJson: string, valueDescriptorJson: string, entries: Array<MapEntryAtoms>): Array<MapEntry>

/**
 * Walk a `MerkleTree<depth, T>` snapshot into a typed
 * `moonproof_runtime_ir::RuntimeValue::Object { root: bytes, height: int }`.
 */
export declare function walkMerkleTree(snap: MerkleTreeSnapshot): RuntimeValue

/** Walk a `Set<T>` snapshot. */
export declare function walkSet(descriptorJson: string, entries: Array<AtomBuffer>): Array<RuntimeValue>

export interface WitnessInvocation {
  observed: RuntimeValue
  nextPrivateState: RuntimeValue
}

export interface WitnessInvokeArgs {
  witnessName: string
  args: RuntimeValue
  privateState: RuntimeValue
}

export interface WitnessSignature {
  name: string
  arguments: Array<ArgumentSignature>
  resultTypeJson: string
}

export interface ZkConfig {
  circuitId: CircuitId
  proverKey: ProverKey
  verifierKey: VerifierKey
  zkir: Zkir
}

export interface Zkir {
  bytes: Uint8Array
}
