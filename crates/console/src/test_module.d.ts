// Type declarations for `moonproof/test`: Playwright's test API with
// Compact contract fixtures. `moonproof build` declares each project
// contract in `Contracts`, which types `deploy` and the handle it
// returns; until then any name deploys, untyped.

declare module "moonproof/test" {
  import type { Expect, MatcherReturn, TestFixtures, TestType } from "ferrijs/test";

  export { describe, mergeExpects, mergeTests } from "ferrijs/test";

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
    /** Who deploys: the constructor's `ownPublicKey()`. Defaults to `alice`. */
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

  /** The chain the worker's tests share; every test starts from its state. */
  export interface Chain {
    readonly kind: "simulator";
    /** Block time, in seconds since the Unix epoch. */
    now(): Promise<number>;
    /** Move the clock forward. */
    advance(seconds: number): Promise<void>;
    /** Save the chain's state; `revert` returns to it. */
    snapshot(): Promise<number>;
    revert(snapshot: number): Promise<void>;
  }

  export interface MoonproofFixtures {
    /** Which chain the tests run on: `test.use({ chainKind })`. */
    chainKind: "simulator";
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
