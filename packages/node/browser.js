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
  const contentType = response.headers.get("content-type") ?? "";
  if (contentType.includes("text/html")) {
    throw new Error(`fetching ${url}: received HTML instead of binary artifact (SPA fallback)`);
  }
  return new Uint8Array(await response.arrayBuffer());
}

/**
 * Load the compiled contract served at `url`: the directory
 * `moonproof build` writes, holding `runtime-ir.cbor` (or
 * `compiler/runtime-ir.cbor`) and `keys/<circuit>.verifier`.
 */
export async function load(url, name) {
  const base = new URL(url.endsWith("/") ? url : `${url}/`, globalThis.location?.href);
  name ??= base.pathname.split("/").filter(Boolean).pop();
  const ir = await fetched(new URL("runtime-ir.cbor", base)).catch(() =>
    fetched(new URL("compiler/runtime-ir.cbor", base)),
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

export const version = wasm.version;

// Indexer client and subscription streams.
export const IndexerClient = wasm.IndexerClient;
export const BlockStream = wasm.BlockStream;
export const ContractActionStream = wasm.ContractActionStream;
export const DustGenerationsStream = wasm.DustGenerationsStream;
export const DustLedgerEventStream = wasm.DustLedgerEventStream;
export const DustNullifierStream = wasm.DustNullifierStream;
export const ShieldedNullifierStream = wasm.ShieldedNullifierStream;
export const ShieldedTxStream = wasm.ShieldedTxStream;
export const UnshieldedTxStream = wasm.UnshieldedTxStream;
export const ZswapLedgerEventStream = wasm.ZswapLedgerEventStream;
export const openBlockSubscription = wasm.openBlockSubscription;
export const openContractActionSubscription = wasm.openContractActionSubscription;
export const openDustGenerationsSubscription = wasm.openDustGenerationsSubscription;
export const openDustLedgerEventSubscription = wasm.openDustLedgerEventSubscription;
export const openDustNullifierSubscription = wasm.openDustNullifierSubscription;
export const openShieldedNullifierSubscription = wasm.openShieldedNullifierSubscription;
export const openShieldedTxSubscription = wasm.openShieldedTxSubscription;
export const openUnshieldedTxSubscription = wasm.openUnshieldedTxSubscription;
export const openZswapLedgerEventSubscription = wasm.openZswapLedgerEventSubscription;

// Wallet bindings: HD derivation, addresses, keys, sub-wallet state, facade and connector.
export const Role = wasm.Role;
export const UpdateStatus = wasm.UpdateStatus;
export const HdWallet = wasm.HdWallet;
export const HDWallet = wasm.HdWallet;
export const MidnightBech32m = wasm.MidnightBech32m;
export const MidnightBech32M = wasm.MidnightBech32m;
export const ShieldedCoinPublicKey = wasm.ShieldedCoinPublicKey;
export const ShieldedEncryptionPublicKey = wasm.ShieldedEncryptionPublicKey;
export const ShieldedEncryptionSecretKey = wasm.ShieldedEncryptionSecretKey;
export const ShieldedAddress = wasm.ShieldedAddress;
export const UnshieldedAddress = wasm.UnshieldedAddress;
export const DustAddress = wasm.DustAddress;
export const ZswapSecretKeys = wasm.ZswapSecretKeys;
export const DustSecretKey = wasm.DustSecretKey;
export const DustPublicKey = wasm.DustPublicKey;
export const DustParameters = wasm.DustParameters;
export const ShieldedState = wasm.ShieldedState;
export const UnshieldedState = wasm.UnshieldedState;
export const DustState = wasm.DustState;
export const FacadeState = wasm.FacadeState;
export const Wallet = wasm.Wallet;
export const ConnectedWallet = wasm.ConnectedWallet;

export const networkIdMainNet = wasm.networkIdMainNet;
export const networkIdTestNet = wasm.networkIdTestNet;
export const networkIdDevNet = wasm.networkIdDevNet;
export const networkIdUndeployed = wasm.networkIdUndeployed;
export const networkIdQaNet = wasm.networkIdQaNet;
export const networkIdPreview = wasm.networkIdPreview;
export const networkIdPreProd = wasm.networkIdPreProd;
export const networkIdCustom = wasm.networkIdCustom;
export const protocolVersionMinSupported = wasm.protocolVersionMinSupported;
export const protocolVersionMaxSupported = wasm.protocolVersionMaxSupported;
export const syncProgressDefault = wasm.syncProgressDefault;
export const listNetworkPresets = wasm.listNetworkPresets;
export const networkPreset = wasm.networkPreset;
export const networkFaucetUrl = wasm.networkFaucetUrl;
export const networkIsMainnet = wasm.networkIsMainnet;
export const networkIsFundClass = wasm.networkIsFundClass;
export const makeTokenType = wasm.makeTokenType;
export const parseAmount = wasm.parseAmount;
export const normalizeAmount = wasm.normalizeAmount;
export const amountFromU128 = wasm.amountFromU128;
export const amountFromI128 = wasm.amountFromI128;
export const amountTryToU128 = wasm.amountTryToU128;
export const amountTryToI128 = wasm.amountTryToI128;
export const amountIsPositive = wasm.amountIsPositive;
export const amountIsNegative = wasm.amountIsNegative;
export const amountIsZero = wasm.amountIsZero;
export const amountAbs = wasm.amountAbs;
export const amountCheckedAdd = wasm.amountCheckedAdd;
export const amountCheckedSub = wasm.amountCheckedSub;
export const amountCheckedMul = wasm.amountCheckedMul;
export const amountCheckedNeg = wasm.amountCheckedNeg;
export const transactionCostModelZero = wasm.transactionCostModelZero;
export const genesisMintWalletSeedHex = wasm.genesisMintWalletSeedHex;
export const primarySegmentId = wasm.primarySegmentId;
export const buildTransferRecipe = wasm.buildTransferRecipe;
export const revertTransaction = wasm.revertTransaction;
export const revertFailedSegments = wasm.revertFailedSegments;
export const signTransferRecipe = wasm.signTransferRecipe;
export const balanceDustFee = wasm.balanceDustFee;
export const serializeFinalizedTransaction = wasm.serializeFinalizedTransaction;
export const fetchChainParameters = wasm.fetchChainParameters;
export const submitFinalized = wasm.submitFinalized;
export const buildInitSwapRecipe = wasm.buildInitSwapRecipe;
export const buildRegistrationRecipe = wasm.buildRegistrationRecipe;
export const buildDeregistrationRecipe = wasm.buildDeregistrationRecipe;
export const foldDustEvents = wasm.foldDustEvents;
export const foldShieldedTicks = wasm.foldShieldedTicks;
export const foldUnshieldedTicks = wasm.foldUnshieldedTicks;
export const finalizeUnprovenTransaction = wasm.finalizeUnprovenTransaction;
export const facadeProgressIsConnected = wasm.facadeProgressIsConnected;
export const facadeProgressIsStrictlyComplete = wasm.facadeProgressIsStrictlyComplete;
export const facadeProgressIsCompleteWithin = wasm.facadeProgressIsCompleteWithin;
export const facadeProgressMinAppliedIndex = wasm.facadeProgressMinAppliedIndex;
export const facadeProgressMaxHighestIndex = wasm.facadeProgressMaxHighestIndex;
