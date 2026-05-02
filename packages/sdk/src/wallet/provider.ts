/**
 * Top-level `connectWallet` factory that auto-selects a transport
 * (in-process / loopback / deep-link) and returns an instance of
 * [`WalletTransport`] the dApp uses to talk to the moonproof wallet.
 *
 * dApp authors call this once and forget about transports:
 *
 * ```ts
 * import { connectWallet } from "@moonproof/sdk";
 *
 * const wallet = await connectWallet({
 *   networkId: "undeployed",
 *   // mobile-only / desktop URL-scheme path:
 *   deepLinkCallback: "https://example-dapp.com/wallet-callback",
 * });
 *
 * const { unshieldedAddress } = await wallet.getUnshieldedAddress();
 * ```
 */

import type { WalletProviderOptions, WalletTransport } from "./types.js";
import { LoopbackTransport } from "./transports/loopback.js";
import { DeepLinkTransport } from "./transports/deep-link.js";

/**
 * Probe the available transports in priority order and return the
 * first one that works:
 *
 * 1. **in-process** — when `@moonproof/native-wallet`'s in-process
 *    session surface lands. v1 stub: skipped.
 * 2. **loopback** — `127.0.0.1:6301/healthz` reachable.
 * 3. **deep-link** — fallback when `deepLinkCallback` is provided.
 *
 * Throws when no transport is reachable so dApps surface a clear
 * "Moonproof Wallet not detected" message and prompt the user to
 * install / launch the wallet.
 */
export async function connectWallet(
  opts: WalletProviderOptions = {},
): Promise<WalletTransport> {
  const force = opts.forceTransport;

  if (force === "in-process") {
    throw new Error(
      "in-process transport requires the moonproof-native-wallet session surface, " +
        "which is not exposed in moonproof v1. Use loopback or deep-link instead.",
    );
  }
  if (force === "loopback") {
    return new LoopbackTransport(opts);
  }
  if (force === "deep-link") {
    return new DeepLinkTransport(opts);
  }

  // Auto: prefer loopback (best UX) then deep-link.
  if (await LoopbackTransport.probe(opts)) {
    return new LoopbackTransport(opts);
  }
  if (opts.deepLinkCallback) {
    return new DeepLinkTransport(opts);
  }
  throw new Error(
    "Moonproof Wallet not detected. Either start the wallet app " +
      "(loopback bridge listens on 127.0.0.1:6301) or pass a " +
      "`deepLinkCallback` URL so dApp calls can hand off via the " +
      "moonproof:// URL scheme.",
  );
}

export { LoopbackTransport, DeepLinkTransport };
