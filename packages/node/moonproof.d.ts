// The `@moonproof/node` module as scripts, the console and tests use it:
// everything the addon exports, with the chain API typed over the
// project's contracts. `moonproof build` declares each project contract
// in `Contracts`, which types `deploy` and the handle it returns; until
// then any name deploys, untyped.

import type {
  Account,
  CircuitProfile,
  ContractStateDiff,
  InspectedContractLedger,
  InvariantActionSpec,
  InvariantConfig,
  InvariantSession,
  StaticAuditReport,
  WitnessCallRecord,
  ZkirCheckReport,
} from "./index";

export * from "./index";
export type * from "./indexer";

/**
 * A token: an unshielded type as 64 hex digits (`NIGHT` is all zeros),
 * `shielded:` and 64 hex digits for a shielded one, or `dust`. Where a
 * token is taken, a 32-byte color as a circuit returns one also works.
 */
export type Token = string;

/** NIGHT, the native unshielded token. */
export const NIGHT: Token;

/** A balance's holder in a receipt: a user's address or a contract's, in hex. */
export type HolderRef = { user: string } | { contract: string };

/** What a call claimed and moved, as the ledger checks it against the transaction. */
export interface Effects {
  claimedNullifiers: string[];
  claimedShieldedReceives: string[];
  claimedShieldedSpends: string[];
  claimedContractCalls: Array<{ sequence: bigint; address: string; entryPoint: string }>;
  shieldedMints: Array<{ domainSep: string; amount: bigint }>;
  unshieldedMints: Array<{ domainSep: string; amount: bigint }>;
  unshieldedInputs: Array<{ token: Token; amount: bigint }>;
  unshieldedOutputs: Array<{ token: Token; amount: bigint }>;
  claimedUnshieldedSpends: Array<{ token: Token; recipient: HolderRef; amount: bigint }>;
}

/** One `emit`: its standard-library kind when its tag has one, and the logged atoms. */
export interface ContractEvent {
  contract: string;
  version: number;
  tag: number;
  kind: string | null;
  data: Uint8Array[];
}

/** What a circuit call returned and did, on the simulator. */
export interface Receipt<R = unknown> {
  result: R;
  effects: Effects;
  events: ContractEvent[];
  balanceChanges: Array<{ holder: HolderRef; token: Token; delta: bigint }>;
  /** Each call it made to another contract, in order. */
  calls: Array<{ contract: string; circuit: string; effects: Effects }>;
  /** Everything the call puts on chain, serialized: what `toExpose` searches. */
  publicData: Uint8Array;
  /** Where the call's transaction landed, on a network; absent on the simulator and inside a batch. */
  readonly txHash?: string;
  readonly blockHeight?: number;
  /** How much the call moved `who`'s balance of `token` (NIGHT by default). */
  balanceChange(who: Account | Contract<any, any>, token?: Token | Uint8Array): bigint;
  /** Whether the call emitted an event of that standard-library kind or tag. */
  emitted(kindOrTag: string | number): boolean;
  /** Whether `secret` (bytes, UTF-8 text or an integer) shows in what the call put on chain. */
  exposes(secret: Uint8Array | string | bigint | number): boolean;
  /** Live ZKIR v3.2 verification reports collected for the root and callee frames when ZKIR checking is enabled. */
  readonly zkirReports: ZkirCheckReport[];
  /** Per-contract structured ledger state diffs produced by this call. */
  readonly stateDiffs: ContractStateDiff[];
}

/**
 * A contract as `moonproof build` describes it. Values read from it
 * have one JS type each: a `Uint` that fits a JS number is a number, a
 * wider one and a `Counter` a `bigint`, bytes a `Uint8Array`, an enum
 * its variant's name.
 */
export interface ContractShape {
  circuits: object;
  ledger: object;
  /** Each witness's arguments and the value it answers. */
  witnesses: object;
  /** Nothing, the one argument, or the list. */
  constructorArgs: unknown;
}

/** The project's contracts, by name. */
export interface Contracts {}

/** A contract `moonproof build` has not described. */
export interface UntypedContract extends ContractShape {
  circuits: Record<string, (...args: any[]) => unknown>;
  ledger: Record<string, unknown>;
  witnesses: Record<string, { args: any[]; result: unknown }>;
  constructorArgs: unknown;
}

type ShapeOf<K> = K extends keyof Contracts
  ? Contracts[K] extends ContractShape
    ? Contracts[K]
    : UntypedContract
  : UntypedContract;

