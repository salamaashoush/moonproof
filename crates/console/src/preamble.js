// The deployed-contract proxy `deploy` / `join` answer.
globalThis.__wrapDeployed = function (meta) {
  const reserved = new Set([
    "id",
    "name",
    "address",
    "circuits",
    "ledger",
    "circuitMaintenanceTx",
    "contractMaintenanceTx",
    "privateState",
    "__handleKind",
  ]);
  const circuitSet = new Set(meta.circuits);
  const ledgerSet = new Set(meta.ledger);

  // Mirror midnight-js's `deployed.circuitMaintenanceTx[circuitId]`
  // surface (packages/contracts/src/tx-interfaces.ts:112-149). One
  // entry per provable circuit, each exposing
  // `removeVerifierKey()` and `insertVerifierKey(newVk)`. The host
  // fns block on the runtime's CircuitMaintenanceTx.
  const circuitMaintenanceTx = new Proxy(
    {},
    {
      get(_t, prop) {
        if (typeof prop === "symbol") return undefined;
        if (!circuitSet.has(prop)) return undefined;
        return {
          removeVerifierKey: () => __circuitMaintenanceRemoveVk(meta.id, prop),
          insertVerifierKey: (vk) =>
            __circuitMaintenanceInsertVk(meta.id, prop, vk),
        };
      },
      ownKeys() {
        return [...meta.circuits];
      },
      getOwnPropertyDescriptor() {
        return { enumerable: true, configurable: true };
      },
    },
  );

  // Mirror midnight-js's `deployed.contractMaintenanceTx` surface
  // (packages/contracts/src/tx-interfaces.ts:184-209) — one method,
  // `replaceAuthority(newAuthority)`, taking a 32-byte signing key.
  const contractMaintenanceTx = {
    replaceAuthority: (newAuthority) =>
      __contractMaintenanceReplaceAuthority(meta.id, newAuthority),
  };

  const ledgerProxy = new Proxy(
    {},
    {
      get(_t, field) {
        if (typeof field === "symbol") return undefined;
        if (ledgerSet.has(field)) {
          return () => __readLedger(meta.id, field);
        }
        return undefined;
      },
      ownKeys() {
        return [...meta.ledger];
      },
      getOwnPropertyDescriptor() {
        return { enumerable: true, configurable: true };
      },
    },
  );

  return new Proxy(meta, {
    get(t, prop) {
      if (typeof prop === "symbol") return t[prop];
      if (prop === "ledger") return ledgerProxy;
      if (prop === "circuitMaintenanceTx") return circuitMaintenanceTx;
      if (prop === "contractMaintenanceTx") return contractMaintenanceTx;
      if (prop === "privateState") return () => __privateState(t.id);
      if (reserved.has(prop)) return t[prop];
      if (circuitSet.has(prop)) {
        return (...args) => __callCircuit(t.id, prop, args);
      }
      return Reflect.get(t, prop);
    },
    has(t, prop) {
      return (
        reserved.has(prop) ||
        circuitSet.has(prop) ||
        prop === "ledger" ||
        prop === "circuitMaintenanceTx" ||
        prop === "contractMaintenanceTx" ||
        prop === "privateState"
      );
    },
    ownKeys(t) {
      return [
        ...meta.circuits,
        "id",
        "name",
        "address",
        "ledger",
        "circuitMaintenanceTx",
        "contractMaintenanceTx",
        "privateState",
      ];
    },
    getOwnPropertyDescriptor() {
      return { enumerable: true, configurable: true };
    },
  });
};

