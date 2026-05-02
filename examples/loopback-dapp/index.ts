/**
 * Path B — dApp talks to the running Moonproof Wallet over the
 * loopback HTTP transport.
 *
 * Prerequisites:
 *   1. Run the wallet app (`scripts/wallet-dev.sh`).
 *   2. Unlock a wallet — the dApp bridge mounts on the active session.
 *   3. The wallet pops an approval modal for each privileged call;
 *      tap Approve to continue.
 *
 * Run:
 *   cd examples/loopback-dapp
 *   bun install
 *   bun run start
 *
 * The script exits non-zero on any user reject / wallet error.
 */

import { connectWallet } from "@moonproof/sdk";

async function main() {
  console.log("== Path B: loopback dApp ==");
  console.log("Detecting wallet on 127.0.0.1:6301 …");

  const wallet = await connectWallet({
    origin: "https://example.dapp.localhost",
    networkId: "undeployed",
    forceTransport: "loopback",
  });
  console.log(`Connected via transport: ${wallet.name}`);

  // 1. Sanity reads. First call pops the connect dialog; subsequent
  //    reads land instantly because the origin is now allow-listed.
  const status = await wallet.getConnectionStatus();
  console.log("connection status:", status);

  const cfg = await wallet.getConfiguration();
  console.log("configuration:");
  console.log(`  networkId:         ${cfg.networkId}`);
  console.log(`  indexerUri:        ${cfg.indexerUri}`);
  console.log(`  indexerWsUri:      ${cfg.indexerWsUri}`);
  console.log(`  substrateNodeUri:  ${cfg.substrateNodeUri}`);

  // 2. Addresses. Read-only first-use prompt fires the first time.
  const addr = await wallet.getUnshieldedAddress();
  console.log(`unshielded address: ${addr.unshieldedAddress}`);

  const balances = await wallet.getUnshieldedBalances();
  console.log("unshielded balances (atomic):");
  for (const [token, amount] of Object.entries(balances)) {
    console.log(`  ${token.slice(0, 8)}…  ${amount}`);
  }

  // 3. Sign arbitrary data — privileged, pops approval modal.
  const sig = await wallet.signData("hello from the dApp", {
    encoding: "text",
    keyType: "unshielded",
  });
  console.log("signData:");
  console.log(`  data:         ${sig.data}`);
  console.log(`  signature:    ${sig.signature.slice(0, 32)}…`);
  console.log(`  verifyingKey: ${sig.verifyingKey}`);

  // 4. (Optional) makeTransfer + submitTransaction. Skipped here
  //    because it'd commit funds — set `MOONPROOF_DEMO_RECIPIENT`
  //    to enable.
  const recipient = process.env.MOONPROOF_DEMO_RECIPIENT;
  if (recipient) {
    console.log();
    console.log(`Building 1 NIGHT transfer to ${recipient} …`);
    const built = await wallet.makeTransfer([
      {
        kind: "unshielded",
        type:
          "0000000000000000000000000000000000000000000000000000000000000000",
        value: 1_000_000n, // 1 NIGHT (6 decimals)
        recipient,
      },
    ]);
    console.log(`built tx (hex, head): ${built.tx.slice(0, 64)}…`);
    console.log("Submitting …");
    await wallet.submitTransaction(built.tx);
    console.log("submitted.");
  } else {
    console.log();
    console.log(
      "Set MOONPROOF_DEMO_RECIPIENT to a bech32 address to exercise " +
        "makeTransfer + submitTransaction.",
    );
  }

  await wallet.close();
}

main().catch((err) => {
  console.error("dApp run failed:", err);
  process.exit(1);
});
