import { simulator } from "moonproof";

const chain = simulator();
const counter = await chain.deploy("counter");
await counter.increment();
await counter.as(chain.account("bob")).increment();
console.log(`round after two increments: ${await counter.ledger.round()}`);