type Circuits<S extends ContractShape> = {
  [K in keyof S["circuits"]]: S["circuits"][K] extends (...args: infer A) => infer R
    ? (...args: A) => Promise<R>
    : never;
};

/**
 * The witnesses a contract's circuits call: each is handed the private
 * state and its arguments, and answers the value the circuit sees with
 * the private state that follows.
 */
export type Witnesses<S extends ContractShape, PS> = {
  [W in keyof S["witnesses"]]: S["witnesses"][W] extends { args: infer A extends unknown[]; result: infer R }
    ? (privateState: PS, ...args: A) => { observed: R; next: PS }
    : never;
};

type Transactions<S extends ContractShape> = {
  [K in keyof S["circuits"]]: S["circuits"][K] extends (...args: infer A) => infer R
    ? (...args: A) => Promise<Receipt<R>>
    : never;
};

type TransactionsWithDiff<S extends ContractShape> = {
  [K in keyof S["circuits"]]: S["circuits"][K] extends (...args: infer A) => infer R
    ? (...args: A) => Promise<{ receipt: Receipt<R>; diffs: ContractStateDiff[] }>
    : never;
};

/** Where a transaction landed. */
export interface Landed {
  txHash: string;
  blockHeight: number;
}

/** A maintenance transaction's answer: where it landed on a network; `undefined` on the simulator. */
type Maintained = Promise<Landed | undefined>;

/** A deployed contract, calling its circuits as one account. */
export type Contract<S extends ContractShape = UntypedContract, PS = unknown> = Circuits<S> & {
  /** Each circuit, answering the call's receipt rather than its value. */
  readonly tx: Transactions<S>;
  /** Each circuit, answering both the call's receipt and structured per-contract state diffs. */
  readonly txWithDiff: TransactionsWithDiff<S>;
  /** Call a circuit by name and return both its receipt and structured per-contract state diffs. */
  callWithDiff(
    circuit: string,
    args?: unknown,
    caller?: Account,
  ): Promise<{ receipt: Receipt; diffs: ContractStateDiff[] }>;
  /** Configure a dynamic constant witness override on this contract. */
  setWitness(name: string, value: unknown): Promise<void>;
  /** Configure a dynamic constant witness override with private state rotation on this contract. */
  setWitnessWithState(name: string, value: unknown, nextPrivateState: unknown): Promise<void>;
  /** Configure a scripted witness sequence on this contract. */
  setWitnessSequence(name: string, values: unknown[]): Promise<void>;
  /** Remove any dynamic witness override for `name`. */
  removeWitness(name: string): Promise<void>;
  /** Remove all dynamic witness overrides on this contract. */
  clearWitnesses(): Promise<void>;
  /** Return all recorded witness invocations on this contract. */
  witnessCalls(): Promise<WitnessCallRecord[]>;
  /** Clear the recorded witness invocation log on this contract. */
  clearWitnessLog(): Promise<void>;
  /** Snapshot dynamic witness overrides, sequence cursors, and call log. */
  snapshotWitnesses(): Promise<number>;
  /** Restore dynamic witness overrides, sequence cursors, and call log. */
  revertWitnesses(snapshotId: number): Promise<void>;
  /** Run the static `MP001`–`MP005` privacy auditor over this contract. */
  audit(): Promise<StaticAuditReport>;
  /** Run the static `MP001`–`MP005` privacy auditor over this contract. */
  staticAudit(): Promise<StaticAuditReport>;
  /** Run the static `MP001`–`MP005` privacy auditor and reject if any `medium`/`high` finding is present. */
  assertPrivacyClean(): Promise<StaticAuditReport>;
  /**
   * The path to `leaf` in Merkle-tree ledger field `field`, as Compact's
   * `MerkleTreePath`, found by value or at `index`; `undefined` when the
   * tree holds no such leaf.
   */
  merklePath(
    field: keyof S["ledger"] & string,
    leaf: unknown,
    index?: number,
  ): Promise<{ leaf: any; path: Array<{ sibling: { field: Uint8Array }; goes_left: boolean }> } | undefined>;
  /** The contract's public state as the ledger holds it, serialized. */
  publicState(): Promise<Uint8Array>;
  /** The unshielded token this contract mints under `domainSep`. */
  mintedToken(domainSep: Uint8Array): Promise<Token>;
  /** The contract's name in the project. */
  readonly name: string;
  /** The account its circuits are called as. */
  readonly account: Account;
  /** The same contract, called as `account`. */
  as(account: Account): Contract<S, PS>;
  /** Call a circuit by name; resolves to its return value. */
  call<K extends keyof S["circuits"] & string>(
    circuit: K,
    ...args: S["circuits"][K] extends (...args: infer A) => unknown ? A : never
  ): Promise<S["circuits"][K] extends (...args: never[]) => infer R ? R : never>;
  /** Each ledger field, read on demand. */
  readonly ledger: { [F in keyof S["ledger"]]: () => Promise<S["ledger"][F]> };
  /** Every ledger field, keyed by name. */
  state(): Promise<S["ledger"]>;
  /** The private state its witnesses last left. */
  privateState(): Promise<PS>;
  /** The contract's address, hex-encoded. */
  readonly address: string;
  /** Whether `secret` (bytes, UTF-8 text or an integer) shows in the contract's public state. */
  exposes(secret: Uint8Array | string | bigint | number): Promise<boolean>;
  /**
   * Each provable circuit's verifier key, maintained as the contract's
   * maintenance authority: a call to a circuit whose key is removed is
   * rejected until one is inserted.
   */
  readonly circuitMaintenanceTx: {
    [K in keyof S["circuits"]]: {
      removeVerifierKey(): Maintained;
      insertVerifierKey(verifierKey: Uint8Array): Maintained;
    };
  };
  /** Make the holder of a 32-byte signing key the contract's sole maintenance authority. */
  readonly contractMaintenanceTx: { replaceAuthority(signingKey: Uint8Array): Maintained };
};

