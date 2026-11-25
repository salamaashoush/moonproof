// `simulator()`: an in-process chain to deploy the project's contracts on
// and call their circuits, without proofs, fees or a node. Tests receive
// one as their `chain` fixture; scripts and the console call it directly.
//
//   const chain = simulator();
//   const counter = await chain.deploy("counter");
//   await counter.increment();
//   await counter.ledger.round(); // 1n

(() => {
  const testing = globalThis.__moonproofTesting;

  // The positional arguments of a circuit, as the executor takes them:
  // nothing, the one value, or the list.
  function circuitArgs(args) {
    if (args.length === 0) return null;
    if (args.length === 1) return args[0];
    return args;
  }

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
      return new Contract(this.#chain, this.#id, this.#info, account);
    }

    call(circuit, ...args) {
      return this.#chain.call(this.#id, circuit, circuitArgs(args), this.#account.name);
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
      return new Contract(this.#chain, id, info, deployer);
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

  globalThis.simulator = () => new Simulator(testing.simulator());
})();
