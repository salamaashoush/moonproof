import { type InspectedValue, inspectJson } from "@barqjs/arc";

const HEX = /^0x(?:[0-9a-fA-F]{2})*$/;
const DIGITS = /^-?\d+$/;

function hexBytes(text: string): Uint8Array {
  const bytes = new Uint8Array((text.length - 2) / 2);
  for (let at = 0; at < bytes.length; at++) {
    bytes[at] = Number.parseInt(text.slice(2 + at * 2, 4 + at * 2), 16);
  }
  return bytes;
}

/**
 * A value as the engine writes it in JSON, read back for a `ValueInspector`.
 * The engine writes `Bytes<N>` as `0x` hex and an integer past 2^53 as its
 * decimal digits, so those strings are bytes and integers again; a Compact
 * value has no other string of either shape.
 */
export function inspectCompact(value: unknown): InspectedValue {
  if (typeof value === "string") {
    if (HEX.test(value)) return { kind: "bytes", value: hexBytes(value) };
    if (DIGITS.test(value)) return { kind: "integer", value: BigInt(value) };
    return { kind: "string", value };
  }
  if (Array.isArray(value)) return { kind: "list", items: value.map(inspectCompact) };
  if (value !== null && typeof value === "object" && !(value instanceof Uint8Array)) {
    return {
      kind: "object",
      entries: Object.entries(value).map(([key, item]) => ({ key, value: inspectCompact(item) })),
    };
  }
  return inspectJson(value);
}

/** A circuit declared to return `[]` returns nothing worth showing. */
export function returnsNothing(result: unknown): boolean {
  return Array.isArray(result) && result.length === 0;
}