/** The class every deployed contract is an instance of; made by `chain.deploy`, not `new`. */
export const Contract: abstract new () => Contract<any, any>;

export interface DeployOptions<S extends ContractShape, PS> {
  /** Who deploys: the constructor's `ownPublicKey()`. Defaults to `alice` on the simulator, the wallet on a network. */
  as?: Account;
  /** The constructor's arguments. */
  args?: S["constructorArgs"];
  /** The witnesses its circuits call, by name. */
  witnesses?: Witnesses<S, PS>;
  /** The private state the witnesses start from. */
  privateState?: PS;
}

/** The witnesses a joined contract's circuits call, and their starting private state. */
export type JoinOptions<S extends ContractShape, PS> = Pick<DeployOptions<S, PS>, "witnesses" | "privateState">;

type ContractName = [keyof Contracts] extends [never] ? string : keyof Contracts & string;

/** Deploy a project contract by name, or a loaded `Artifact`. */
export type Deploy = {
  <K extends ContractName, PS = unknown>(
    contract: K,
    options?: DeployOptions<ShapeOf<K>, PS>,
  ): Promise<Contract<ShapeOf<K>, PS>>;
  <S extends ContractShape = UntypedContract, PS = unknown>(
    contract: CompiledContract<S>,
    options?: DeployOptions<S, PS>,
  ): Promise<Contract<S, PS>>;
};

/**
 * A chain to deploy the project's contracts on: the in-process
 * simulator, or a configured network signing with the unlocked wallet.
 */
