#!/usr/bin/env node
/**
 * Persistent NDJSON differential conformance worker for upstream
 * `compactc`-emitted `contract/index.js` running on `@midnight-ntwrk/compact-runtime`.
 *
 * Protocol (one JSON object per line on stdin, one JSON response per line on stdout):
 *
 * Typed wire encoding (unambiguous across Uint8Array / bigint / plain objects):
 *   - `{ "$u8": "<hex>" }`      <-> Uint8Array
 *   - `{ "$bi": "<decimal>" }`  <-> bigint
 *   - primitives, arrays, plain objects pass through 1-to-1
 *
 * Commands:
 *   1. `{ cmd: "ping" }`
 *      -> `{ ok: true, runtimeVersion: "..." }`
 *
 *   2. `{ cmd: "init", contractJs, coinPkHex, time, privateState, ctorArgs, witnessNames, witnessQueue }`
 *      -> `{ ok: true, stateHex, privateState, zswap, witnessCalls }`
 *         or `{ ok: false, error }`
 *
 *   3. `{ cmd: "call", contractJs, circuit, stateHex, contractAddressHex, coinPkHex, time, privateState, args, witnessNames, witnessQueue }`
 *      -> `{ ok: true, stateHex, privateState, result, input, output, privateTranscriptOutputs, publicTranscript, zswap, witnessCalls }`
 *         or `{ ok: false, error }`
 */

import * as readline from "node:readline";
import { pathToFileURL } from "node:url";
import * as rt from "@midnight-ntwrk/compact-runtime";

const moduleCache = new Map();

function decodeWire(v) {
  if (v === null || v === undefined || typeof v !== "object") {
    return v;
  }
  if (Array.isArray(v)) {
    return v.map(decodeWire);
  }
  const keys = Object.keys(v);
  if (keys.length === 1 && keys[0] === "$u8" && typeof v.$u8 === "string") {
    return new Uint8Array(Buffer.from(v.$u8, "hex"));
  }
  if (keys.length === 1 && keys[0] === "$bi" && typeof v.$bi === "string") {
    return BigInt(v.$bi);
  }
  const out = {};
  for (const [k, val] of Object.entries(v)) {
    out[k] = decodeWire(val);
  }
  return out;
}

function encodeWire(v) {
  if (v === null || v === undefined) {
    return null;
  }
  if (typeof v === "bigint") {
    return { $bi: v.toString() };
  }
  if (v instanceof Uint8Array) {
    return { $u8: Buffer.from(v).toString("hex") };
  }
  if (typeof v !== "object") {
    return v;
  }
  if (Array.isArray(v)) {
    return v.map(encodeWire);
  }
  const out = {};
  for (const [k, val] of Object.entries(v)) {
    out[k] = encodeWire(val);
  }
  return out;
}

function normalizeAlignment(alignment) {
  if (!Array.isArray(alignment)) {
    return [];
  }
  const out = [];
  for (const seg of alignment) {
    if (seg?.tag === "atom") {
      if (seg.value?.tag === "field") {
        out.push("field");
      } else if (seg.value?.tag === "bytes") {
        out.push(`bytes:${seg.value.length}`);
      } else if (seg.value?.tag === "compress") {
        out.push("compress");
      } else {
        out.push(JSON.stringify(seg.value));
      }
    } else {
      out.push(JSON.stringify(seg));
    }
  }
  return out;
}

function normalizeAlignedValue(av) {
  if (!av) {
    return { atoms: [], alignment: [] };
  }
  const atoms = (av.value || []).map((bytes) =>
    Buffer.from(bytes instanceof Uint8Array ? bytes : new Uint8Array(bytes)).toString("hex"),
  );
  return {
    atoms,
    alignment: normalizeAlignment(av.alignment),
  };
}

function normalizeOp(op) {
  if (typeof op === "string") {
    return { op };
  }
  if (op && typeof op === "object") {
    const keys = Object.keys(op);
    if (keys.length === 1) {
      const tag = keys[0];
      const payload = op[tag];
      const entry = { op: tag };
      if (tag === "popeq" && payload && payload.result !== undefined && payload.result !== null) {
        entry.popeqResult = normalizeAlignedValue(payload.result);
      }
      return entry;
    }
  }
  return { op: String(op) };
}

function hexBytes(v) {
  if (typeof v === "string") {
    return v.replace(/^0x/i, "").toLowerCase();
  }
  if (v instanceof Uint8Array) {
    return Buffer.from(v).toString("hex");
  }
  if (v && typeof v === "object" && v.bytes) {
    return hexBytes(v.bytes);
  }
  return "";
}

