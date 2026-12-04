// `moonproof/test`: contract fixtures, ergonomic test helpers, invariant
// builder, and matchers bound to the runtime's own test runner (bun:test under
// Bun, vitest under Node; see test-bun.mjs and test-node.mjs). Every rule they
// apply (accounts, isolation, balance changes, events, exposure, diffs, ZKIR,
// static audit, invariant shrinking) is the core's; this file only binds it to
// the runner.
import { createRequire } from "node:module";

const native = createRequire(import.meta.url)("./index.js");

const asyncDisposeSymbol = Symbol.asyncDispose ?? Symbol.for("Symbol.asyncDispose");

/**
 * Snapshot `chain`, run `await fn(chain)`, and always revert back to the
 * snapshot in `finally`, returning `fn`'s resolved value.
 */
export async function withSnapshot(chain, fn) {
  const snap = await chain.snapshot();
  try {
    return await fn(chain);
  } finally {
    await chain.revert(snap);
  }
}

/**
 * Snapshot witness configuration on `contract`, apply each `{ name: value }`
 * override in `overrides`, run `await fn(contract)`, and always restore the
 * witness snapshot in `finally`.
 */
export async function withWitness(contract, overrides, fn) {
  const snap = await contract.snapshotWitnesses();
  try {
    for (const [name, value] of Object.entries(overrides)) {
      await contract.setWitness(name, value);
    }
    return await fn(contract);
  } finally {
    await contract.revertWitnesses(snap);
  }
}

/**
 * Snapshot witness configuration on `contract`, apply each `{ name: value }`
 * override in `overrides`, and return an `AsyncDisposable` guard that restores
 * the witness snapshot when disposed (works with `await using _ = await scopedWitness(...)`).
 */
export async function scopedWitness(contract, overrides) {
  const snap = await contract.snapshotWitnesses();
  let disposed = false;
  const dispose = async () => {
    if (disposed) return;
    disposed = true;
    await contract.revertWitnesses(snap);
  };
  try {
    for (const [name, value] of Object.entries(overrides)) {
      await contract.setWitness(name, value);
    }
  } catch (err) {
    await dispose();
    throw err;
  }
  return {
    dispose,
    [asyncDisposeSymbol]: dispose,
  };
}

/**
 * Start a persistent caller prank on `chain` for `account`, run `await fn(chain)`,
 * and always call `stopPrank()` in `finally`.
 */
export async function withPrank(chain, account, fn) {
  await chain.startPrank(account);
  try {
    return await fn(chain);
  } finally {
    await chain.stopPrank();
  }
}

/**
 * Fluent builder for stateful invariant fuzzing over a `Chain`, driven by
 * `moonproof-testkit`'s deterministic PRNG, expected-revert rollback, and
 * delta-debugging shrinking engine.
 */
export class InvariantSuite {
  constructor(chain) {
    this._chain = chain;
    this._actions = [];
    this._invariants = [];
  }

  /**
   * Register a weighted async stateful action.
   *
   * Returning `undefined` or a string commits the step; throwing treats it as
   * an expected revert (rolled back and ignored by the driver).
   */
  action(name, weightOrFn, maybeFn) {
    const weight = typeof weightOrFn === "function" ? 1 : weightOrFn;
    const fn = typeof weightOrFn === "function" ? weightOrFn : maybeFn;
    if (typeof fn !== "function") {
      throw new TypeError(`invariant action \`${name}\` requires a handler function`);
    }
    this._actions.push({ name, weight, fn });
    return this;
  }

  /**
   * Register an async invariant checked after every action step.
   *
   * Returning `false`, a non-empty violation string, or throwing reports an
   * invariant violation and triggers delta-debugging shrinking.
   */
  invariant(name, fn) {
    if (typeof fn !== "function") {
      throw new TypeError(`invariant \`${name}\` requires a predicate function`);
    }
    this._invariants.push({ name, fn });
    return this;
  }

