// `@moonproof/node/test`: the contract fixtures, ergonomic helpers, invariant
// builder, and matchers bound to bun:test on Bun and to vitest on Node.

import type {
  Account,
  Chain,
  Contract,
  Deploy,
  InvariantConfig,
  InvariantReport,
  Token,
} from "./moonproof";

export type {
  Account,
  ActionRecord,
  Artifact,
  Chain,
  CircuitProfile,
  Contract,
  ContractEvent,
  ContractShape,
  ContractStateDiff,
  Contracts,
  DeployOptions,
  Effects,
  FieldChange,
  InspectedContractLedger,
  InvariantActionSpec,
  InvariantConfig,
  InvariantFailure,
  InvariantReport,
  InvariantSession,
  InvariantStep,
  Receipt,
  StaticAuditReport,
  StaticFinding,
  Token,
  WitnessCallRecord,
  Witnesses,
  ZkirCheckReport,
} from "./moonproof";
export { NIGHT } from "./moonproof";

/** What every test receives. */
export interface Fixtures {
  /** The test's chain; on the simulator every test starts from the same state. */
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

/** Options for the tests below in a block, set with `test.use`. */
export interface TestOptions {
  /** `"simulator"` or a network's name; the run's `--chain` by default. */
  chainKind?: string;
  /** A test's timeout, in milliseconds. */
  timeout?: number;
}

type Body = (fixtures: Fixtures) => unknown | Promise<unknown>;

export interface Describe {
  (name: string, body: () => void): void;
  only(name: string, body: () => void): void;
  skip(name: string, body: () => void): void;
}

export interface TestFunction {
  (name: string, body: Body, timeout?: number): void;
  only(name: string, body: Body, timeout?: number): void;
  skip(name: string, body: Body, timeout?: number): void;
  describe: Describe;
  use(options: TestOptions): void;
}

export const test: TestFunction;
export const describe: Describe;
export function beforeAll(fn: () => unknown): void;
export function afterAll(fn: () => unknown): void;
export function beforeEach(fn: () => unknown): void;
export function afterEach(fn: () => unknown): void;
/** The run's chain: `--chain`, the simulator by default. */
export const chainKind: string;
/** How long a test may take on a network, where every call is proven. */
export const networkTimeout: number;

/** Async guard returned by `scopedWitness`, compatible with `await using`. */
export interface ScopedWitnessGuard extends AsyncDisposable {
  /** Explicitly restore the witness snapshot captured when the guard was created. */
  dispose(): Promise<void>;
}

/**
 * Snapshot `chain`, run `await fn(chain)`, and always revert back to the
 * snapshot in `finally`, returning `fn`'s resolved value.
 */
export function withSnapshot<T>(chain: Chain, fn: (chain: Chain) => T | Promise<T>): Promise<T>;

/**
 * Snapshot witnesses on `contract`, apply `overrides`, run `await fn(contract)`,
 * and always restore the witness snapshot in `finally`.
 */
export function withWitness<C extends Contract<any, any>, T>(
  contract: C,
  overrides: Record<string, unknown>,
  fn: (contract: C) => T | Promise<T>,
): Promise<T>;

/**
 * Snapshot witnesses on `contract`, apply `overrides`, and return an
 * `AsyncDisposable` guard that reverts witnesses when disposed (works with
 * `await using _ = await scopedWitness(contract, { ... })`).
 */
export function scopedWitness(
  contract: Contract<any, any>,
  overrides: Record<string, unknown>,
): Promise<ScopedWitnessGuard>;

/**
 * Start a persistent caller prank for `account` on `chain`, run `await fn(chain)`,
 * and always call `stopPrank()` in `finally`.
 */
export function withPrank<T>(
  chain: Chain,
  account: Account,
  fn: (chain: Chain) => T | Promise<T>,
): Promise<T>;

/** Stateful action callback registered on `InvariantSuite`. */
export type InvariantActionHandler = (
  seed: bigint,
  stepIndex: number,
) => void | string | Promise<void | string>;

/** Invariant predicate callback registered on `InvariantSuite`. */
export type InvariantCheckHandler = () =>
  | void
  | boolean
  | string
  | Promise<void | boolean | string>;

/** Fluent stateful invariant fuzzing builder over a `Chain`. */
export interface InvariantSuite {
  /** Register a weighted async stateful action. */
  action(name: string, weight: number, fn: InvariantActionHandler): this;
  /** Register an async stateful action with default weight `1`. */
  action(name: string, fn: InvariantActionHandler): this;
  /** Register an async invariant checked after every action step. */
  invariant(name: string, fn: InvariantCheckHandler): this;
  /** Execute the invariant campaign and return its structured report. */
  run(config?: InvariantConfig): Promise<InvariantReport>;
}

/** Create a fluent `InvariantSuite` bound to `chain`. */
export function invariants(chain: Chain): InvariantSuite;

/** Expected matcher shape for `toChangeState(field, expected?)`. */
export type StateChangeExpectation =
  | string
  | number
  | bigint
  | boolean
  | RegExp
  | {
      kind?: "added" | "removed" | "modified";
      before?: string | number | bigint | boolean | RegExp;
      after?: string | number | bigint | boolean | RegExp;
    };

/** The contract matchers, beside the runner's own. */
export interface Expectation {
  not: Expectation;
  resolves: Expectation;
  rejects: Expectation;
  /**
   * The call was rejected; with `reason`, its assertion message contains
   * the string or matches the RegExp. The rejection is an `Error` with
   * `reason`, `contract` and `circuit` when an `assert` failed.
   */
  toRevert(reason?: string | RegExp): Promise<void>;
  /** The call (a receipt from `contract.tx.<circuit>()`) moved `holder`'s balance of `token` by `delta`. */
  toChangeBalance(holder: Account | Contract<any, any>, delta: number | bigint, token?: Token | Uint8Array): Promise<void>;
  /** `secret` shows in the contract's public state, or (on a receipt) in what the call put on chain. */
  toExpose(secret: Uint8Array | string | bigint | number): Promise<void>;
  /** The call (a receipt) emitted an event of that standard-library kind or tag. */
  toEmit(kindOrTag: string | number): Promise<void>;
  /** The contract, artifact, or `StaticAuditReport` passed the static `MP001`–`MP005` privacy audit. */
  toPassPrivacyAudit(): Promise<void>;
  /** The receipt, `{ receipt, diffs }`, or ZKIR report(s) passed live ZKIR v3.2 verification. */
  toPassZkirCheck(): Promise<void>;
  /** The receipt, `{ receipt, diffs }`, or `ContractStateDiff[]` changed ledger `field`. */
  toChangeState(field: string, expected?: StateChangeExpectation): Promise<void>;
  /** The `InvariantReport` passed all invariants across every run and step. */
  toHoldAllInvariants(): Promise<void>;
  [matcher: string]: any;
}

/** The runner's `expect` (bun:test or vitest) with the contract matchers, and its helpers (`expect.objectContaining`, ...). */
export interface ExpectStatic {
  (value: unknown): Expectation;
  [helper: string]: any;
}
export const expect: ExpectStatic;

export default test;
