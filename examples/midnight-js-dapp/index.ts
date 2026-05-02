/**
 * midnight-js dApp — uses the `@moonproof/midnight-js-provider`
 * shim to talk to Moonproof Wallet via the standard
 * `@midnight-ntwrk/dapp-connector-api` `WalletConnectedAPI` shape.
 *
 * The dApp code reads as if it were calling `window.midnight['lace-mn']`
 * — same method names, same return types. Behind the scenes the
 * shim routes through `@moonproof/sdk`'s `connectWallet` and the
 * loopback bridge.
 *
 * Prerequisites: same as `examples/loopback-dapp` — wallet app
 * running, a wallet unlocked.
 *
 * Run:
 *   cd examples/midnight-js-dapp
 *   bun install
 *   bun run start
 */

import { moonproofMidnightProvider } from "@moonproof/midnight-js-provider";

async function main() {
  console.log("== midnight-js compat dApp ==");

  // 1. The shim returns an `InitialAPI`-shaped object — same as
  //    `window.midnight['<wallet-id>']` would expose.
  const initial = await moonproofMidnightProvider({
    origin: "https://example.midnightdapp.localhost",
    forceTransport: "loopback",
  });

  console.log(`wallet rdns: ${initial.rdns}`);
  console.log(`wallet name: ${initial.name}`);
  console.log(`apiVersion:  ${initial.apiVersion}`);

  // 2. `connect(networkId)` returns the `ConnectedAPI`. From this
  //    point the dApp is talking to the standard
  //    @midnight-ntwrk/dapp-connector-api surface.
  const api = await initial.connect("undeployed");

  const status = await api.getConnectionStatus();
  console.log("status:", status);

  const cfg = await api.getConfiguration();
  console.log("network:", cfg.networkId);

  const { unshieldedAddress } = await api.getUnshieldedAddress();
  console.log("unshielded address:", unshieldedAddress);

  const balances = await api.getUnshieldedBalances();
  console.log("unshielded balances (atomic):");
  for (const [token, amount] of Object.entries(balances)) {
    console.log(`  ${token.slice(0, 8)}…  ${amount}`);
  }

  // 3. signData — same Signature shape midnight-js consumers expect.
  const sig = await api.signData("hello midnight-js", {
    encoding: "text",
    keyType: "unshielded",
  });
  console.log("signature:", sig.signature.slice(0, 32), "…");

  // 4. tx history — empty list when no recent txs (or when the
  //    wallet hasn't surfaced history through the bridge yet).
  const history = await api.getTxHistory(0, 20);
  console.log(`tx history rows on page 0: ${history.length}`);
}

main().catch((e) => {
  console.error("midnight-js example failed:", e);
  process.exit(1);
});
