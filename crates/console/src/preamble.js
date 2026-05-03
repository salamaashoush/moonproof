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

