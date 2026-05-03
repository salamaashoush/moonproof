/**
 * `JSON` value → typed TS value helpers, used by the source emitted
 * by `moonproof codegen --lang ts`.
 *
 * The on-chain runtime's `runtime::ledger` module projects each
 * ledger field into JSON against its IR descriptor — byte buffers
 * become hex strings, enums become variant-name strings, structs
 * become objects, `Uint<…>` above 2^53 becomes a string. Typed TS
 * callers want `Uint8Array` / `bigint` / a domain enum / a typed
 * interface. These helpers bridge the two; codegen emits per-
 * descriptor calls into them.
 *
 * Each helper throws [`DecodeError`] on shape mismatch — the caller
 * (typically a generated decoder) catches and rewraps with the field
 * name so the user sees a clean error chain.
 */

/** Failure to project a runtime JSON value into a typed TS binding. */
export class DecodeError extends Error {
  constructor(message: string) {
    super(`compact-json decode: ${message}`);
    this.name = "DecodeError";
  }
}

function typeLabel(v: unknown): string {
  if (v === null) return "null";
  if (Array.isArray(v)) return "array";
  return typeof v;
}

export function decodeBool(v: unknown): boolean {
  if (typeof v !== "boolean") {
    throw new DecodeError(`expected bool, got ${typeLabel(v)}`);
  }
  return v;
}

/**
 * Decode a `Uint<…>`-typed JSON value into a `bigint`. Runtime emits
 * these as JSON numbers (≤ 2^53) or strings (> 2^53); both shapes
 * round-trip.
 */
export function decodeBigInt(v: unknown): bigint {
  if (typeof v === "number") {
    if (!Number.isInteger(v)) {
      throw new DecodeError(`expected integer, got ${v}`);
    }
    return BigInt(v);
  }
  if (typeof v === "string") {
    try {
      return BigInt(v);
    } catch (e) {
      throw new DecodeError(`expected u128-bounded number, got \`${v}\`: ${e}`);
    }
  }
  throw new DecodeError(`expected number or string, got ${typeLabel(v)}`);
}

/** Decode a `Counter`-typed value into a `number` (truncates above 2^53). */
export function decodeUint64(v: unknown): number {
  if (typeof v === "number" && Number.isInteger(v) && v >= 0) {
    return v;
  }
  if (typeof v === "string") {
    const n = Number(v);
    if (Number.isInteger(n) && n >= 0) return n;
  }
  throw new DecodeError(`expected u64-bounded number, got ${typeLabel(v)}`);
}

export function decodeString(v: unknown): string {
  if (typeof v !== "string") {
    throw new DecodeError(`expected string, got ${typeLabel(v)}`);
  }
  return v;
}

/** Decode a runtime hex-string into a fresh `Uint8Array`. */
export function decodeHexBytes(v: unknown): Uint8Array {
  const s = decodeString(v);
  if (s.length % 2 !== 0) {
    throw new DecodeError(`hex string length must be even, got ${s.length}`);
  }
  const out = new Uint8Array(s.length / 2);
  for (let i = 0; i < out.length; i++) {
    const byte = Number.parseInt(s.slice(i * 2, i * 2 + 2), 16);
    if (Number.isNaN(byte)) {
      throw new DecodeError(`invalid hex at offset ${i * 2}: \`${s}\``);
    }
    out[i] = byte;
  }
  return out;
}

/** Decode a runtime hex-string into a `Uint8Array` with length check. */
export function decodeHexBytesN(v: unknown, n: number): Uint8Array {
  const bytes = decodeHexBytes(v);
  if (bytes.length !== n) {
    throw new DecodeError(`hex string decoded to ${bytes.length} bytes, expected ${n}`);
  }
  return bytes;
}

/**
 * Decode a JSON array into a `T[]` using a per-element decoder. Used
 * by `List<T>` and `Set<T>` readers (both surface as JSON arrays via
 * `runtime::ledger`).
 */
export function decodeArray<T>(v: unknown, elem: (item: unknown) => T): T[] {
  if (!Array.isArray(v)) {
    throw new DecodeError(`expected array, got ${typeLabel(v)}`);
  }
  return v.map(elem);
}

/** Decode a fixed-length JSON array. Codegen emits this for `Vector<N, T>`. */
export function decodeArrayN<T>(v: unknown, n: number, elem: (item: unknown) => T): T[] {
  if (!Array.isArray(v)) {
    throw new DecodeError(`expected array of length ${n}, got ${typeLabel(v)}`);
  }
  if (v.length !== n) {
    throw new DecodeError(`expected array of length ${n}, got length ${v.length}`);
  }
  return v.map(elem);
}

/** Borrow the inner object of a JSON `{}`. */
export function decodeObject(v: unknown): Record<string, unknown> {
  if (v === null || typeof v !== "object" || Array.isArray(v)) {
    throw new DecodeError(`expected object, got ${typeLabel(v)}`);
  }
  return v as Record<string, unknown>;
}

/**
 * Look up `name` on `obj`. Generated struct decoders chain this for
 * every field; missing-field errors point at the field name so the
 * caller sees which descriptor slot was off.
 */
export function objectField(obj: Record<string, unknown>, name: string): unknown {
  if (!(name in obj)) {
    throw new DecodeError(`missing object field \`${name}\``);
  }
  return obj[name];
}

/**
 * Decode a JSON enum variant — the runtime emits enums as the
 * variant name string. The `lookup` callback returns `undefined` for
 * unknown variants.
 */
export function decodeEnum<T>(v: unknown, lookup: (s: string) => T | undefined): T {
  const s = decodeString(v);
  const got = lookup(s);
  if (got === undefined) {
    throw new DecodeError(`enum variant \`${s}\` not recognised`);
  }
  return got;
}

/**
 * Decode the runtime's `Map<K, V>` projection (a JSON object keyed
 * by the stringified key) into a `Map<K, V>`. The key decoder
 * receives the stringified key; for `Bytes<N>` keys that's hex, for
 * `Uint<…>` keys it's the decimal number.
 */
export function decodeMap<K, V>(
  v: unknown,
  keyFromStr: (s: string) => K,
  valueDecoder: (item: unknown) => V,
): Map<K, V> {
  const obj = decodeObject(v);
  const out = new Map<K, V>();
  for (const [k, val] of Object.entries(obj)) {
    out.set(keyFromStr(k), valueDecoder(val));
  }
  return out;
}

/**
 * Decode a single tuple element by index. Tuples are JSON arrays;
 * generated code calls this once per element with the right
 * per-element decoder.
 */
export function tupleElem(v: unknown, index: number, arity: number): unknown {
  if (!Array.isArray(v)) {
    throw new DecodeError(`expected tuple (array of ${arity}), got ${typeLabel(v)}`);
  }
  if (v.length !== arity) {
    throw new DecodeError(`expected tuple of arity ${arity}, got length ${v.length}`);
  }
  return v[index];
}
