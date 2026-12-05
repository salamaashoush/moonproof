/**
 * The Midnight simulator in a worker: the compiled and deployed contracts,
 * the dev accounts, the clock and snapshots, the auditor, profiler and
 * codegen. The bindings speak JSON text; the API the page calls takes and
 * gives values. A trap leaves the instance unusable, so it closes the worker
 * and the page starts another.
 */
import { serveSession } from "@barqjs/primitives/worker";

import type { SessionApi } from "../compact/protocol.ts";
import { loadWasm } from "../compact/wasm.ts";

let takePanic: (() => string | undefined) | undefined;

function parse<T>(raw: string): T {
  return JSON.parse(raw) as T;
}

/** A count the bindings take as a `u64`. */
function count(value: number, least = 0): bigint {
  return BigInt(Math.max(least, Math.floor(value)));
}

serveSession(
  async (): Promise<SessionApi> => {
    const wasm = await loadWasm();
    takePanic = wasm.takePanic;
    const p = new wasm.Playground();
    return {
      networkInfo: () => parse(p.networkInfo()),
      resetNetwork: () => parse(p.resetNetwork()),
      clearAll: () => parse(p.clearAll()),
      devAccounts: () => parse(p.devAccounts()),
      fundAccount: (name, night, dust) => parse(p.fundAccount(name, count(night), count(dust))),
      transferNight: (from, to, amount) => parse(p.transferNight(from, to, count(amount))),
      createWalletAccount: (name, mnemonic) => parse(p.createWalletAccount(name, mnemonic ?? null)),
      generateMnemonic: (words) => p.generateMnemonic(words),
      warp: (deltaSecs) => parse(p.warp(count(deltaSecs))),
      mineBlocks: (blocks) => parse(p.mineBlocks(count(blocks, 1))),
      snapshot: (label) => parse(p.snapshot(label ?? null)),
      revertSnapshot: (id) => parse(p.revertSnapshot(BigInt(id))),
      registerCborBase64: (name, cborBase64, zkir) =>
        parse(p.registerCborBase64(name, cborBase64, JSON.stringify(zkir))),
      registerLifted: (name, indexJs, contractInfoJson, typedIr, sourceMap, zkir) =>
        parse(p.registerLifted(name, indexJs, contractInfoJson, typedIr, sourceMap, JSON.stringify(zkir))),
      listCompiled: () => parse(p.listCompiled()),
      deploy: (contractName, sender, args, privateState, witnesses) =>
        parse(
          p.deploy(
            contractName,
            sender,
            JSON.stringify(args),
            JSON.stringify(privateState ?? null),
            JSON.stringify(witnesses),
          ),
        ),
      listDeployed: () => parse(p.listDeployed()),
      readLedger: (address) => parse(p.readLedger(address)),
      readPrivateState: (address, account) => parse(p.readPrivateState(address, account)),
      setPrivateState: (address, account, value) =>
        parse(p.setPrivateState(address, account, JSON.stringify(value ?? null))),
      callCircuit: (address, circuit, sender, args, options) =>
        parse(
          p.callCircuit(
            address,
            circuit,
            sender,
            JSON.stringify(args),
            options.witnesses ? JSON.stringify(options.witnesses) : null,
            options.privateState === undefined ? null : JSON.stringify(options.privateState),
            options.simulate === true,
          ),
        ),
      coverage: (address) => parse(p.coverage(address)),
      audit: (name, manifest) => parse(p.audit(name, manifest ?? null)),
      auditRules: () => parse(wasm.auditRules()),
      auditAllow: (manifest) => parse(wasm.auditAllow(manifest)),
      allowInManifest: (manifest, key) => wasm.allowInManifest(manifest, key),
      disallowInManifest: (manifest, key) => wasm.disallowInManifest(manifest, key),
      profile: (name) => parse(p.profile(name)),
      codegen: (name, lang) => parse(p.codegen(name, lang)),
    };
  },
  {
    fatal: (error) =>
      error instanceof WebAssembly.RuntimeError ? (takePanic?.() ?? error.message) : undefined,
  },
);
