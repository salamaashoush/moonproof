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
import { InProcessTransport } from "./transports/in-process.js";

/**
 * Pick a transport and return it:
 *
 * 1. **in-process** — when `inProcess` names a wallet to run here with
 *    `@moonproof/node-wallet`.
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

  if (force === "in-process" || (force === undefined && opts.inProcess)) {
    if (!opts.inProcess) {
      throw new Error(
        "the in-process transport needs `inProcess`: the network and the seed or " +
          "mnemonic of the wallet to run in this process",
      );
    }
    return InProcessTransport.open(opts.inProcess);
  }
  if (force === "loopback") {
    return new LoopbackTransport(opts);
  }
  if (force === "deep-link") {
    return new DeepLinkTransport(opts);
  }

  if (await LoopbackTransport.probe(opts)) {
    return new LoopbackTransport(opts);
  }
  if (opts.deepLinkCallback) {
    return new DeepLinkTransport(opts);
  }
  throw new Error(
    "Moonproof Wallet not detected. Either start the wallet app " +
      "(loopback bridge listens on 127.0.0.1:6301), pass a " +
      "`deepLinkCallback` URL so dApp calls can hand off via the " +
      "moonproof:// URL scheme, or pass `inProcess` to run the wallet here.",
  );
}

export { LoopbackTransport, DeepLinkTransport, InProcessTransport };
