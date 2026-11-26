// Type declarations for the `moonproof` module scripts, the console and
// tests share, and for `moonproof/test`, Playwright's test API with
// Compact contract fixtures. `moonproof build` declares each project
// contract in `Contracts`, which types `deploy` and the handle it
// returns; until then any name deploys, untyped.

declare module "moonproof" {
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
    kind?: string;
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
    txHash?: string;
    blockHeight?: number;
  }

  /** A named party: the keys a deploy or a call is made with. */
  export interface Account {
    readonly name: string;
    /** The 32-byte unshielded address, hex-encoded: what holds the account's balances. */
    readonly userAddress: string;
    /** The unshielded address, bech32m-encoded. */
    readonly address: string;
    /** What a circuit's `ownPublicKey()` returns, hex-encoded. */
    readonly coinPublicKey: string;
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
    /**
     * The path to `leaf` in Merkle-tree ledger field `field`, as Compact's
     * `MerkleTreePath`, found by value or at `index`; `undefined` when the
     * tree holds no such leaf. Simulator only.
     */
    merklePath(
      field: keyof S["ledger"] & string,
      leaf: unknown,
      index?: number,
    ): Promise<{ leaf: any; path: Array<{ sibling: { field: Uint8Array }; goes_left: boolean }> } | undefined>;
    /** The contract's public state as the ledger holds it, serialized. Simulator only. */
    publicState(): Promise<Uint8Array>;
    /** The unshielded token this contract mints under `domainSep`. Simulator only. */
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
    address(): Promise<string>;
    /**
     * Each provable circuit's verifier key, maintained as the contract's
     * maintenance authority: a call to a circuit whose key is removed is
     * rejected until one is inserted.
     */
    readonly circuitMaintenanceTx: {
      [K in keyof S["circuits"]]: {
        removeVerifierKey(): Maintained;
        insertVerifierKey(verifierKey: ByteInput): Maintained;
      };
    };
    /** Make the holder of a 32-byte signing key the contract's sole maintenance authority. */
    readonly contractMaintenanceTx: { replaceAuthority(signingKey: ByteInput): Maintained };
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
    <PS = unknown>(
      contract: Artifact,
      options?: DeployOptions<UntypedContract, PS>,
    ): Promise<Contract<UntypedContract, PS>>;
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
    join<PS = unknown>(
      contract: Artifact,
      address: string,
      options?: JoinOptions<UntypedContract, PS>,
    ): Promise<Contract<UntypedContract, PS>>;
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

  export const hex: {
    encode(bytes: Uint8Array | ArrayLike<number>): string;
    decode(hex: string): Uint8Array;
  };
  export const time: {
    now(): number;
    sleep(ms: number): Promise<void>;
  };
  /** Resolves with the predicate's first truthy answer; rejects on timeout. */
  export function until<T>(
    predicate: () => T | Promise<T>,
    options?: { intervalMs?: number; timeoutMs?: number },
  ): Promise<T>;
  export function assert(condition: unknown, message?: string): asserts condition;
  export function assertEq<T>(actual: T, expected: T, message?: string): void;

  // The network surface: the console's wallet, deployments and
  // transactions on the project's configured network.

  /** Bytes as a `Uint8Array`, a hex string, or the path of a file holding them. */
  export type ByteInput = Uint8Array | string;

  /** Where a submitted transaction stands. */
  export type Submission =
    | { stage: "submitted"; txHash: string }
    | { stage: "in-block" | "finalized"; txHash: string; blockHash: string; blockHeight: number };

  /**
   * A compiled contract: deploy or join it on any chain, as a project
   * contract's name is.
   */
  export interface Artifact {
    readonly name: string;
    /** The directory its IR and keys were loaded from. */
    readonly contractDir: string;
    /** The exported circuits. */
    readonly circuits: string[];
    readonly ledger: string[];
    readonly witnesses: string[];
  }

  /** The class `load` answers instances of; not constructible. */
  export const Artifact: abstract new () => Artifact;

  /** Load a compiled contract: a `.compact` source, its output directory, or its `runtime-ir.cbor`. */
  export function load(path: string): Artifact;
  /** `(await connect()).deploy(contract, { ...options, args })`. */
  export function deploy<PS = unknown>(
    contract: Artifact | string,
    args?: unknown,
    options?: Omit<DeployOptions<UntypedContract, PS>, "args">,
  ): Promise<Contract<UntypedContract, PS>>;
  /** `(await connect()).join(contract, address, options)`. */
  export function join<PS = unknown>(
    contract: Artifact | string,
    address: string,
    options?: JoinOptions<UntypedContract, PS>,
  ): Promise<Contract<UntypedContract, PS>>;
  /** `(await connect()).batch(body)`: every circuit call `body` makes lands in one transaction. */
  export function scopedTx(body: () => unknown | Promise<unknown>): Promise<Landed | undefined>;

  export const wallet: {
    address(): Promise<string>;
    /** The unlocked wallet as an account: what a network chain signs with. */
    account(): Promise<Account>;
    balance(): Promise<{
      address: string;
      network: string;
      nightAvailable: bigint;
      nightPending: bigint;
      dustAvailable: bigint;
      shielded: Record<string, { available: bigint; pending: bigint }>;
    }>;
    sync(): Promise<true>;
    coins(): Promise<Array<{ color: string; value: bigint; nonce: string; mtIndex: number }>>;
    /** Send `amount` of `token` (NIGHT by default) to `address`. */
    transfer(address: string, amount: number | bigint | string, token?: string): Promise<Submission>;
    /** Fund the wallet from the network's genesis faucet. */
    faucet(amount?: number | bigint | string): Promise<Submission>;
    registerDust(): Promise<Submission>;
    sign(
      message: string,
      encoding?: "text" | "hex" | "base64" | "file",
    ): Promise<{ dataHex: string; signatureHex: string; verifyingKeyHex: string; scheme: string }>;
    verify(
      message: string,
      signatureHex: string,
      verifyingKeyHex: string,
      encoding?: "text" | "hex" | "base64" | "file",
      scheme?: string,
    ): boolean;
    history(): Promise<
      Array<{ hash: string; status: "Success" | "Failure" | "PartialSuccess"; timestampMs?: number; fees?: bigint }>
    >;
  };

  export interface NetworkInfo {
    name: string;
    chainKind: string;
    indexerHttp: string;
    nodeWs: string;
    proofServerUrl: string;
  }

  export const network: {
    current(): NetworkInfo;
    list(): Array<{ name: string; indexerHttp?: string; nodeWs?: string; proofServerUrl?: string }>;
    use(name: string): NetworkInfo;
  };

  export const contracts: {
    list(): Array<{ name: string; source?: string; outputDir?: string }>;
    /** The project's last deployment of `name` on the current network, or `null`. */
    deployed(name: string): { name: string; network: string; address?: string; txHash?: string } | null;
    inspect(name: string): {
      name: string;
      compactcVersion: string;
      languageVersion: string;
      runtimeVersion: string;
      schemaVersion: number;
      contractDir: string;
      manifest: { verifierKeys: number; proverKeys: number; zkir: number };
      circuits: Array<{ name: string; arguments: string[]; result: string }>;
      ledger: Array<{ name: string; exported: boolean }>;
      witnesses: Array<{ name: string; arguments: string[]; result: string }>;
    };
    /** Compare a deployment's verifier keys with the local build. */
    verify(
      name: string,
      address?: string,
    ): Promise<{ name: string; network: string; address: string; matched: string[]; mismatched: string[]; ok: boolean }>;
  };

  /** A transaction as the indexer records it. */
  export interface IndexedTransaction {
    kind: "Regular" | "System" | "BridgeClaim";
    id: number;
    hash: string;
    protocol_version: number;
    raw: string;
    block: { hash: string; height: number };
    regular: unknown;
    bridge_claim: unknown;
    dust_ledger_events: Array<{ kind: string; id: number; raw: string; max_id: number }>;
  }

  /** A transaction from the indexer, by hash. */
  export const tx: {
    (hash: string): Promise<IndexedTransaction>;
    /** Poll until the indexer has the transaction. */
    wait(hash: string, options?: { intervalMs?: number; timeoutMs?: number }): Promise<IndexedTransaction>;
  };

  export const prove: {
    /** The circuit size of a ZKIR circuit. */
    k(zkir: ByteInput): number;
    /** Fetch the SRS for circuits of size `k`. */
    fetchParams(k: number): Promise<true>;
    circuitInfo(zkirJson: string): { k: number; version: string };
    preimage(preimage: ByteInput): Promise<Uint8Array>;
    tx(unproven: ByteInput): Promise<Uint8Array>;
    check(preimage: ByteInput): Promise<Array<string | null>>;
  };

  export const address: {
    parseUnshielded(address: string): { kind: "unshielded"; hex: string };
    formatUnshielded(hex: string, network?: string): string;
    parseShielded(address: string): { kind: "shielded"; coinPublicKeyHex: string; encryptionPublicKeyHex: string };
  };

  /** The session's randomness: seed it for reproducible runs. */
  export const rng: {
    seed(seed: number | bigint | string): number;
    reset(): boolean;
    seeded(): boolean;
    bytes(n: number): Uint8Array;
  };

  export const bytes: {
    utf8Encode(text: string): Uint8Array;
    utf8Decode(bytes: Uint8Array | ArrayLike<number>): string;
    sha256(input: Uint8Array | string): Uint8Array;
    base64Encode(input: Uint8Array | string): string;
    base64Decode(base64: string): Uint8Array;
  };
}

