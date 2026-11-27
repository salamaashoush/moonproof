import type { BrowserWalletConnector } from "@moonproof/node";

interface WindowMidnightInitial {
  name?: string;
  connect(networkId: string): Promise<BrowserWalletConnector>;
}

declare global {
  interface Window {
    midnight?: Record<string, WindowMidnightInitial | undefined>;
  }
}

const LOOPBACK_URL = "http://127.0.0.1:6301";
const ORIGIN_HEADER = "X-Moonproof-Origin";

/**
 * Connect to a Midnight dApp wallet from the browser:
 * 1. Injected `window.midnight["moonproof"]` (or any other provider on `window.midnight`).
 * 2. Fallback to the running Moonproof Wallet desktop app's loopback bridge (`127.0.0.1:6301`).
 */
export async function connectBrowserWallet(
  networkId = "undeployed",
): Promise<{ label: string; connector: BrowserWalletConnector }> {
  const injected = window.midnight;
  if (injected) {
    const provider = injected["moonproof"] ?? Object.values(injected).find(Boolean);
    if (provider) {
      const connector = await provider.connect(networkId);
      return { label: provider.name ?? "Injected Wallet", connector };
    }
  }

  const healthy = await probeLoopback();
  if (!healthy) {
    throw new Error(
      "No injected window.midnight wallet found and Moonproof Wallet loopback (http://127.0.0.1:6301) is unreachable.",
    );
  }

  const connector = createLoopbackConnector(LOOPBACK_URL, window.location.origin);
  await callLoopback(LOOPBACK_URL, window.location.origin, "connect", { networkId });
  return { label: "Moonproof Wallet (loopback)", connector };
}

async function probeLoopback(): Promise<boolean> {
  const ac = new AbortController();
  const timer = setTimeout(() => ac.abort(), 1000);
  try {
    const res = await fetch(`${LOOPBACK_URL}/healthz`, { signal: ac.signal });
    return res.ok;
  } catch {
    return false;
  } finally {
    clearTimeout(timer);
  }
}

let rpcSeq = 0;

async function callLoopback<T>(
  baseUrl: string,
  origin: string,
  method: string,
  params: Record<string, unknown>,
): Promise<T> {
  rpcSeq += 1;
  const res = await fetch(`${baseUrl}/rpc`, {
    method: "POST",
    headers: {
      "Content-Type": "application/json",
      [ORIGIN_HEADER]: origin,
    },
    body: JSON.stringify({
      id: `bboard-${Date.now()}-${rpcSeq}`,
      method,
      params,
    }),
  });
  const reply = (await res.json()) as { result?: T; error?: { code: number; message: string } };
  if (reply.error) {
    throw new Error(`${method}: ${reply.error.message} (code ${reply.error.code})`);
  }
  return reply.result as T;
}

function createLoopbackConnector(baseUrl: string, origin: string): BrowserWalletConnector {
  return {
    getConfiguration: () => callLoopback(baseUrl, origin, "getConfiguration", {}),
    getShieldedAddresses: () => callLoopback(baseUrl, origin, "getShieldedAddresses", {}),
    getUnshieldedAddress: () => callLoopback(baseUrl, origin, "getUnshieldedAddress", {}),
    getUnshieldedBalances: () => callLoopback(baseUrl, origin, "getUnshieldedBalances", {}),
    balanceUnsealedTransaction: (tx, options) =>
      callLoopback(baseUrl, origin, "balanceUnsealedTransaction", {
        tx,
        options: typeof options === "boolean" ? { payFees: options } : (options ?? { payFees: true }),
      }),
    submitTransaction: async (tx) => {
      await callLoopback(baseUrl, origin, "submitTransaction", { tx });
    },
  };
}
