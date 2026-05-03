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
// Hex encode/decode helpers — pure JS, no host fn round-trip.
globalThis.hex = {
  encode(bytes) {
    let out = "";
    const arr = bytes instanceof Uint8Array ? bytes : new Uint8Array(bytes);
    for (let i = 0; i < arr.length; i++) {
      out += arr[i].toString(16).padStart(2, "0");
    }
    return out;
  },
  decode(str) {
    const trimmed = str.startsWith("0x") || str.startsWith("0X") ? str.slice(2) : str;
    if (trimmed.length % 2 !== 0) {
      throw new Error(`hex string length must be even (got ${trimmed.length})`);
    }
    const out = new Uint8Array(trimmed.length / 2);
    for (let i = 0; i < out.length; i++) {
      const byte = parseInt(trimmed.slice(i * 2, i * 2 + 2), 16);
      if (Number.isNaN(byte)) {
        throw new Error(`invalid hex byte at offset ${i * 2}`);
      }
      out[i] = byte;
    }
    return out;
  },
};

// Wall-clock helpers.
globalThis.time = {
  now() {
    return Date.now();
  },
  // Async sleep — backed by `tokio::time::sleep` in `__sleepMs`. The
  // returned Promise resolves on the same QuickJS context the eval
  // started on; safe to `await` from top-level REPL input or scripts.
  sleep(ms) {
    return __sleepMs(ms);
  },
};

// Promise-based polling helper.
//   await until(() => condition, { intervalMs: 250, timeoutMs: 30000 })
// Resolves when `predicate()` (sync or async) returns truthy. Rejects
// on timeout. Predicate exceptions abort the loop. The check fires
// once before the first sleep so an already-true condition exits
// immediately.
globalThis.until = async function (predicate, opts = {}) {
  const interval = opts.intervalMs ?? 250;
  const timeout = opts.timeoutMs ?? 30000;
  const deadline = Date.now() + timeout;
  while (true) {
    const result = await predicate();
    if (result) return result;
    if (Date.now() >= deadline) {
      throw new Error(`until() timed out after ${timeout}ms`);
    }
    await __sleepMs(interval);
  }
};

// Assertion helpers — the smallest test surface a script needs.
// `assert(cond, msg?)` throws if cond is falsy. `assertEq(a, b, msg?)`
// uses Object.is-style equality with bigint awareness so
// `assertEq(1n, 1n)` succeeds.
globalThis.assert = function (cond, msg) {
  if (!cond) {
    throw new Error(`assertion failed${msg ? `: ${msg}` : ""}`);
  }
};
globalThis.assertEq = function (a, b, msg) {
  const eq =
    typeof a === "bigint" || typeof b === "bigint"
      ? typeof a === typeof b && a === b
      : Object.is(a, b);
  if (!eq) {
    throw new Error(
      `assertEq failed${msg ? ` (${msg})` : ""}: ${__format(a)} !== ${__format(b)}`,
    );
  }
};

// `bytes` namespace — wraps the host-side __bytes module plus pure-JS
// utf8 helpers. Hex stays on its own top-level global (`hex.encode`,
// `hex.decode`) for backward compat.
globalThis.bytes = {
  utf8Encode(str) {
    const out = [];
    for (let i = 0; i < str.length; i++) {
      let cp = str.charCodeAt(i);
      if (cp >= 0xd800 && cp <= 0xdbff && i + 1 < str.length) {
        const next = str.charCodeAt(i + 1);
        if (next >= 0xdc00 && next <= 0xdfff) {
          cp = 0x10000 + ((cp - 0xd800) << 10) + (next - 0xdc00);
          i++;
        }
      }
      if (cp < 0x80) {
        out.push(cp);
      } else if (cp < 0x800) {
        out.push(0xc0 | (cp >> 6), 0x80 | (cp & 0x3f));
      } else if (cp < 0x10000) {
        out.push(0xe0 | (cp >> 12), 0x80 | ((cp >> 6) & 0x3f), 0x80 | (cp & 0x3f));
      } else {
        out.push(
          0xf0 | (cp >> 18),
          0x80 | ((cp >> 12) & 0x3f),
          0x80 | ((cp >> 6) & 0x3f),
          0x80 | (cp & 0x3f),
        );
      }
    }
    return new Uint8Array(out);
  },
  utf8Decode(bytes) {
    const arr = bytes instanceof Uint8Array ? bytes : new Uint8Array(bytes);
    let out = "";
    let i = 0;
    while (i < arr.length) {
      const b = arr[i++];
      let cp;
      if (b < 0x80) {
        cp = b;
      } else if (b < 0xc0) {
        throw new Error(`invalid utf8 leading byte 0x${b.toString(16)} at ${i - 1}`);
      } else if (b < 0xe0) {
        cp = ((b & 0x1f) << 6) | (arr[i++] & 0x3f);
      } else if (b < 0xf0) {
        cp = ((b & 0x0f) << 12) | ((arr[i++] & 0x3f) << 6) | (arr[i++] & 0x3f);
      } else {
        cp =
          ((b & 0x07) << 18) |
          ((arr[i++] & 0x3f) << 12) |
          ((arr[i++] & 0x3f) << 6) |
          (arr[i++] & 0x3f);
      }
      if (cp >= 0x10000) {
        cp -= 0x10000;
        out += String.fromCharCode(0xd800 + (cp >> 10), 0xdc00 + (cp & 0x3ff));
      } else {
        out += String.fromCharCode(cp);
      }
    }
    return out;
  },
  sha256(input) {
    return __bytes.sha256(input);
  },
  blake2b(input, outBytes) {
    return __bytes.blake2b(input, outBytes);
  },
  base64Encode(input) {
    return __bytes.base64Encode(input);
  },
  base64Decode(s) {
    return __bytes.base64Decode(s);
  },
};