  /** Execute the invariant campaign and return its `InvariantReport`. */
  async run(config) {
    const actionSpecs = this._actions.map(({ name, weight }) => ({ name, weight }));
    const invariantNames = this._invariants.map(({ name }) => name);
    const session = this._chain.beginInvariants(actionSpecs, invariantNames, config);

    while (true) {
      const step = await session.nextStep();
      if (step.kind === "runAction") {
        const entry = this._actions[step.actionIndex];
        try {
          const res = await entry.fn(step.stepSeed, step.stepIndex);
          const detail = res === undefined || res === null ? "" : String(res);
          await session.submitAction(true, detail);
        } catch (err) {
          const reason =
            typeof err?.reason === "string"
              ? err.reason
              : err instanceof Error
                ? err.message
                : String(err);
          await session.submitAction(false, reason);
        }
      } else if (step.kind === "checkInvariant") {
        const entry = this._invariants[step.invariantIndex];
        try {
          const res = await entry.fn();
          if (res === false) {
            await session.submitInvariant(`invariant \`${entry.name}\` returned false`);
          } else if (typeof res === "string" && res.length > 0) {
            await session.submitInvariant(res);
          } else {
            await session.submitInvariant(null);
          }
        } catch (err) {
          const message = err instanceof Error ? err.message : String(err);
          await session.submitInvariant(message || `invariant \`${entry.name}\` threw`);
        }
      } else if (step.kind === "finished") {
        return step.report;
      } else {
        throw new Error(`unexpected invariant step kind: ${String(step.kind)}`);
      }
    }
  }
}

/** Create a fluent `InvariantSuite` bound to `chain`. */
export function invariants(chain) {
  return new InvariantSuite(chain);
}

// Attach fluent ergonomic helpers onto native prototypes when extensible.
if (native.Chain?.prototype) {
  if (!("invariants" in native.Chain.prototype)) {
    native.Chain.prototype.invariants = function () {
      return invariants(this);
    };
  }
  if (!("withSnapshot" in native.Chain.prototype)) {
    native.Chain.prototype.withSnapshot = function (fn) {
      return withSnapshot(this, fn);
    };
  }
  if (!("withPrank" in native.Chain.prototype)) {
    native.Chain.prototype.withPrank = function (account, fn) {
      return withPrank(this, account, fn);
    };
  }
}

if (native.Contract?.prototype) {
  if (!("withWitness" in native.Contract.prototype)) {
    native.Contract.prototype.withWitness = function (overrides, fn) {
      return withWitness(this, overrides, fn);
    };
  }
  if (!("scopedWitness" in native.Contract.prototype)) {
    native.Contract.prototype.scopedWitness = function (overrides) {
      return scopedWitness(this, overrides);
    };
  }
}

function extractDiffs(target) {
  if (Array.isArray(target)) return target;
  if (target && Array.isArray(target.diffs)) return target.diffs;
  if (target && Array.isArray(target.stateDiffs)) return target.stateDiffs;
  if (target && target.receipt && Array.isArray(target.receipt.stateDiffs)) return target.receipt.stateDiffs;
  if (target && Array.isArray(target.changes)) return [target];
  return [];
}

function extractZkirReports(target) {
  if (Array.isArray(target)) return target;
  if (target && Array.isArray(target.zkirReports)) return target.zkirReports;
  if (target && target.receipt && Array.isArray(target.receipt.zkirReports)) return target.receipt.zkirReports;
  if (target && typeof target.circuit === "string" && typeof target.passed === "boolean") return [target];
  return [];
}

function matchesExpectedValue(actual, expected) {
  if (expected instanceof RegExp) {
    return actual !== undefined && expected.test(actual);
  }
  return actual === String(expected);
}

function changeMatches(change, expected) {
  if (expected === undefined) return true;
  if (
    expected !== null &&
    typeof expected === "object" &&
    !(expected instanceof RegExp) &&
    ("before" in expected || "after" in expected || "kind" in expected)
  ) {
    if ("kind" in expected && expected.kind !== undefined && change.kind !== expected.kind) {
      return false;
    }
    if ("before" in expected && expected.before !== undefined && !matchesExpectedValue(change.before, expected.before)) {
      return false;
    }
    if ("after" in expected && expected.after !== undefined && !matchesExpectedValue(change.after, expected.after)) {
      return false;
    }
    return true;
  }
  return matchesExpectedValue(change.after, expected);
}

