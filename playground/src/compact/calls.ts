import type {
  CallableParam,
  CallableSignature,
  InvokeArguments,
  InvokeSource,
  JsonSchema,
} from "@barqjs/arc";

import type { CircuitSpec, ContractSurface, DevAccount, ParamSpec, WitnessSpec } from "./protocol.ts";

/**
 * The engine's schema with each `Uint`'s bound as the `bigint` the form
 * compares exactly: the engine sends it as digits (`x-compact-maximum`),
 * since a JSON number loses them past 2^53.
 */
function bounded(schema: Readonly<Record<string, unknown>>): JsonSchema {
  const out: Record<string, unknown> = { ...schema };
  const most = schema["x-compact-maximum"];
  if (typeof most === "string" && /^\d+$/.test(most)) out.maximum = BigInt(most);
  const nested = (value: unknown): unknown =>
    Array.isArray(value)
      ? value.map(nested)
      : value !== null && typeof value === "object"
        ? bounded(value as Record<string, unknown>)
        : value;
  for (const key of ["items", "prefixItems", "additionalProperties"] as const) {
    if (key in schema) out[key] = nested(schema[key]);
  }
  if (schema.properties !== null && typeof schema.properties === "object") {
    out.properties = Object.fromEntries(
      Object.entries(schema.properties).map(([name, value]) => [name, nested(value)]),
    );
  }
  return out as JsonSchema;
}

/**
 * A Compact type's schema, starting from the value the engine gives the
 * type, so a vector starts with its length of items and a struct with every
 * field rather than empty.
 */
function schemaOf(schema: Record<string, unknown>, start: unknown): JsonSchema {
  return { ...bounded(schema), default: start };
}

function paramOf(param: ParamSpec): CallableParam {
  return {
    name: param.name,
    schema: schemaOf(param.schema, param.defaultValue),
    type: param.typeLabel,
  };
}

/** An exported circuit as a call form reads it: a pure one changes no ledger. */
export function circuitSignature(contract: string, circuit: CircuitSpec): CallableSignature {
  return {
    id: `${contract}.${circuit.name}`,
    name: circuit.name,
    kind: circuit.pure ? "read" : "write",
    params: circuit.arguments.map(paramOf),
    returns: circuit.returnType,
  };
}

export function constructorSignature(surface: ContractSurface): CallableSignature {
  return {
    id: `${surface.name}.constructor`,
    name: surface.name,
    kind: "constructor",
    params: surface.constructorArgs.map(paramOf),
  };
}

/** What a witness answers with, as a field of the form. */
export function witnessParam(witness: WitnessSpec): CallableParam {
  return {
    name: witness.name,
    schema: schemaOf(witness.returnSchema, witness.defaultReturn),
    type: witness.returnType,
  };
}

/** Integers past a double's precision are kept as their digits, which the engine reads exactly. */
function exact(_key: string, value: unknown, context?: { source: string }): unknown {
  return typeof value === "number" && !Number.isSafeInteger(value) && context !== undefined
    ? context.source
    : value;
}

/** Code written for an argument: JSON, or a bare word (`0xab12`, `Red`) the engine reads by the type. */
export function writtenValue(text: string): unknown {
  try {
    return JSON.parse(text, exact);
  } catch {
    return text.trim();
  }
}

/**
 * The arguments as the engine takes them, in the parameters' order. A built
 * value goes as the form holds it: the engine reads a leaf's text by the
 * parameter's type (an integer's digits, `0x` bytes, an enum's variant).
 */
export function engineArguments(
  params: readonly ParamSpec[],
  args: InvokeArguments,
): unknown[] {
  return params.map((param) => {
    const given = args[param.name];
    if (given === undefined) return param.defaultValue;
    return "raw" in given ? writtenValue(given.raw) : given.value;
  });
}

/**
 * What fills a parameter from the accounts: a `Bytes<32>` is most often a
 * public key, so each account's coin public key is offered for it.
 */
export function accountSources(
  param: CallableParam,
  accounts: readonly DevAccount[],
): InvokeSource[] {
  const schema = param.schema;
  if (schema["x-compact-type"] !== "bytes" || schema["x-bytes-length"] !== 32) return [];
  return accounts.map((account) => ({
    label: `${account.name}'s coin public key`,
    value: `0x${account.coinPublicKey.replace(/^0x/, "")}`,
  }));
}