export interface Chain {
  /** `"simulator"`, or the network's name. */
  readonly kind: string;
  deploy: Deploy;
  /** Join the contract deployed at `address`, as a project contract by name or a loaded `Artifact`. */
  join<K extends ContractName, PS = unknown>(
    contract: K,
    address: string,
    options?: JoinOptions<ShapeOf<K>, PS>,
  ): Promise<Contract<ShapeOf<K>, PS>>;
  join<S extends ContractShape = UntypedContract, PS = unknown>(
    contract: CompiledContract<S>,
    address: string,
    options?: JoinOptions<S, PS>,
  ): Promise<Contract<S, PS>>;
  /**
   * Run `body`: every circuit call it makes on this chain lands
   * together when it finishes (on a network, as one transaction), or
   * none does when it throws. Resolves to where the transaction
   * landed; `undefined` on the simulator or when `body` made no call.
   */
  batch(body: () => unknown | Promise<unknown>): Promise<Landed | undefined>;
  /**
   * An account by name. On the simulator any name has keys of its own;
   * on a network only names mapped to the unlocked wallet resolve.
   */
  account(name: string): Account;
  /** Add `amount` of `token` (NIGHT by default) to an account's or a contract's balance. Simulator only. */
  fund(holder: Account | Contract<any, any>, amount: number | bigint, token?: Token | Uint8Array): Promise<void>;
  /** An account's or a contract's balance of `token` (NIGHT by default). Simulator only. */
  balance(holder: Account | Contract<any, any>, token?: Token | Uint8Array): Promise<bigint>;
  /** Block time, in seconds since the Unix epoch. Simulator only. */
  now(): Promise<number>;
  /** Move the clock forward. Simulator only. */
  advance(seconds: number): Promise<void>;
  /** Save the chain's state; `revert` returns to it, as often as needed. Simulator only. */
  snapshot(): Promise<number>;
  revert(snapshot: number): Promise<void>;
  /** Enable or disable live ZKIR v3.2 verification on subsequent calls. */
  setZkirCheck(enabled: boolean): void;
  /** Whether live ZKIR v3.2 verification is currently enabled on this chain. */
  zkirCheckEnabled(): boolean;
  /** Set the chain's block timestamp to `timestampSecs` seconds since the Unix epoch. Simulator only. */
  warp(timestampSecs: number | bigint): Promise<void>;
  /** Set a holder's exact balance of `token` (NIGHT by default) to `amount`, replacing any previous balance. Simulator only. */
  deal(
    holder: Account | Contract<any, any> | string,
    amount: number | bigint | string,
    token?: Token | Uint8Array,
  ): Promise<void>;
  /** Override the caller account for the next call only. Simulator only. */
  prank(account: Account): Promise<void>;
  /** Override the caller account persistently until `stopPrank()`. Simulator only. */
  startPrank(account: Account): Promise<void>;
  /** Clear any active one-shot or persistent caller prank. Simulator only. */
  stopPrank(): Promise<void>;
  /** Compute structured per-contract ledger state diffs since `snapshot`. Simulator only. */
  diffSince(snapshot: number): Promise<ContractStateDiff[]>;
  /** Aggregated 5D circuit execution profile rows. Simulator only. */
  profilerSummary(): Promise<CircuitProfile[]>;
  /** Render the 5D circuit execution profile as a Markdown/ASCII table. Simulator only. */
  profilerTable(): Promise<string>;
  /** Render the 5D circuit execution profile as JSON. Simulator only. */
  profilerJson(): Promise<string>;
  /** Clear all recorded profiler samples. Simulator only. */
  resetProfiler(): Promise<void>;
  /** Inspect every declared ledger field across every deployed contract. Simulator only. */
  inspectAllLedgers(): Promise<InspectedContractLedger[]>;
  /** Begin a stateful invariant fuzzing session over this chain. Simulator only. */
  beginInvariants(
    actions: InvariantActionSpec[],
    invariantNames: string[],
    config?: InvariantConfig,
  ): InvariantSession;
}

/** The class every chain is an instance of; made by `simulator()` or `connect()`, not `new`. */
export const Chain: abstract new () => Chain;

/**
 * The in-process chain: the project's contracts execute their circuits
 * directly against their ledger state, without proofs, fees or a node.
 */
export interface Simulator extends Chain {
  readonly kind: "simulator";
}

/** A new simulator for the project the working directory is in. */
export function simulator(): Simulator;

/**
 * The configured network `network` (the session's when omitted),
 * signing with wallet `wallet` (the session's when omitted): the same
 * chain each time for the same network and wallet.
 */
export function connect(network?: string, wallet?: string): Promise<Chain>;

/**
 * A compiled contract, on Node or in a browser: deploy or join it on any
 * chain, as a project contract's name is. Parameterize with a generated
 * `<Contract>Shape` type (e.g. `load<BboardShape>(...)`) for typed calls
 * and ledger reads.
 */
export interface CompiledContract<S extends ContractShape = UntypedContract> {
  readonly __shape?: S;
  readonly name: string;
  /** The exported circuits. */
  readonly circuits: string[];
  readonly ledger: string[];
  readonly witnesses: string[];
}

/** A compiled contract loaded from disk. */
export interface Artifact<S extends ContractShape = UntypedContract> extends CompiledContract<S> {
  /** The directory its IR and keys were loaded from. */
  readonly contractDir: string;
  /** Run the static `MP001`–`MP005` privacy auditor over this artifact's runtime IR. */
  staticAudit(): StaticAuditReport;
  /** Run the static `MP001`–`MP005` privacy auditor and throw if any `medium`/`high` finding is present. */
  assertPrivacyClean(): StaticAuditReport;
}

/** The class `load` answers instances of; not constructible. */
export const Artifact: (abstract new () => Artifact<any>) & {
  /** Load a compiled contract directly from its `contract.mpir` CBOR bytes. */
  fromBytes<S extends ContractShape = UntypedContract>(name: string, runtimeIr: Uint8Array): Artifact<S>;
};

/** Load a compiled contract: a `.compact` source, its output directory, or its `runtime-ir.cbor`. */
export function load<S extends ContractShape = UntypedContract>(path: string): Artifact<S>;
