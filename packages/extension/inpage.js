/**
 * Moonproof In-Page Provider (`world: "MAIN"`, `run_at: "document_start"`).
 *
 * Injects the standard `@midnight-ntwrk/dapp-connector-api` v4.1 `InitialAPI`
 * on `window.midnight.moonproof` (CAIP-372) and announces itself via
 * `midnight:announceProvider` / `midnight:requestProvider` so EVERY Midnight
 * dApp on the web automatically discovers Moonproof Wallet.
 */

(() => {
  if (globalThis.__MOONPROOF_INPAGE_INSTALLED__) return;
  globalThis.__MOONPROOF_INPAGE_INSTALLED__ = true;

  const CHANNEL_REQ = "MOONPROOF_EXT_REQ_V1";
  const CHANNEL_RES = "MOONPROOF_EXT_RES_V1";
  const REQUEST_EVENT = "midnight:requestProvider";
  const ANNOUNCE_EVENT = "midnight:announceProvider";

  const ICON =
    "data:image/svg+xml;utf8," +
    encodeURIComponent(
      `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64">` +
        `<defs><linearGradient id="g" x1="0%" y1="0%" x2="100%" y2="100%">` +
        `<stop offset="0%" stop-color="#6366f1"/><stop offset="100%" stop-color="#9333ea"/>` +
        `</linearGradient></defs>` +
        `<rect width="64" height="64" rx="16" fill="url(#g)"/>` +
        `<path d="M24 19a15 15 0 1 0 19.5 19.5A12.5 12.5 0 0 1 24 19z" fill="#fff"/>` +
        `<circle cx="43" cy="22" r="3" fill="#c4b5fd"/>` +
        `</svg>`,
    );

  const pending = new Map();
  let seq = 0;

  window.addEventListener("message", (event) => {
    if (event.source !== window || !event.data || event.data.channel !== CHANNEL_RES) return;
    const { id, ok, result, error, code, data } = event.data;
    const slot = pending.get(id);
    if (!slot) return;
    pending.delete(id);
    if (ok) {
      slot.resolve(result);
    } else {
      const err = new Error(error || "Moonproof Wallet request failed");
      if (code !== undefined) err.code = code;
      if (data !== undefined) err.data = data;
      slot.reject(err);
    }
  });

  function rpc(method, params = {}) {
    return new Promise((resolve, reject) => {
      const id = `mp-${Date.now()}-${++seq}`;
      pending.set(id, { resolve, reject });
      window.postMessage({ channel: CHANNEL_REQ, id, method, params }, "*");
    });
  }

  function decodeBigIntMap(raw) {
    const out = {};
    if (!raw || typeof raw !== "object") return out;
    for (const [k, v] of Object.entries(raw)) {
      out[k] = typeof v === "bigint" ? v : BigInt(String(v ?? "0"));
    }
    return out;
  }

  function bytesToBase64(bytes) {
    let bin = "";
    for (let i = 0; i < bytes.length; i++) bin += String.fromCharCode(bytes[i]);
    return btoa(bin);
  }

  function base64ToBytes(b64) {
    const bin = atob(b64);
    const out = new Uint8Array(bin.length);
    for (let i = 0; i < bin.length; i++) out[i] = bin.charCodeAt(i);
    return out;
  }

  function buildConnectedApi(networkId) {
    return Object.freeze({
      getConfiguration: () => rpc("getConfiguration", {}),
      getConnectionStatus: async () => {
        const res = await rpc("getConnectionStatus", {});
        return res?.status ? res : { status: "connected", networkId };
      },
      getShieldedBalances: async () => decodeBigIntMap(await rpc("getShieldedBalances", {})),
      getUnshieldedBalances: async () => decodeBigIntMap(await rpc("getUnshieldedBalances", {})),
      getDustBalance: async () => {
        const r = await rpc("getDustBalance", {});
        return { cap: BigInt(String(r?.cap ?? "0")), balance: BigInt(String(r?.balance ?? "0")) };
      },
      getShieldedAddresses: () => rpc("getShieldedAddresses", {}),
      getUnshieldedAddress: () => rpc("getUnshieldedAddress", {}),
      getDustAddress: () => rpc("getDustAddress", {}),
      getTxHistory: (pageNumber = 0, pageSize = 50) =>
        rpc("getTxHistory", { pageNumber, pageSize }),
      hintUsage: (methodNames) => rpc("hintUsage", { methodNames }).then(() => undefined),
      makeTransfer: (desiredOutputs, options) =>
        rpc("makeTransfer", {
          desiredOutputs: desiredOutputs.map((o) => ({ ...o, value: String(o.value) })),
          options,
        }),
      makeIntent: (desiredInputs, desiredOutputs, options) =>
        rpc("makeIntent", {
          desiredInputs: desiredInputs.map((i) => ({ ...i, value: String(i.value) })),
          desiredOutputs: desiredOutputs.map((o) => ({ ...o, value: String(o.value) })),
          options,
        }),
      balanceUnsealedTransaction: (tx, options) =>
        rpc("balanceUnsealedTransaction", { tx, options: options ?? { payFees: true } }),
      balanceSealedTransaction: (tx, options) =>
        rpc("balanceSealedTransaction", { tx, options: options ?? { payFees: true } }),
      signData: (data, options) => rpc("signData", { data, options }),
      submitTransaction: (tx) => rpc("submitTransaction", { tx }).then(() => undefined),
      getProvingProvider: async (km) => {
        await rpc("getProvingProvider", {});
        return {
          check: async (preimage, keyLocation) => {
            const zkir = km?.getZKIR ? bytesToBase64(await km.getZKIR(keyLocation)) : undefined;
            const res = await rpc("provingProviderCheck", {
              preimage: bytesToBase64(preimage),
              keyLocation,
              zkir,
            });
            return Array.isArray(res) ? res.map((v) => (v == null ? undefined : BigInt(v))) : [];
          },
          prove: async (preimage, keyLocation, overwriteBindingInput) => {
            const [zkir, proverKey, verifierKey] = await Promise.all([
              km?.getZKIR ? km.getZKIR(keyLocation).then(bytesToBase64).catch(() => undefined) : undefined,
              km?.getProverKey ? km.getProverKey(keyLocation).then(bytesToBase64).catch(() => undefined) : undefined,
              km?.getVerifierKey ? km.getVerifierKey(keyLocation).then(bytesToBase64).catch(() => undefined) : undefined,
            ]);
            const res = await rpc("provingProviderProve", {
              preimage: bytesToBase64(preimage),
              keyLocation,
              zkir,
              proverKey,
              verifierKey,
              ...(overwriteBindingInput !== undefined
                ? { overwriteBindingInput: overwriteBindingInput.toString() }
                : {}),
            });
            return base64ToBytes(res?.proof || "");
          },
        };
      },
    });
  }

  const initialApi = Object.freeze({
    rdns: "com.moonproof.wallet",
    name: "Moonproof Wallet",
    icon: ICON,
    apiVersion: "4.1.0",
    async connect(networkId = "undeployed") {
      await rpc("connect", { networkId });
      return buildConnectedApi(networkId);
    },
  });

  // CAIP-372 injection on window.midnight.moonproof
  globalThis.midnight = globalThis.midnight || {};
  globalThis.midnight.moonproof = initialApi;

  const announce = () => {
    window.dispatchEvent(
      new CustomEvent(ANNOUNCE_EVENT, {
        detail: Object.freeze({ key: "moonproof", provider: initialApi }),
      }),
    );
  };

  window.addEventListener(REQUEST_EVENT, announce);
  announce();
})();
