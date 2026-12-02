import type { TestNode } from "@barqjs/arc-workbench";
import { bundleTsTest } from "../preview/bundler.ts";
import {
  NIGHT,
  createMoonproofNodeModule,
  createMoonproofSdkModule,
  type MoonproofBridgeHost,
} from "./moonproof-shim.ts";
import type { Files } from "./protocol.ts";

/**
 * Statically discover `test(...)` / `it(...)` titles AND exact 1-based line numbers
 * for the sidebar Test Explorer so clicking "Go to source" jumps straight to the test.
 */
export function discoverTsTestNode(path: string, source: string): TestNode {
  const cases: TestNode[] = [];
  const lines = source.split("\n");
  const regex = /\b(?:test|it)\s*\(\s*["'`]([^"'`]+)["'`]/;
  let idx = 0;

  for (let i = 0; i < lines.length; i++) {
    const match = regex.exec(lines[i]!);
    if (match) {
      cases.push({
        id: `${path}::${idx++}`,
        name: match[1]!,
        status: "queued",
        location: { uri: path, line: i + 1 },
      });
    }
  }

  return {
    id: path,
    name: path.split("/").pop() ?? path,
    status: "queued",
    location: { uri: path, line: 1 },
    children: cases,
  };
}

function stringify(v: unknown): string {
  if (typeof v === "bigint") return `${v.toString()}n`;
  try {
    return JSON.stringify(v, (_k, val) => (typeof val === "bigint" ? `${val.toString()}n` : val));
  } catch {
    return String(v);
  }
}

function makeExpect(actual: unknown, negated = false) {
  const assertCond = (cond: boolean, msg: string) => {
    const pass = negated ? !cond : cond;
    if (!pass) throw new Error(negated ? `NOT: ${msg}` : msg);
  };

  const api: Record<string, unknown> = {
    get not() {
      return makeExpect(actual, !negated);
    },
    toBe(expected: unknown) {
      assertCond(
        Object.is(actual, expected),
        `Expected ${stringify(actual)} to be ${stringify(expected)}`,
      );
    },
    toEqual(expected: unknown) {
      assertCond(
        stringify(actual) === stringify(expected),
        `Expected ${stringify(actual)} to equal ${stringify(expected)}`,
      );
    },
    toBeTruthy() {
      assertCond(Boolean(actual), `Expected ${stringify(actual)} to be truthy`);
    },
    toBeFalsy() {
      assertCond(!actual, `Expected ${stringify(actual)} to be falsy`);
    },
    toBeDefined() {
      assertCond(actual !== undefined, `Expected value to be defined`);
    },
    toBeGreaterThan(n: number | bigint) {
      assertCond(
        (typeof actual === "number" || typeof actual === "bigint") && actual > n,
        `Expected ${stringify(actual)} to be > ${stringify(n)}`,
      );
    },
    toBeGreaterThanOrEqual(n: number | bigint) {
      assertCond(
        (typeof actual === "number" || typeof actual === "bigint") && actual >= n,
        `Expected ${stringify(actual)} to be >= ${stringify(n)}`,
      );
    },
    toContain(sub: unknown) {
      if (typeof actual === "string" && typeof sub === "string") {
        assertCond(actual.includes(sub), `Expected "${actual}" to contain "${sub}"`);
        return;
      }
      if (Array.isArray(actual)) {
        assertCond(actual.includes(sub), `Expected array ${stringify(actual)} to contain ${stringify(sub)}`);
        return;
      }
      throw new Error(`toContain requires string or array, got ${typeof actual}`);
    },
    /** Real `@moonproof/node/test` matcher: asserts a circuit call promise reverted. */
    async toRevert(reason?: string | RegExp) {
      let threw: unknown = undefined;
      let didThrow = false;
      try {
        await (typeof actual === "function" ? (actual as () => unknown)() : actual);
      } catch (err) {
        didThrow = true;
        threw = err;
      }
      if (negated) {
        if (didThrow) {
          throw new Error(
            `Expected call NOT to revert, but reverted with: ${
              threw instanceof Error ? threw.message : String(threw)
            }`,
          );
        }
        return;
      }
      if (!didThrow) {
        throw new Error(
          reason
            ? `Expected call to revert with ${String(reason)}, but it succeeded`
            : `Expected call to revert, but it succeeded`,
        );
      }
      if (reason !== undefined) {
        const msg = threw instanceof Error ? threw.message : String(threw);
        const matched = typeof reason === "string" ? msg.includes(reason) : reason.test(msg);
        if (!matched) {
          throw new Error(`Expected revert reason "${msg}" to match ${String(reason)}`);
        }
      }
    },
    /** Real `@moonproof/node/test` matcher: asserts secret appears in receipt or contract public state. */
    async toExpose(secret: unknown) {
      const target = await actual;
      const exposesFn =
        target && typeof target === "object" && "exposes" in target
          ? (target as { exposes: (s: unknown) => boolean | Promise<boolean> }).exposes
          : undefined;
      if (typeof exposesFn !== "function") {
        throw new Error(`toExpose() requires a Receipt or Contract handle`);
      }
      const exposed = await exposesFn(secret);
      assertCond(
        Boolean(exposed),
        `Expected target to expose secret ${stringify(secret)} in public state/output`,
      );
    },
    /** Real `@moonproof/node/test` matcher: asserts a receipt emitted an event. */
    async toEmit(kindOrTag: string | number) {
      const target = await actual;
      const emittedFn =
        target && typeof target === "object" && "emitted" in target
          ? (target as { emitted: (k: string | number) => boolean }).emitted
          : undefined;
      if (typeof emittedFn !== "function") {
        throw new Error(`toEmit() requires a Receipt`);
      }
      assertCond(Boolean(emittedFn(kindOrTag)), `Expected receipt to emit "${kindOrTag}"`);
    },
  };

  return api;
}

/**
 * Compile and execute a workspace `*.test.ts` file completely in-browser via
 * `esbuild-wasm` using the real `@moonproof/node/test` fixture & matcher API.
 */
export async function runTsTestFile(
  path: string,
  files: Files,
  host: MoonproofBridgeHost,
): Promise<TestNode> {
  const startAll = performance.now();
  const source = files[path] ?? "";
  const discovered = discoverTsTestNode(path, source).children ?? [];
  const compiled = await bundleTsTest(path, files);

  const nodeMod = createMoonproofNodeModule(host);
  const sdkMod = createMoonproofSdkModule(host);

  interface RegisteredCase {
    name: string;
    line: number;
    fn: (fixtures: Record<string, unknown>) => Promise<void> | void;
  }
  const registered: RegisteredCase[] = [];
  const suiteStack: string[] = [];
  const beforeEachFns: Array<() => Promise<void> | void> = [];
  const afterEachFns: Array<() => Promise<void> | void> = [];

  const describe = (name: string, fn: () => void) => {
    suiteStack.push(name);
    try {
      fn();
    } finally {
      suiteStack.pop();
    }
  };
  (describe as unknown as Record<string, unknown>).only = describe;
  (describe as unknown as Record<string, unknown>).skip = () => {};

  const registerTest = (
    name: string,
    fn: (fixtures: Record<string, unknown>) => Promise<void> | void,
  ) => {
    const full = suiteStack.length > 0 ? `${suiteStack.join(" › ")} › ${name}` : name;
    const matched = discovered.find((d) => d.name === name);
    registered.push({ name: full, line: matched?.location?.line ?? 1, fn });
  };
  const testFn = Object.assign(registerTest, {
    describe,
    only: registerTest,
    skip: () => {},
    use: () => {},
  });

  const g = globalThis as Record<string, unknown>;
  g.__MOONPROOF_NODE_MOD__ = nodeMod;
  g.__MOONPROOF_SDK_MOD__ = sdkMod;
  g.__MOONPROOF_TEST_MOD__ = {
    test: testFn,
    it: testFn,
    describe,
    expect: (v: unknown) => makeExpect(v, false),
    beforeEach: (fn: () => Promise<void> | void) => beforeEachFns.push(fn),
    afterEach: (fn: () => Promise<void> | void) => afterEachFns.push(fn),
    beforeAll: (fn: () => Promise<void> | void) => beforeEachFns.push(fn),
    afterAll: (fn: () => Promise<void> | void) => afterEachFns.push(fn),
    NIGHT,
  };

  try {
    new Function(compiled)();
  } catch (err) {
    const msg = err instanceof Error ? err.message : String(err);
    return {
      id: path,
      name: path.split("/").pop() ?? path,
      status: "failed",
      duration: Math.max(1, Math.round(performance.now() - startAll)),
      failure: { message: msg, location: { uri: path, line: 1 } },
      location: { uri: path, line: 1 },
      children: [],
    };
  }

  const children: TestNode[] = [];
  let anyFailed = false;

  for (let i = 0; i < registered.length; i++) {
    const t = registered[i]!;
    const t0 = performance.now();
    // Each test gets a clean snapshot isolated on the simulator (matching `@moonproof/node/test`!).
    const baseSnap = (await host.snapshot(`test-${i}`)).id;
    try {
      for (const hook of beforeEachFns) await hook();
      const chain = nodeMod.simulator();
      const fixtures = {
        chain,
        deploy: chain.deploy,
        account: chain.account,
        alice: (chain.account as (n: string) => unknown)("alice"),
        bob: (chain.account as (n: string) => unknown)("bob"),
        carol: (chain.account as (n: string) => unknown)("charlie"),
        dave: (chain.account as (n: string) => unknown)("deployer"),
        eve: (chain.account as (n: string) => unknown)("bob"),
      };
      await t.fn(fixtures);
      for (const hook of afterEachFns) await hook();
      children.push({
        id: `${path}::${i}`,
        name: t.name,
        status: "passed",
        duration: Math.max(1, Math.round(performance.now() - t0)),
        location: { uri: path, line: t.line },
      });
    } catch (err) {
      anyFailed = true;
      const msg = err instanceof Error ? err.message : String(err);
      children.push({
        id: `${path}::${i}`,
        name: t.name,
        status: "failed",
        duration: Math.max(1, Math.round(performance.now() - t0)),
        failure: { message: msg, location: { uri: path, line: t.line } },
        location: { uri: path, line: t.line },
      });
    } finally {
      await host.revertSnapshot(baseSnap).catch(() => {});
    }
  }

  return {
    id: path,
    name: path.split("/").pop() ?? path,
    status: anyFailed ? "failed" : "passed",
    duration: Math.max(1, Math.round(performance.now() - startAll)),
    location: { uri: path, line: 1 },
    children,
  };
}