declare module "moonproof/test" {
  import type { Expect, MatcherReturn, TestFixtures, TestType } from "ferrijs/test";
  import type { Account, Chain, Contract, Deploy, Receipt, Token } from "moonproof";

  export { describe, mergeExpects, mergeTests } from "ferrijs/test";
  export type {
    Account,
    Chain,
    Contract,
    ContractEvent,
    ContractShape,
    Contracts,
    DeployOptions,
    Effects,
    Receipt,
    Simulator,
    Token,
    Witnesses,
  } from "moonproof";
  export { NIGHT } from "moonproof";

  export interface MoonproofFixtures {
    /**
     * Which chain the tests run on: `"simulator"` or a network's name. Set
     * per file or `describe` with `test.use({ chainKind })`, per project,
     * or for the run with `--chain`.
     */
    chainKind: string;
    /** A test's timeout on a network, in milliseconds. Ten minutes unless `use` says otherwise. */
    networkTimeout: number;
    /** The worker's chain; on the simulator every test starts from its state. */
    chain: Chain;
    alice: Account;
    bob: Account;
    carol: Account;
    dave: Account;
    eve: Account;
    /** An account by any name; a name the project declares uses its keys. */
    account: (name: string) => Account;
    deploy: Deploy;
  }

  export const test: TestType<TestFixtures & MoonproofFixtures>;

