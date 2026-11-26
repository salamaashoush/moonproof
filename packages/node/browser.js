// `@moonproof/node` in a browser: the chain API of the Node addon over
// the same core, compiled to WebAssembly. Contracts, receipts and chains
// take the shapes they have under Node and Bun.
import init, * as wasm from "./wasm/moonproof_node.js";

await init();

/** NIGHT, the native unshielded token. */
export const NIGHT = "0".repeat(64);

export const Artifact = wasm.Artifact;

/** Names a circuit cannot take as a method, because a contract has them. */
const RESERVED = new Set([
  "name", "address", "account", "as", "state", "privateState", "call", "merklePath",
  "publicState", "mintedToken", "exposes", "circuitMaintenanceTx",
  "contractMaintenanceTx", "ledger", "tx", "constructor",
]);

const handles = new WeakMap();

async function fetched(url) {
  const response = await fetch(url);
  if (!response.ok) throw new Error(`fetching ${url}: ${response.status} ${response.statusText}`);
  return new Uint8Array(await response.arrayBuffer());
}

/**
 * Load the compiled contract served at `url`: the directory
 * `moonproof build` writes, holding `compiler/runtime-ir.cbor` (or
 * `runtime-ir.cbor`) and `keys/<circuit>.verifier`.
 */
export async function load(url, name) {
  const base = new URL(url.endsWith("/") ? url : `${url}/`, globalThis.location?.href);
  name ??= base.pathname.split("/").filter(Boolean).pop();
  const ir = await fetched(new URL("compiler/runtime-ir.cbor", base)).catch(() =>
    fetched(new URL("runtime-ir.cbor", base)),
  );
  const probe = wasm.Artifact.fromBytes(name, ir, {});
  const keys = Object.fromEntries(
    await Promise.all(
      probe.provable.map(async (circuit) => [
        circuit,
        await fetched(new URL(`keys/${circuit}.verifier`, base)),
      ]),
    ),
  );
  probe.free();
  return wasm.Artifact.fromBytes(name, ir, keys);
}

function bytesOf(hex) {
  return Uint8Array.from(hex.match(/../g) ?? [], (b) => parseInt(b, 16));
}

/** A contract where a circuit takes one, as the `{ bytes }` it is. */
function scriptValue(value) {
  if (handles.has(value)) return { bytes: bytesOf(value.address) };
  if (Array.isArray(value)) return value.map(scriptValue);
  return value;
}

/** A balance's holder: a contract, or an account by its `userAddress`. */
function holderOf(who) {
  return handles.has(who) ? { contract: who.address } : who;
}

/** A deployed contract; made by `chain.deploy` or `chain.join`. */
export class Contract {
  constructor() {
    throw new TypeError("a Contract comes from chain.deploy or chain.join");
  }
}

/** What a circuit call returned and did. */
export class Receipt {
  constructor() {
    throw new TypeError("a Receipt comes from contract.tx");
  }
}

function receiptOf(inner) {
  const receipt = Object.create(Receipt.prototype);
  for (const field of ["result", "effects", "events", "balanceChanges", "calls", "publicData", "txHash", "blockHeight"]) {
    Object.defineProperty(receipt, field, { get: () => inner[field], enumerable: true });
  }
  receipt.balanceChange = (who, token) => inner.balanceChange(holderOf(who), token);
  receipt.emitted = (event) => inner.emitted(event);
  receipt.exposes = (secret) => inner.exposes(secret);
  return receipt;
}

function contractOf(handle) {
  const contract = Object.create(Contract.prototype);
  handles.set(contract, handle);
  const artifact = handle.artifact;
  const call = (circuit, args, receipt) =>
    handle.call(circuit, args.map(scriptValue), receipt);
  Object.defineProperties(contract, {
    name: { value: handle.name, enumerable: true },
    address: { get: () => handle.address, enumerable: true },
    account: { get: () => handle.account, enumerable: true },
  });
  contract.as = (account) => contractOf(handle.as(account.name));
  contract.call = (circuit, ...args) => call(circuit, args, false);
  contract.state = () => handle.state();
  contract.privateState = () => handle.privateState();
  contract.merklePath = (field, leaf, index) =>
    handle.merklePath(field, scriptValue(leaf), index);
  contract.publicState = () => handle.publicState();
  contract.mintedToken = (domainSep) => handle.mintedToken(domainSep);
  contract.exposes = (secret) => handle.exposes(secret);
  contract.ledger = Object.fromEntries(artifact.ledger.map((field) => [field, () => handle.read(field)]));
  contract.tx = {};
  for (const circuit of artifact.circuits) {
    contract.tx[circuit] = async (...args) => receiptOf(await call(circuit, args, true));
    if (!RESERVED.has(circuit)) contract[circuit] = (...args) => call(circuit, args, false);
  }
  contract.circuitMaintenanceTx = Object.fromEntries(
    artifact.provable.map((circuit) => [
      circuit,
      {
        removeVerifierKey: () => handle.removeVerifierKey(circuit),
        insertVerifierKey: (key) => handle.insertVerifierKey(circuit, key),
      },
    ]),
  );
  contract.contractMaintenanceTx = {
    replaceAuthority: (signingKey) => handle.replaceAuthority(signingKey),
  };
  return contract;
}

/** A chain to deploy contracts on; made by `simulator()`. */
export class Chain {
  constructor() {
    throw new TypeError("a Chain comes from simulator()");
  }
}

function chainOf(inner) {
  const chain = Object.create(Chain.prototype);
  Object.defineProperty(chain, "kind", { value: inner.kind, enumerable: true });
  chain.account = (name) => inner.account(name);
  chain.deploy = async (artifact, options) => contractOf(await inner.deploy(artifact, options));
  chain.join = async (artifact, address, options) =>
    contractOf(await inner.join(artifact, address, options));
  chain.balance = (holder, token) => inner.balance(holderOf(holder), token);
  chain.fund = (holder, amount, token) => inner.fund(holderOf(holder), amount, token);
  chain.now = () => inner.now();
  chain.advance = (seconds) => inner.advance(seconds);
  chain.snapshot = () => inner.snapshot();
  chain.revert = (snapshot) => inner.revert(snapshot);
  chain.batch = (body) => inner.batch(body);
  return chain;
}

/** A new in-page simulator: contracts run without proofs, fees or a node. */
export function simulator() {
  return chainOf(wasm.simulator());
}
