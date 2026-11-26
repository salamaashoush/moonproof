// Chains to deploy the project's contracts on and call their circuits.
// Both are the same native contract chain behind one interface:
//
//   simulator()          in-process: no proofs, fees or node, and a clock,
//                        balances and state a test can move and roll back;
//   await connect(name)  the configured network `name` (the session's
//                        network when omitted), signing with the unlocked
//                        wallet.
//
//   const chain = simulator();
//   const counter = await chain.deploy("counter");
//   await counter.increment();
//   await counter.ledger.round(); // 1n
//
// Tests receive one as their `chain` fixture; scripts and the console
// call them directly.

(() => {
  const testing = globalThis.__moonproofTesting;

  // NIGHT, the native unshielded token: its type is all zeros.
  const NIGHT = "0".repeat(64);

  // A witness as it is written, `(privateState, ...args) => ({ observed,
  // next })`, from the executor's `(privateState, args)`.
  function spreadWitnesses(witnesses) {
    if (witnesses === undefined || witnesses === null) return undefined;
    const spread = {};
    for (const [name, witness] of Object.entries(witnesses)) {
      if (typeof witness !== "function") {
        throw new TypeError(`witness "${name}" must be a function, got ${typeof witness}`);
      }
      spread[name] = (privateState, args) => witness(privateState, ...args);
    }
    return spread;
  }

  // The positional arguments of a circuit, as the executor takes them:
  // nothing, the one value, or the list.
  function circuitArgs(args) {
    if (args.length === 0) return null;
    if (args.length === 1) return args[0];
    return args;
  }

  function bytesOfHex(hex) {
    const out = new Uint8Array(hex.length / 2);
    for (let i = 0; i < out.length; i++) out[i] = parseInt(hex.slice(i * 2, i * 2 + 2), 16);
    return out;
  }

  // A deployed contract passed where a contract type is taken becomes the
  // `{ bytes }` reference that type is.
  async function asArgument(value) {
    if (value instanceof Contract) return { bytes: bytesOfHex(await value.address()) };
    if (Array.isArray(value)) return Promise.all(value.map(asArgument));
    return value;
  }

  // Where a balance is held: an account's user address, or a contract's.
  async function holderOf(who) {
    if (who instanceof Contract) return { kind: "contract", address: await who.address() };
    if (who && typeof who.userAddress === "string") return { kind: "user", address: who.userAddress };
    throw new TypeError("a balance belongs to an account or a deployed contract");
  }

  // A deployed contract, calling its circuits as one account. Each
  // circuit is a method answering its value; `tx.<circuit>` answers the
  // call's receipt instead.
  class Contract {
    #chain;
    #id;
    #info;
    #account;

    constructor(chain, id, info, account) {
      this.#chain = chain;
      this.#id = id;
      this.#info = info;
      this.#account = account;
      this.ledger = {};
      for (const field of info.fields) {
        this.ledger[field] = () => chain.read(id, field);
      }
      this.tx = {};
      for (const circuit of info.circuits) {
        this.tx[circuit] = (...args) => this.transact(circuit, ...args);
        if (!(circuit in this)) {
          this[circuit] = (...args) => this.call(circuit, ...args);
        }
      }
    }

    get name() {
      return this.#info.name;
    }

    get account() {
      return this.#account;
    }

    as(account) {
      return new Contract(this.#chain, this.#id, this.#info, account);
    }

    // The call's receipt: `{ result, effects, events, balanceChanges,
    // calls, publicData }`, and on a network `txHash` and `blockHeight`.
    async transact(circuit, ...args) {
      return this.#chain.call(this.#id, circuit, circuitArgs(await asArgument(args)), this.#account.name);
    }

    async call(circuit, ...args) {
      return (await this.transact(circuit, ...args)).result;
    }

    state() {
      return this.#chain.ledger(this.#id);
    }

    privateState() {
      return this.#chain.privateState(this.#id);
    }

    address() {
      return this.#chain.address(this.#id);
    }

    // The `MerkleTreePath` to `leaf` in Merkle-tree field `field`, found
    // by value or at `index`; `undefined` when the tree holds none. A
    // witness proving membership answers it.
    merklePath(field, leaf, index) {
      return this.#chain.merklePath(this.#id, field, leaf, index);
    }

    // The contract's public state as the ledger holds it, serialized:
    // what `toExpose` searches.
    publicState() {
      return this.#chain.publicState(this.#id);
    }

    // The unshielded token this contract mints under `domainSep`.
    mintedToken(domainSep) {
      return this.#chain.mintedToken(this.#id, domainSep);
    }
  }

  class Chain {
    #chain;

    constructor(chain) {
      this.#chain = chain;
    }

    get kind() {
      return this.#chain.kind;
    }

    // An account by name. Where one wallet signs (a network), a name
    // resolves only to that wallet: its own name, or one the project maps
    // to it with `[dev.accounts.<name>] wallet = "<wallet>"`.
    account(name) {
      const signer = this.#chain.signer;
      if (signer === undefined) return testing.account(name);
      if (name === signer.name || testing.accountWallet(name) === signer.name) {
        return { ...signer, name };
      }
      throw new Error(
        `on ${this.kind}, calls are signed by wallet "${signer.name}"; account "${name}" is not mapped to it ` +
          `(set [dev.accounts.${name}] wallet = "${signer.name}" in moonproof.toml)`,
      );
    }

    async deploy(contract, options = {}) {
      const deployer = options.as ?? this.#chain.signer ?? testing.account("alice");
      const info = testing.contract(contract);
      const id = await this.#chain.deploy(
        contract,
        (await asArgument(options.args)) ?? null,
        spreadWitnesses(options.witnesses),
        options.privateState ?? null,
        deployer.name,
      );
      return new Contract(this.#chain, id, info, deployer);
    }

    // Add `amount` of `token` (NIGHT by default) to an account's or a
    // contract's balance.
    async fund(who, amount, token = NIGHT) {
      const holder = await holderOf(who);
      await this.#chain.fund(holder.kind, holder.address, token, amount);
    }

    async balance(who, token = NIGHT) {
      const holder = await holderOf(who);
      return this.#chain.balance(holder.kind, holder.address, token);
    }

    // The unshielded token `contract` mints under `domainSep`.
    mintedToken(contract, domainSep) {
      return contract.mintedToken(domainSep);
    }

    now() {
      return this.#chain.now();
    }

    advance(seconds) {
      return this.#chain.advance(seconds);
    }

    snapshot() {
      return this.#chain.snapshot();
    }

    revert(snapshot) {
      return this.#chain.revert(snapshot);
    }
  }

  globalThis.simulator = () => new Chain(testing.simulator());
  globalThis.connect = async (name, wallet) => new Chain(await testing.connect(name, wallet));
  globalThis.NIGHT = NIGHT;
  globalThis.__moonproofHolderOf = holderOf;
  globalThis.__moonproofContract = Contract;
})();
