// `@moonproof/node/test`: the contract fixtures and matchers, bound to
// bun:test on Bun and to vitest on Node.

import type { Account, Chain, Contract, Deploy, Receipt, Token } from "./moonproof";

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
  Token,
  Witnesses,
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
  [matcher: string]: any;
}

/** The runner's `expect` (bun:test or vitest) with the contract matchers, and its helpers (`expect.objectContaining`, ...). */
export interface ExpectStatic {
  (value: unknown): Expectation;
  [helper: string]: any;
}
export const expect: ExpectStatic;

export default test;
