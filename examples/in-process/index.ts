/**
 * Path A — in-process dApp on @moonproof/sdk.
 *
 * dApp embeds the wallet primitives directly. No external wallet
 * process. Shows the full path: derive → addresses → signData →
 * local prove via @moonproof/sdk.
 *
 * Run:
 *   cd examples/in-process
 *   bun install
 *   bun run start
 *
 * For a custom 32-byte hex seed:
 *   MOONPROOF_SEED=<hex> bun run start
 */

import { FundedTestWallet, NetworkId } from "@moonproof/native-wallet";
import { localProvingProvider, MoonproofProver } from "@moonproof/sdk";

async function main() {
  console.log("== Path A: in-process dApp ==");
  console.log();

  // 1. Build a wallet. Either from a custom 32-byte hex seed, or
  //    fall back to the network's genesis test wallet for demos.
  const seedHex = process.env.MOONPROOF_SEED;
  const wallet = seedHex
    ? FundedTestWallet.fromHexSeed(seedHex, "undeployed" as NetworkId)
    : FundedTestWallet.genesis("undeployed" as NetworkId);
  console.log(`unshielded address: ${wallet.bech32Address()}`);
  console.log(`network:            ${wallet.network()}`);

  // 2. Sign arbitrary data — mirrors @midnight-ntwrk/dapp-connector-api
  //    signData. dApps that embed pass the result downstream as
  //    proof of authorship for their own protocol.
  const signed = wallet.signData("hello midnight", "text");
  console.log();
  console.log("signData:");
  console.log(`  data:         ${signed.data}`);
  console.log(`  signature:    ${signed.signature}`);
  console.log(`  verifyingKey: ${signed.verifyingKey}`);

  // 3. Local proving. The dApp constructs a tagged-binary
  //    `(ProofPreimageVersioned, Option<ProvingKeyMaterial>, Option<Fr>)`
  //    payload using its own ZKIR + key material; here we just
  //    demonstrate that the prover initializes and exposes the
  //    expected surface. A working `prove` call needs a real
  //    preimage from a Compact-compiled contract — out of scope
  //    for a primitive demo.
  const prover = new MoonproofProver();
  void prover;
  console.log();
  console.log("local prover initialized. SRS cache ready.");
  console.log(
    "(See examples/loopback-dapp for an end-to-end prove flow against the wallet app.)",
  );

  // Keep the import referenced so bundlers don't drop it.
  const _provider = await localProvingProvider();
  void _provider;
}

main().catch((e) => {
  console.error(e);
  process.exit(1);
});