  export const expect: Expect<{
    /**
     * The call was rejected; with `reason`, its assertion message contains
     * the string or matches the RegExp. The rejection is an `Error` with
     * `reason`, `contract` and `circuit` when an `assert` failed.
     */
    toRevert(received: Promise<unknown>, reason?: string | RegExp): Promise<MatcherReturn>;
    /** The call (a receipt, from `contract.tx.<circuit>()`) moved `holder`'s balance of `token` by `delta`. */
    toChangeBalance(
      received: Receipt | Promise<Receipt>,
      holder: Account | Contract<any, any>,
      delta: number | bigint,
      token?: Token | Uint8Array,
    ): Promise<MatcherReturn>;
    /**
     * `expect(contract).not.toExpose(secret)`: no trace of `secret` in the
     * contract's public state, or (on a receipt) in what the call puts on
     * chain. A secret is a Uint8Array, a UTF-8 string or an integer.
     */
    toExpose(received: Contract<any, any> | Receipt | Promise<Receipt>, secret: Uint8Array | string | bigint | number): Promise<MatcherReturn>;
    /** The call (a receipt) emitted an event of that standard-library kind or tag. */
    toEmit(received: Receipt | Promise<Receipt>, kindOrTag: string | number): Promise<MatcherReturn>;
  }>;

  export default test;
}
