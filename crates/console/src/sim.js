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

  // A deployed contract, calling its circuits as one account through its
  // chain's backend.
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
      for (const circuit of info.circuits) {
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

    call(circuit, ...args) {
      return this.#backend.call(this.#id, circuit, args, this.#account);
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

    async deploy(contract, options = {}) {
      const deployer = options.as ?? testing.account("alice");
      const info = testing.contract(contract);
      const id = await this.#chain.deploy(
        contract,
        options.args ?? null,
        spreadWitnesses(options.witnesses),
        options.privateState ?? null,
        deployer.name,
      );
      const chain = this.#chain;
      const backend = {
        call: (id, circuit, args, account) => chain.call(id, circuit, circuitArgs(args), account.name),
        read: (id, field) => chain.read(id, field),
        ledger: (id) => chain.ledger(id),
        privateState: (id) => chain.privateState(id),
        address: (id) => chain.address(id),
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
      const deployed = await globalThis.deploy(globalThis.load(info.dir), options.args, {
        witnesses: spreadWitnesses(options.witnesses),
        initialState: options.privateState,
      });
      const backend = {
        call: async (handle, circuit, args, account) => {
          this.#check(account);
          return (await handle[circuit](...args)).result;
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

  globalThis.connect = async (name) => {
    if (name !== undefined) globalThis.network.use(name);
    const current = globalThis.network.current();
    return new NetworkChain(current.name, await globalThis.wallet.account());
  };
})();
