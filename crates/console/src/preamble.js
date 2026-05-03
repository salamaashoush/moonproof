// Tiny JS shim loaded once per REPL session before the user gets a
// prompt. Keeps the Rust side small: anything that's idiomatic in JS
// (formatting helpers, host-fn JSON wrappers) lives here.
//
// Globals defined:
//   __format(value)  — REPL pretty-printer used by `engine.rs::eval`.
//   wallet.*, network.*, …  — host fns wrapped to return parsed
//     objects when the underlying Rust closure returned a JSON string.

globalThis.__format = function (v) {
  if (v === null) return "null";
  if (v === undefined) return "undefined";
  const t = typeof v;
  if (t === "string") return JSON.stringify(v);
  if (t === "number" || t === "boolean") return String(v);
  if (t === "bigint") return `${v.toString()}n`;
  if (t === "function") {
    const name = v.name || "(anonymous)";
    return `[Function: ${name}]`;
  }
  if (t === "symbol") return v.toString();
  if (Array.isArray(v)) {
    return "[ " + v.map(__format).join(", ") + " ]";
  }
  if (v instanceof Error) {
    return `${v.name}: ${v.message}`;
  }
  // Promise — surface the unresolved state; the REPL drives async
  // host fns explicitly via `await`, so a bare promise leak is
  // typically a missing `await` the user wants to see.
  if (v && typeof v.then === "function") {
    return "Promise { <pending> }";
  }
  if (t === "object") {
    try {
      return JSON.stringify(v, (_k, val) =>
        typeof val === "bigint" ? `${val.toString()}n` : val,
      );
    } catch {
      return "[Object]";
    }
  }
  return String(v);
};

// Wrap a deployed-contract metadata object in a JS Proxy so the
// caller can write `await c.increment()` / `c.ledger.round()` —
// circuit and ledger name lookups dispatch back into Rust through
// the `__callCircuit` / `__readLedger` host functions.
//
// Reserved property names short-circuit to the underlying meta
// object so `c.address`, `c.name`, `c.id` keep working as plain
// fields.
globalThis.__wrapDeployed = function (meta) {
  const reserved = new Set([
    "id",
    "name",
    "address",
    "circuits",
    "ledger",
    "__handleKind",
  ]);
  const circuitSet = new Set(meta.circuits);
  const ledgerSet = new Set(meta.ledger);

  const ledgerProxy = new Proxy(
    {},
    {
      get(_t, field) {
        if (typeof field === "symbol") return undefined;
        if (ledgerSet.has(field)) {
          // Host fn returns the field as a JSON string so amounts /
          // bytes / nested storage shapes survive the boundary
          // intact. Lift back into a real JS value here.
          return () => JSON.parse(__readLedger(meta.id, field));
        }
        return undefined;
      },
      ownKeys() {
        return [...meta.ledger];
      },
      getOwnPropertyDescriptor() {
        return { enumerable: true, configurable: true };
      },
    },
  );

  return new Proxy(meta, {
    get(t, prop) {
      if (typeof prop === "symbol") return t[prop];
      if (prop === "ledger") return ledgerProxy;
      if (reserved.has(prop)) return t[prop];
      if (circuitSet.has(prop)) {
        return (...args) =>
          __callCircuit(t.id, prop, JSON.stringify(args ?? []));
      }
      return Reflect.get(t, prop);
    },
    has(t, prop) {
      return reserved.has(prop) || circuitSet.has(prop) || prop === "ledger";
    },
    ownKeys(t) {
      return [...meta.circuits, "id", "name", "address", "ledger"];
    },
    getOwnPropertyDescriptor() {
      return { enumerable: true, configurable: true };
    },
  });
};

