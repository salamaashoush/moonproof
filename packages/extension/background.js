/**
 * Moonproof MV3 Background Service Worker.
 *
 * Zero private keys in the browser. Relays CAIP-372 `window.midnight.moonproof`
 * RPC calls to Moonproof Desktop (`http://127.0.0.1:6301`), stamping each
 * request with the browser-verified `X-Moonproof-Origin` header.
 */

const BRIDGE_URL = "http://127.0.0.1:6301";
const POPUP_ORIGIN = "moonproof-extension://wallet-popup";

let rpcCounter = 0;

async function fetchHealth() {
  const ac = new AbortController();
  const timer = setTimeout(() => ac.abort(), 1200);
  try {
    const res = await fetch(`${BRIDGE_URL}/healthz`, { signal: ac.signal });
    if (!res.ok) return { running: false, locked: true, networkId: null };
    const body = await res.json().catch(() => ({}));
    return {
      running: true,
      locked: body.locked === true,
      networkId: typeof body.networkId === "string" ? body.networkId : null,
      version: typeof body.version === "string" ? body.version : "0.1.0",
    };
  } catch {
    return { running: false, locked: true, networkId: null };
  } finally {
    clearTimeout(timer);
  }
}

async function callBridgeRpc(origin, method, params = {}) {
  const id = `ext-${Date.now()}-${++rpcCounter}`;
  const res = await fetch(`${BRIDGE_URL}/rpc`, {
    method: "POST",
    headers: {
      "Content-Type": "application/json",
      "X-Moonproof-Origin": origin,
    },
    body: JSON.stringify({ id, method, params, origin }),
  });
  const payload = await res.json().catch(() => null);
  if (!res.ok) {
    throw new Error(payload?.error?.message || `Moonproof bridge HTTP ${res.status}`);
  }
  if (payload?.error) {
    const err = new Error(payload.error.message || "Moonproof RPC error");
    err.code = payload.error.code;
    err.data = payload.error.data;
    throw err;
  }
  return payload?.result;
}

async function updateBadge() {
  const health = await fetchHealth();
  if (!chrome?.action) return health;
  if (!health.running) {
    await chrome.action.setBadgeText({ text: "" }).catch(() => {});
  } else if (health.locked) {
    await chrome.action.setBadgeBackgroundColor({ color: "#f59e0b" }).catch(() => {});
    await chrome.action.setBadgeText({ text: "LOCK" }).catch(() => {});
  } else {
    await chrome.action.setBadgeBackgroundColor({ color: "#22c55e" }).catch(() => {});
    await chrome.action.setBadgeText({ text: "ON" }).catch(() => {});
  }
  return health;
}

async function fetchPopupSummary(interactive = false) {
  const health = await fetchHealth();
  if (!health.running) return { state: "offline", health };
  if (health.locked) return { state: "locked", health };

  try {
    if (interactive) {
      await callBridgeRpc(POPUP_ORIGIN, "connect", {
        networkId: health.networkId || "undeployed",
      });
      await callBridgeRpc(POPUP_ORIGIN, "hintUsage", {
        methodNames: [
          "getUnshieldedAddress",
          "getShieldedAddresses",
          "getDustAddress",
          "getUnshieldedBalances",
          "getDustBalance",
        ],
      }).catch(() => {});
    }

    const [unshieldedAddr, shieldedAddrs, dustAddr, unshieldedBals, dustBal] = await Promise.all([
      callBridgeRpc(POPUP_ORIGIN, "getUnshieldedAddress", {}),
      callBridgeRpc(POPUP_ORIGIN, "getShieldedAddresses", {}),
      callBridgeRpc(POPUP_ORIGIN, "getDustAddress", {}),
      callBridgeRpc(POPUP_ORIGIN, "getUnshieldedBalances", {}).catch(() => ({})),
      callBridgeRpc(POPUP_ORIGIN, "getDustBalance", {}).catch(() => ({ balance: "0", cap: "0" })),
    ]);

    return {
      state: "ready",
      health,
      addresses: {
        unshieldedAddress: unshieldedAddr?.unshieldedAddress || "",
        shieldedAddress: shieldedAddrs?.shieldedAddress || "",
        dustAddress: dustAddr?.dustAddress || "",
      },
      balances: {
        unshielded: unshieldedBals || {},
        dust: dustBal || { balance: "0", cap: "0" },
      },
    };
  } catch (err) {
    return {
      state: "needs-approval",
      health,
      error: err instanceof Error ? err.message : String(err),
    };
  }
}

if (typeof chrome !== "undefined" && chrome.runtime?.onMessage) {
  chrome.runtime.onMessage.addListener((message, sender, sendResponse) => {
    if (!message || typeof message !== "object") return false;

    if (message.type === "MOONPROOF_HEALTH") {
      void updateBadge().then((health) => sendResponse({ ok: true, result: health }));
      return true;
    }

    if (message.type === "MOONPROOF_POPUP_SUMMARY") {
      void fetchPopupSummary(Boolean(message.interactive)).then(
        (result) => sendResponse({ ok: true, result }),
        (err) => sendResponse({ ok: false, error: err instanceof Error ? err.message : String(err) }),
      );
      return true;
    }

    if (message.type === "MOONPROOF_RPC") {
      const origin = sender?.origin || (sender?.url ? new URL(sender.url).origin : null);
      if (!origin || origin === "null") {
        sendResponse({ ok: false, error: "Untrusted page origin" });
        return false;
      }
      void callBridgeRpc(origin, message.method, message.params || {}).then(
        (result) => sendResponse({ ok: true, result }),
        (err) =>
          sendResponse({
            ok: false,
            error: err instanceof Error ? err.message : String(err),
            code: err?.code,
            data: err?.data,
          }),
      );
      return true;
    }

    return false;
  });

  void updateBadge();
  setInterval(() => void updateBadge(), 15_000);
}
