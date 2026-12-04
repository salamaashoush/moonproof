// `@moonproof/node` in a browser: the chain API of the Node addon over
// the same core, compiled to WebAssembly. Contracts, receipts and chains
// take the shapes they have under Node and Bun.
import init, * as wasm from "./wasm/moonproof_node.js";

/** Resolves once the underlying WebAssembly module is instantiated. */
export const ready = init();
await ready;

/** NIGHT, the native unshielded token. */
export const NIGHT = "0".repeat(64);

export { Artifact } from "./wasm/moonproof_node.js";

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
  const contentType = response.headers.get("content-type") ?? "";
  if (contentType.includes("text/html")) {
    throw new Error(`fetching ${url}: received HTML instead of binary artifact (SPA fallback)`);
  }
  return new Uint8Array(await response.arrayBuffer());
}

/**
 * Load the compiled contract served at `url`: the directory
 * `moonproof build` writes, holding `contract.mpir` (or
 * `compiler/contract.mpir`, with legacy `runtime-ir.cbor` fallback) and
 * `keys/<circuit>.verifier`.
 */
export async function load(url, name) {
  const base = new URL(url.endsWith("/") ? url : `${url}/`, globalThis.location?.href);
  name ??= base.pathname.split("/").filter(Boolean).pop();
  const ir = await fetched(new URL("contract.mpir", base))
    .catch(() => fetched(new URL("compiler/contract.mpir", base)))
    .catch(() => fetched(new URL("runtime-ir.cbor", base)))
    .catch(() => fetched(new URL("compiler/runtime-ir.cbor", base)));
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
  return wasm.Artifact.fromBytes(name, ir, keys, base.href.replace(/\/$/, ""));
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

/**
 * Connect to a Midnight network using a connected wallet (standard
 * `@midnight-ntwrk/dapp-connector-api` `ConnectedAPI` or `@moonproof/node`'s
 * `ConnectedWallet`), proving through an HTTP proof server and fetching
 * contract ZK keys lazily by URL.
 */
export async function connect(wallet, options = {}) {
  if (!wallet || typeof wallet !== "object") {
    throw new TypeError("connect(wallet, options?) expects a connected wallet");
  }
  const isLocalWallet = wallet instanceof wasm.ConnectedWallet;
  const config = await wallet.getConfiguration();
  const indexerUrl = options.indexerUrl ?? config?.indexerUri;
  const proofServerUrl = options.proofServerUrl ?? config?.proverServerUri;
  const networkId = options.networkId ?? config?.networkId;

  if (!indexerUrl) {
    throw new Error("connect: no indexerUrl provided and wallet.getConfiguration().indexerUri is missing");
  }
  if (!proofServerUrl) {
    throw new Error(
      "connect: no proofServerUrl provided and wallet.getConfiguration().proverServerUri is missing",
    );
  }
  if (!networkId) {
    throw new Error("connect: no networkId provided and wallet.getConfiguration().networkId is missing");
  }

  const shielded = await wallet.getShieldedAddresses();
  const unshieldedRaw = await wallet.getUnshieldedAddress();
  const unshieldedAddress =
    typeof unshieldedRaw === "string" ? unshieldedRaw : unshieldedRaw?.unshieldedAddress;
  if (!unshieldedAddress) {
    throw new Error("connect: wallet.getUnshieldedAddress() did not return an address");
  }

  const balanceTx = async (txHex) => {
    if (isLocalWallet) {
      return await wallet.balanceUnsealedTransaction(txHex, true);
    }
    const res = await wallet.balanceUnsealedTransaction(txHex, { payFees: true });
    return typeof res === "string" ? res : res?.tx;
  };
  const submitTx = async (txHex) => {
    await wallet.submitTransaction(txHex);
  };

  let resolveZkUrl;
  if (typeof options.zkConfigUrl === "string") {
    const base = options.zkConfigUrl.replace(/\/$/, "");
    resolveZkUrl = () => base;
  } else if (typeof options.zkConfigUrl === "function") {
    resolveZkUrl = (name) => {
      const resolved = options.zkConfigUrl(name);
      return resolved ? String(resolved).replace(/\/$/, "") : undefined;
    };
  }

  let storageGet;
  let storageSet;
  let storagePrefix;
  const ps = options.privateState;
  if (ps === "localStorage" || ps === "sessionStorage") {
    const store = globalThis[ps];
    if (!store) throw new Error(`connect: globalThis.${ps} is not available in this environment`);
    storageGet = (k) => store.getItem(k);
    storageSet = (k, v) => store.setItem(k, v);
  } else if (ps && typeof ps === "object") {
    const store = ps.storage ?? globalThis.localStorage;
    if (!store) throw new Error("connect: privateState.storage is not available");
    storageGet = (k) => store.getItem(k);
    storageSet = (k, v) => store.setItem(k, v);
    if (typeof ps.prefix === "string") storagePrefix = ps.prefix;
  }

  const getUnshieldedBalances =
    typeof wallet.getUnshieldedBalances === "function"
      ? () => wallet.getUnshieldedBalances()
      : undefined;

  return chainOf(
    wasm.connectNetwork({
      networkId,
      indexerUrl,
      proofServerUrl,
      coinPublicKey: shielded?.shieldedCoinPublicKey,
      encryptionPublicKey: shielded?.shieldedEncryptionPublicKey,
      unshieldedAddress,
      accountName: options.accountName ?? "wallet",
      balanceTx,
      submitTx,
      resolveZkUrl,
      getUnshieldedBalances,
      storageGet,
      storageSet,
      storagePrefix,
    }),
  );
}

// Make every indexer subscription stream an async iterable (`for await`).
for (const Stream of [
  wasm.BlockStream,
  wasm.ContractActionStream,
  wasm.DustGenerationsStream,
  wasm.DustLedgerEventStream,
  wasm.DustNullifierStream,
  wasm.ShieldedNullifierStream,
  wasm.ShieldedTxStream,
  wasm.UnshieldedTxStream,
  wasm.ZswapLedgerEventStream,
]) {
  if (Stream && !Stream.prototype[Symbol.asyncIterator]) {
    Stream.prototype[Symbol.asyncIterator] = function () {
      return this;
    };
  }
}

export {
  version,
  // Indexer client and subscription streams.
  IndexerClient,
  BlockStream,
  ContractActionStream,
  DustGenerationsStream,
  DustLedgerEventStream,
  DustNullifierStream,
  ShieldedNullifierStream,
  ShieldedTxStream,
  UnshieldedTxStream,
  ZswapLedgerEventStream,
  openBlockSubscription,
  openContractActionSubscription,
  openDustGenerationsSubscription,
  openDustLedgerEventSubscription,
  openDustNullifierSubscription,
  openShieldedNullifierSubscription,
  openShieldedTxSubscription,
  openUnshieldedTxSubscription,
  openZswapLedgerEventSubscription,
  // Wallet bindings: HD derivation, addresses, keys, sub-wallet state, facade and connector.
  Role,
  UpdateStatus,
  HdWallet,
  HdWallet as HDWallet,
  MidnightBech32m,
  MidnightBech32m as MidnightBech32M,
  ShieldedCoinPublicKey,
  ShieldedEncryptionPublicKey,
  ShieldedEncryptionSecretKey,
  ShieldedAddress,
  UnshieldedAddress,
  DustAddress,
  ZswapSecretKeys,
  DustSecretKey,
  DustPublicKey,
  DustParameters,
  ShieldedState,
  UnshieldedState,
  DustState,
  FacadeState,
  Wallet,
  ConnectedWallet,
  networkIdMainNet,
  networkIdTestNet,
  networkIdDevNet,
  networkIdUndeployed,
  networkIdQaNet,
  networkIdPreview,
  networkIdPreProd,
  networkIdCustom,
  protocolVersionMinSupported,
  protocolVersionMaxSupported,
  syncProgressDefault,
  listNetworkPresets,
  networkPreset,
  networkFaucetUrl,
  networkIsMainnet,
  networkIsFundClass,
  makeTokenType,
  parseAmount,
  normalizeAmount,
  amountFromU128,
  amountFromI128,
  amountTryToU128,
  amountTryToI128,
  amountIsPositive,
  amountIsNegative,
  amountIsZero,
  amountAbs,
  amountCheckedAdd,
  amountCheckedSub,
  amountCheckedMul,
  amountCheckedNeg,
  transactionCostModelZero,
  genesisMintWalletSeedHex,
  primarySegmentId,
  buildTransferRecipe,
  revertTransaction,
  revertFailedSegments,
  signTransferRecipe,
  balanceDustFee,
  serializeFinalizedTransaction,
  fetchChainParameters,
  submitFinalized,
  buildInitSwapRecipe,
  buildRegistrationRecipe,
  buildDeregistrationRecipe,
  foldDustEvents,
  foldShieldedTicks,
  foldUnshieldedTicks,
  finalizeUnprovenTransaction,
  facadeProgressIsConnected,
  facadeProgressIsStrictlyComplete,
  facadeProgressIsCompleteWithin,
  facadeProgressMinAppliedIndex,
  facadeProgressMaxHighestIndex,
} from "./wasm/moonproof_node.js";
