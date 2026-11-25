// Type declarations for the `moonproof` module scripts, the console and
// tests share, and for `moonproof/test`, Playwright's test API with
// Compact contract fixtures. `moonproof build` declares each project
// contract in `Contracts`, which types `deploy` and the handle it
// returns; until then any name deploys, untyped.

declare module "moonproof" {
  /** A named party: the keys a deploy or a call is made with. */
  export interface Account {
    readonly name: string;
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

  /** A deployed contract, calling its circuits as one account. */
  export type Contract<S extends ContractShape = UntypedContract, PS = unknown> = Circuits<S> & {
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
  };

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

  /** Deploy a project contract. */
  export type Deploy = <K extends [keyof Contracts] extends [never] ? string : keyof Contracts & string, PS = unknown>(
    contract: K,
    options?: DeployOptions<ShapeOf<K>, PS>,
  ) => Promise<Contract<ShapeOf<K>, PS>>;

  /**
   * A chain to deploy the project's contracts on: the in-process
   * simulator, or a configured network signing with the unlocked wallet.
   */
  export interface Chain {
    /** `"simulator"`, or the network's name. */
    readonly kind: string;
    deploy: Deploy;
    /**
     * An account by name. On the simulator any name has keys of its own;
     * on a network only names mapped to the unlocked wallet resolve.
     */
    account(name: string): Account;
    /** Block time, in seconds since the Unix epoch. Simulator only. */
    now(): Promise<number>;
    /** Move the clock forward. Simulator only. */
    advance(seconds: number): Promise<void>;
    /** Save the chain's state; `revert` returns to it, as often as needed. Simulator only. */
    snapshot(): Promise<number>;
    revert(snapshot: number): Promise<void>;
  }

  /**
   * The in-process chain: the project's contracts execute their circuits
   * directly against their ledger state, without proofs, fees or a node.
   */
  export interface Simulator extends Chain {
    readonly kind: "simulator";
  }

  /** A new simulator for the project the working directory is in. */
  export function simulator(): Simulator;

  /** The configured network `network` (the session's when omitted). */
  export function connect(network?: string): Promise<Chain>;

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
  // transactions on the project's configured network. Declared untyped.
  export const load: any;
  export const deploy: any;
  export const join: any;
  export const scopedTx: any;
  export const wallet: any;
  export const network: any;
  export const contracts: any;
  export const tx: any;
  export const prove: any;
  export const address: any;
  export const rng: any;
  export const bytes: any;
}

declare module "moonproof/test" {
  import type { Expect, MatcherReturn, TestFixtures, TestType } from "ferrijs/test";
  import type { Account, Chain, Deploy } from "moonproof";

  export { describe, mergeExpects, mergeTests } from "ferrijs/test";
  export type { Account, Chain, Contract, ContractShape, Contracts, DeployOptions, Simulator, Witnesses } from "moonproof";

  export interface MoonproofFixtures {
    /** Which chain the tests run on: `"simulator"` or a network's name. */
    chainKind: string;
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
    /** The call was rejected; with `reason`, its message contains it. */
    toRevert(received: Promise<unknown>, reason?: string): Promise<MatcherReturn>;
  }>;

  export default test;
}