function normalizeZswap(z) {
  if (!z) {
    return { currentIndex: 0, inputs: [], outputs: [] };
  }
  const normCoin = (c) => ({
    nonce: hexBytes(c?.nonce),
    color: hexBytes(c?.color),
    value: String(c?.value ?? "0"),
  });
  return {
    currentIndex: Number(z.currentIndex ?? 0),
    inputs: (z.inputs || []).map((inp) => ({
      coin: normCoin(inp?.coinInfo ?? inp),
      mtIndex: inp?.mt_index !== undefined ? String(inp.mt_index) : undefined,
    })),
    outputs: (z.outputs || []).map((out) => ({
      coin: normCoin(out?.coinInfo ?? out),
      recipientIsLeft: Boolean(out?.recipient?.is_left),
      recipientLeft: hexBytes(out?.recipient?.left),
      recipientRight: hexBytes(out?.recipient?.right),
    })),
  };
}

function makeWitnesses(witnessNames, witnessQueue, witnessCalls) {
  const queues = {};
  for (const [name, entries] of Object.entries(witnessQueue || {})) {
    queues[name] = entries.slice();
  }
  const names = new Set([...(witnessNames || []), ...Object.keys(queues)]);
  const witnesses = {};
  for (const name of names) {
    witnesses[name] = (ctx, ..._args) => {
      witnessCalls.push(name);
      const q = queues[name];
      if (!q || q.length === 0) {
        throw new Error(`conformance worker: no scripted response queued for witness '${name}'`);
      }
      const next = q.shift();
      const nextPrivateState =
        next.nextPrivateState !== undefined
          ? decodeWire(next.nextPrivateState)
          : ctx.privateState;
      const value = decodeWire(next.value);
      return [nextPrivateState, value];
    };
  }
  return witnesses;
}

async function loadContractModule(contractJs) {
  let mod = moduleCache.get(contractJs);
  if (!mod) {
    mod = await import(pathToFileURL(contractJs).href);
    moduleCache.set(contractJs, mod);
  }
  return mod;
}

async function handleRequest(req) {
  if (req.cmd === "ping") {
    return { ok: true, runtimeVersion: rt.versionString };
  }

  const mod = await loadContractModule(req.contractJs);
  const witnessCalls = [];
  const witnesses = makeWitnesses(req.witnessNames, req.witnessQueue, witnessCalls);
  const contract = new mod.Contract(witnesses);

  if (req.cmd === "init") {
    const ctorCtx = {
      initialPrivateState: decodeWire(req.privateState ?? null),
      initialZswapLocalState: rt.emptyZswapLocalState(req.coinPkHex),
    };
    const ctorArgs = (req.ctorArgs || []).map(decodeWire);
    const init = await contract.initialState(ctorCtx, ...ctorArgs);
    const stateHex = Buffer.from(init.currentContractState.serialize()).toString("hex");
    return {
      ok: true,
      stateHex,
      privateState: encodeWire(init.currentPrivateState ?? null),
      zswap: normalizeZswap(init.currentZswapLocalState),
      witnessCalls,
    };
  }

  if (req.cmd === "call") {
    const cs = rt.ContractState.deserialize(new Uint8Array(Buffer.from(req.stateHex, "hex")));
    const ctx = rt.createCircuitContext({
      circuitId: req.circuit,
      contractAddress: req.contractAddressHex,
      coinPublicKeyOrZswapState: req.coinPkHex,
      contractState: cs,
      privateState: decodeWire(req.privateState ?? null),
      time: typeof req.time === "number" ? req.time : 0,
    });
    const circuitFn = contract.circuits[req.circuit];
    if (typeof circuitFn !== "function") {
      throw new Error(`circuit '${req.circuit}' not found in ${req.contractJs}`);
    }
    const args = (req.args || []).map(decodeWire);
    const res = await circuitFn(ctx, ...args);

    const nextCs = new rt.ContractState();
    nextCs.data = res.context.callContext.currentQueryContext.state;
    const stateHex = Buffer.from(nextCs.serialize()).toString("hex");

    const traceList = res.context.callProofDataTrace || [];
    const trace = traceList.length > 0 ? traceList[traceList.length - 1] : null;

    return {
      ok: true,
      hasProofTrace: trace !== null,
      stateHex,
      privateState: encodeWire(res.context.callContext.currentPrivateState ?? null),
      result: encodeWire(res.result),
      input: trace ? normalizeAlignedValue(trace.input) : null,
      output: trace ? normalizeAlignedValue(trace.output) : null,
      privateTranscriptOutputs: trace
        ? (trace.privateTranscriptOutputs || []).map(normalizeAlignedValue)
        : [],
      publicTranscript: trace ? (trace.publicTranscript || []).map(normalizeOp) : [],
      zswap: normalizeZswap(trace?.zswapLocalState ?? res.context.callContext.currentZswapLocalState),
      witnessCalls,
    };
  }

  throw new Error(`unknown command '${req.cmd}'`);
}

const rl = readline.createInterface({ input: process.stdin, crlfDelay: Infinity });
for await (const line of rl) {
  if (!line.trim()) {
    continue;
  }
  let response;
  try {
    const req = JSON.parse(line);
    response = await handleRequest(req);
  } catch (err) {
    response = {
      ok: false,
      error: err instanceof Error ? err.message : String(err),
    };
  }
  process.stdout.write(`${JSON.stringify(response)}\n`);
}