/** The fixtures and matchers, bound to `runner` (bun:test or vitest). */
export function bind(runner) {
  /** The chain the run tests on: `MOONPROOF_TEST_CHAIN`, the simulator by default. */
  const chainKind = process.env.MOONPROOF_TEST_CHAIN || "simulator";
  /** How long a test may take on a network, where every call is proven. */
  const networkTimeout = 10 * 60 * 1000;

  // One chain per kind in a process: the run's, and any a block picks
  // with `test.use({ chainKind })`.
  const chains = new Map();
  function chain(kind) {
    if (!chains.has(kind)) chains.set(kind, kind === "simulator" ? Promise.resolve(native.simulator()) : native.connect(kind));
    return chains.get(kind);
  }

  // Options `test.use` sets, scoped to the enclosing `describe`: blocks
  // register synchronously, so a stack mirrors their nesting.
  const scopes = [{}];
  const current = () => scopes[scopes.length - 1];

  // Accounts resolve only when a test asks for one: on a network, only the
  // signing wallet and names mapped to it exist.
  function fixtures(chain) {
    const account = (name) => chain.account(name);
    const named = Object.fromEntries(
      ["alice", "bob", "carol", "dave", "eve"].map((name) => [name, { get: () => account(name), enumerable: true }]),
    );
    return Object.defineProperties(
      { chain, account, deploy: (contract, options) => chain.deploy(contract, options) },
      named,
    );
  }

  function wrap(register) {
    return (name, body, timeout) => {
      const kind = current().chainKind ?? chainKind;
      return register(
        name,
        async () => {
          const c = await chain(kind);
          const saved = c.kind === "simulator" ? await c.snapshot() : undefined;
          try {
            await body(fixtures(c));
          } finally {
            if (typeof c.setZkirCheck === "function") c.setZkirCheck(false);
            if (c.kind === "simulator" && typeof c.stopPrank === "function") await c.stopPrank();
            if (saved !== undefined) await c.revert(saved);
            // Counts are per process and cumulative, so the last write
            // holds them all; worker processes may end without an exit
            // event.
            if (process.env.MOONPROOF_COVERAGE_DIR) native.writeCoverage();
          }
        },
        timeout ?? current().timeout ?? (kind === "simulator" ? undefined : networkTimeout),
      );
    };
  }

  function scoped(register) {
    return (name, body) =>
      register(name, () => {
        scopes.push({ ...current() });
        try {
          return body();
        } finally {
          scopes.pop();
        }
      });
  }
  const describe = Object.assign(scoped(runner.describe), {
    only: scoped(runner.describe.only),
    skip: scoped(runner.describe.skip),
  });

  const test = Object.assign(wrap(runner.test), {
    only: wrap(runner.test.only),
    skip: wrap(runner.test.skip),
    describe,
    /** Options for the tests below in this block: `chainKind`, `timeout`. */
    use: (options) => Object.assign(current(), options),
  });

  function revertMatches(error, reason) {
    if (reason === undefined) return true;
    const text = typeof error?.reason === "string" ? error.reason : String(error?.message ?? error);
    return reason instanceof RegExp ? reason.test(text) : text.includes(reason);
  }

  runner.expect.extend({
    /** The call was rejected; with `reason`, its assertion message contains the string or matches the RegExp. */
    async toRevert(received, reason) {
      let error;
      try {
        await received;
      } catch (thrown) {
        error = thrown ?? new Error("rejected");
      }
      const pass = error !== undefined && revertMatches(error, reason);
      const wanted = reason === undefined ? "to revert" : `to revert with ${reason}`;
      return {
        pass,
        message: () =>
          error === undefined ? `expected the call ${wanted}, but it succeeded` : `expected the call ${wanted}: ${error.message}`,
      };
    },
    /** The call moved `who`'s balance of `token` (NIGHT by default) by `delta`. */
    async toChangeBalance(received, who, delta, token) {
      const receipt = await received;
      const actual = receipt.balanceChange(who, token);
      return {
        pass: actual === BigInt(delta),
        message: () => `expected a balance change of ${delta}, it changed by ${actual}`,
      };
    },
    /** The call emitted an event of that kind (`"UnshieldedMint"`) or tag. */
    async toEmit(received, event) {
      const receipt = await received;
      return {
        pass: receipt.emitted(event),
        message: () => `expected the call to emit ${event}; it emitted ${receipt.events.map((e) => e.kind ?? e.tag).join(", ") || "none"}`,
      };
    },
    /** `secret` shows in the contract's public state, or in what a receipt's call put on chain. */
    async toExpose(received, secret) {
      const target = await received;
      const pass = target instanceof native.Contract ? await target.exposes(secret) : target.exposes(secret);
      return { pass, message: () => (pass ? "expected the secret to stay off chain, but it is there" : "expected the secret on chain") };
    },
    /** The contract, artifact, or `StaticAuditReport` passed the static `MP001`–`MP005` privacy audit. */
    async toPassPrivacyAudit(received) {
      const target = await received;
      let report;
      if (target && typeof target.staticAudit === "function") {
        report = await target.staticAudit();
      } else {
        report = target;
      }
      const pass = Boolean(report && report.clean === true);
      return {
        pass,
        message: () =>
          pass
            ? `expected contract \`${report?.contractName ?? "unknown"}\` to fail static privacy audit, but it was clean`
            : `expected contract \`${report?.contractName ?? "unknown"}\` to pass static privacy audit:\n${report?.pretty ?? String(report)}`,
      };
    },
    /** The receipt, `{ receipt, diffs }`, or ZKIR report array passed live ZKIR v3.2 verification. */
    async toPassZkirCheck(received) {
      const target = await received;
      const reports = extractZkirReports(target);
      const pass = reports.length > 0 && reports.every((r) => r.passed);
      return {
        pass,
        message: () => {
          if (pass) {
            return `expected ZKIR check to fail, but ${reports.length} circuit(s) passed`;
          }
          if (reports.length === 0) {
            return "expected at least one ZKIR check report, but none were recorded (enable chain.setZkirCheck(true))";
          }
          const failed = reports
            .filter((r) => !r.passed)
            .map((r) => `${r.circuit}: ${r.error ?? "failed"}`)
            .join("; ");
          return `expected ZKIR check to pass, but failed: ${failed}`;
        },
      };
    },
    /** The receipt, `{ receipt, diffs }`, or `ContractStateDiff[]` changed ledger `field` (optionally matching `expected`). */
    async toChangeState(received, field, expected) {
      const target = await received;
      const diffs = extractDiffs(target);
      const matching = diffs.flatMap((d) => (d.changes ?? []).filter((c) => c.field === field));
      const pass = matching.some((c) => changeMatches(c, expected));
      const summary = diffs.map((d) => d.pretty).join("\n") || "(no state changes)";
      return {
        pass,
        message: () =>
          pass
            ? `expected state not to change field \`${field}\`, but got:\n${summary}`
            : `expected state to change field \`${field}\`${expected !== undefined ? ` to ${JSON.stringify(expected)}` : ""}, got:\n${summary}`,
      };
    },
    /** The `InvariantReport` passed all invariants across every run and step. */
    async toHoldAllInvariants(received) {
      const report = await received;
      const pass = Boolean(report && report.passed === true);
      return {
        pass,
        message: () =>
          pass
            ? `expected an invariant violation, but campaign passed: ${report?.pretty ?? ""}`
            : `expected all invariants to hold:\n${report?.pretty ?? String(report)}`,
      };
    },
  });

  const { beforeAll, afterAll, beforeEach, afterEach, expect } = runner;
  return {
    test,
    expect,
    describe,
    beforeAll,
    afterAll,
    beforeEach,
    afterEach,
    NIGHT: native.NIGHT,
    chainKind,
    networkTimeout,
    withSnapshot,
    withWitness,
    scopedWitness,
    withPrank,
    invariants,
  };
}
