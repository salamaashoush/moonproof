// End-to-end exercise for the bboard contract through moonproof's
// console. Loads the IR, deploys with the localSecretKey witness,
// posts a message, reads ledger fields, then takes the post down.

console.log("=== bboard e2e ===");
console.log("network:", JSON.stringify(network.current()));
console.log("wallet:", wallet.address());

const ir = await load("contracts/bboard.compact");
console.log("ir loaded:", ir.name, "circuits:", ir.circuits, "witnesses:", ir.witnesses);

// Witness backing — bboard's `localSecretKey()` returns `Bytes<32>`.
// Runtime's `encode_literal` for Bytes<N> wants a hex JSON string,
// so the witness callback returns hex (not Uint8Array).
const SECRET_KEY = "aa".repeat(32);

const witnesses = {
  localSecretKey: (ps, _args) => ({
    observed: ps?.secretKey ?? SECRET_KEY,
    next: ps ?? { secretKey: SECRET_KEY },
  }),
};

console.log("\ndeploying...");
const c = await deploy(ir, null, {
  witnesses,
  initialState: { secretKey: SECRET_KEY },
});
console.log("deployed at", c.address);

console.log("\nledger before post:");
console.log("  state    =", JSON.stringify(await c.ledger.state()));
console.log("  message  =", JSON.stringify(await c.ledger.message()));
console.log("  sequence =", JSON.stringify(await c.ledger.sequence()));
console.log("  owner    =", JSON.stringify(await c.ledger.owner()));

console.log("\ncalling post('hello world')...");
const postResult = await c.post("hello world");
console.log("post tx:", postResult.txHash, "block:", postResult.blockHeight);

console.log("\nledger after post:");
console.log("  state    =", JSON.stringify(await c.ledger.state()));
console.log("  message  =", JSON.stringify(await c.ledger.message()));
console.log("  sequence =", JSON.stringify(await c.ledger.sequence()));
console.log("  owner    =", JSON.stringify(await c.ledger.owner()));

console.log("\ncalling takeDown()...");
const downResult = await c.takeDown();
console.log("takeDown tx:", downResult.txHash, "block:", downResult.blockHeight);

console.log("\nledger after takeDown:");
console.log("  state    =", JSON.stringify(await c.ledger.state()));
console.log("  message  =", JSON.stringify(await c.ledger.message()));
console.log("  sequence =", JSON.stringify(await c.ledger.sequence()));

console.log("\n=== e2e ok ===");
