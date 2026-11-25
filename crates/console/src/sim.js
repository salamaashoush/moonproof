// Chains to deploy the project's contracts on and call their circuits,
// behind one interface:
//
//   simulator()          in-process: no proofs, fees or node, and a clock
//                        and state that can be moved and rolled back;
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

  // NIGHT, the native unshielded token: its type is all zeros.
  const NIGHT = "0".repeat(64);

  // Where a balance is held: an account's user address, or a contract's.
  async function holderOf(who) {
    if (who instanceof Contract) return { kind: "contract", address: await who.address() };
    if (who && typeof who.userAddress === "string") return { kind: "user", address: who.userAddress };
    throw new TypeError("a balance belongs to an account or a deployed contract");
  }

  // A deployed contract, calling its circuits as one account through its
  // chain's backend. Each circuit is a method answering its value;
  // `tx.<circuit>` answers the call's receipt instead.
  class Contract {
    #backend;
    #id;
    #info;
    #account;

    constructor(backend, id, info, account) {
      this.#backend = backend;
      this.#id = id;
      this.#info = info;
      this.#account = account;
      this.ledger = {};
      for (const field of info.fields) {
        this.ledger[field] = () => backend.read(id, field);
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
      return new Contract(this.#backend, this.#id, this.#info, account);
    }

    // The call's receipt: `{ result, effects, events, balanceChanges }`
    // on the simulator, `{ result, txHash, blockHeight }` on a network.
    transact(circuit, ...args) {
      return this.#backend.call(this.#id, circuit, args, this.#account);
    }

    async call(circuit, ...args) {
      return (await this.transact(circuit, ...args)).result;
    }

    state() {
      return this.#backend.ledger(this.#id, this.#info);
    }

    privateState() {
      return this.#backend.privateState(this.#id);
    }

    address() {
      return this.#backend.address(this.#id);
    }

    // The `MerkleTreePath` to `leaf` in Merkle-tree field `field`, found
    // by value or at `index`; `undefined` when the tree holds none. A
    // witness proving membership answers it.
    merklePath(field, leaf, index) {
      if (!this.#backend.merklePath) {
        return Promise.reject(new Error("merklePath() is only available on the simulator"));
      }
      return this.#backend.merklePath(this.#id, field, leaf, index);
    }

    // The contract's public state as the ledger holds it, serialized:
    // what `toExpose` searches.
    publicState() {
      if (!this.#backend.publicState) {
        return Promise.reject(new Error("publicState() is only available on the simulator"));
      }
      return this.#backend.publicState(this.#id);
    }

    mintedToken(domainSep) {
      if (!this.#backend.mintedToken) {
        return Promise.reject(new Error("mintedToken() is only available on the simulator"));
      }
      return this.#backend.mintedToken(this.#id, domainSep);
    }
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

  // The positional arguments of a circuit, as the in-process executor
  // takes them: nothing, the one value, or the list.
  function circuitArgs(args) {
    if (args.length === 0) return null;
    if (args.length === 1) return args[0];
    return args;
  }

  class Simulator {
    #chain;

    constructor(chain) {
      this.#chain = chain;
    }

    get kind() {
      return "simulator";
    }

    account(name) {
      return testing.account(name);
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

    async deploy(contract, options = {}) {
      const deployer = options.as ?? testing.account("alice");
      const info = testing.contract(contract);
      const id = await this.#chain.deploy(
        contract,
        (await asArgument(options.args)) ?? null,
        spreadWitnesses(options.witnesses),
        options.privateState ?? null,
        deployer.name,
      );
      const chain = this.#chain;
      const backend = {
        call: async (id, circuit, args, account) =>
          chain.call(id, circuit, circuitArgs(await asArgument(args)), account.name),
        read: (id, field) => chain.read(id, field),
        ledger: (id) => chain.ledger(id),
        privateState: (id) => chain.privateState(id),
        address: (id) => chain.address(id),
        mintedToken: (id, domainSep) => chain.mintedToken(id, domainSep),
        merklePath: (id, field, leaf, index) => chain.merklePath(id, field, leaf, index),
        publicState: (id) => chain.publicState(id),
      };
      return new Contract(backend, id, info, deployer);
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

  class NetworkChain {
    #name;
    #signer;

    constructor(name, signer) {
      this.#name = name;
      this.#signer = signer;
    }

    get kind() {
      return this.#name;
    }

    // On a network every call is signed by the unlocked wallet, so an
    // account is that wallet under any name the project maps to it with
    // `[dev.accounts.<name>] wallet = "<wallet>"`.
    account(name) {
      if (name === this.#signer.name || testing.accountWallet(name) === this.#signer.name) {
        return { ...this.#signer, name };
      }
      throw new Error(
        `on ${this.#name}, calls are signed by wallet "${this.#signer.name}"; account "${name}" is not mapped to it ` +
          `(set [dev.accounts.${name}] wallet = "${this.#signer.name}" in moonproof.toml)`,
      );
    }

    #check(account) {
      if (account.coinPublicKey !== this.#signer.coinPublicKey) {
        throw new Error(
          `on ${this.#name}, only wallet "${this.#signer.name}" can sign; account "${account.name}" has other keys`,
        );
      }
    }

    async deploy(contract, options = {}) {
      const deployer = options.as ?? this.#signer;
      this.#check(deployer);
      const info = testing.contract(contract);
      const deployed = await globalThis.deploy(globalThis.load(info.dir), await asArgument(options.args), {
        witnesses: spreadWitnesses(options.witnesses),
        initialState: options.privateState,
      });
      const backend = {
        call: async (handle, circuit, args, account) => {
          this.#check(account);
          const { result, txHash, blockHeight } = await handle[circuit](...(await asArgument(args)));
          return { result, txHash, blockHeight };
        },
        read: (handle, field) => handle.ledger[field](),
        ledger: async (handle, about) => {
          const values = await Promise.all(about.fields.map((field) => handle.ledger[field]()));
          return Object.fromEntries(about.fields.map((field, i) => [field, values[i]]));
        },
        privateState: async (handle) => handle.privateState(),
        // The simulator's form: bare hex, as midnight-js writes addresses.
        address: async (handle) => handle.address.replace(/^0x/, ""),
      };
      return new Contract(backend, deployed, info, deployer);
    }

    #unsupported(what) {
      return Promise.reject(new Error(`${what} is only available on the simulator; this chain is ${this.#name}`));
    }

    fund() {
      return this.#unsupported("chain.fund()");
    }

    balance() {
      return this.#unsupported("chain.balance()");
    }

    now() {
      return this.#unsupported("chain.now()");
    }

    advance() {
      return this.#unsupported("chain.advance()");
    }

    snapshot() {
      return this.#unsupported("chain.snapshot()");
    }

    revert() {
      return this.#unsupported("chain.revert()");
    }
  }

  globalThis.simulator = () => new Simulator(testing.simulator());
  globalThis.NIGHT = NIGHT;
  globalThis.__moonproofHolderOf = holderOf;
  globalThis.__moonproofContract = Contract;

  globalThis.connect = async (name) => {
    if (name !== undefined) globalThis.network.use(name);
    const current = globalThis.network.current();
    return new NetworkChain(current.name, await globalThis.wallet.account());
  };
})();