// Attach `tx.wait(hash, opts?)` to the bound `tx` function so scripts
// can poll the indexer until a hash shows up. Defers to the
// preamble's `until(...)` helper for the polling loop. Defaults: 500ms
// interval, 60s timeout. Surface the resolved tx the same shape
// `tx(hash)` returns. Bind only when the host fn registered the
// function — keeps the preamble tolerant of test contexts where the
// host bridge isn't installed.
if (typeof globalThis.tx === "function") {
  globalThis.tx.wait = async function (hash, opts = {}) {
    const intervalMs = opts.intervalMs ?? 500;
    const timeoutMs = opts.timeoutMs ?? 60000;
    return until(
      async () => {
        try {
          return await tx(hash);
        } catch {
          return null;
        }
      },
      { intervalMs, timeoutMs },
    );
  };
}

globalThis.__wrapDeployed = function (meta) {
  const reserved = new Set([
    "id",
    "name",
    "address",
    "circuits",
    "ledger",
    "circuitMaintenanceTx",
    "contractMaintenanceTx",
    "__handleKind",
  ]);
  const circuitSet = new Set(meta.circuits);
  const ledgerSet = new Set(meta.ledger);

  // Mirror midnight-js's `deployed.circuitMaintenanceTx[circuitId]`
  // surface (packages/contracts/src/tx-interfaces.ts:112-149). One
  // entry per provable circuit, each exposing
  // `removeVerifierKey()` and `insertVerifierKey(newVk)`. The host
  // fns block on the runtime's CircuitMaintenanceTx.
  const circuitMaintenanceTx = new Proxy(
    {},
    {
      get(_t, prop) {
        if (typeof prop === "symbol") return undefined;
        if (!circuitSet.has(prop)) return undefined;
        return {
          removeVerifierKey: () => __circuitMaintenanceRemoveVk(meta.id, prop),
          insertVerifierKey: (vk) =>
            __circuitMaintenanceInsertVk(meta.id, prop, vk),
        };
      },
      ownKeys() {
        return [...meta.circuits];
      },
      getOwnPropertyDescriptor() {
        return { enumerable: true, configurable: true };
      },
    },
  );

  // Mirror midnight-js's `deployed.contractMaintenanceTx` surface
  // (packages/contracts/src/tx-interfaces.ts:184-209) — one method,
  // `replaceAuthority(newAuthority)`, taking a 32-byte signing key.
  const contractMaintenanceTx = {
    replaceAuthority: (newAuthority) =>
      __contractMaintenanceReplaceAuthority(meta.id, newAuthority),
  };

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
      if (prop === "circuitMaintenanceTx") return circuitMaintenanceTx;
      if (prop === "contractMaintenanceTx") return contractMaintenanceTx;
      if (reserved.has(prop)) return t[prop];
      if (circuitSet.has(prop)) {
        return (...args) =>
          __callCircuit(t.id, prop, JSON.stringify(args ?? []));
      }
      return Reflect.get(t, prop);
    },
    has(t, prop) {
      return (
        reserved.has(prop) ||
        circuitSet.has(prop) ||
        prop === "ledger" ||
        prop === "circuitMaintenanceTx" ||
        prop === "contractMaintenanceTx"
      );
    },
    ownKeys(t) {
      return [
        ...meta.circuits,
        "id",
        "name",
        "address",
        "ledger",
        "circuitMaintenanceTx",
        "contractMaintenanceTx",
      ];
    },
    getOwnPropertyDescriptor() {
      return { enumerable: true, configurable: true };
    },
  });
};

