import type { WorkerRequest, WorkerResponse } from "../compact/protocol.ts";
import { loadWasm, type PlaygroundWasm } from "../compact/wasm.ts";

let wasmMod: PlaygroundWasm | undefined;
let pg: InstanceType<PlaygroundWasm["Playground"]> | undefined;

async function ensurePlayground(): Promise<InstanceType<PlaygroundWasm["Playground"]>> {
  if (!wasmMod) {
    wasmMod = await loadWasm();
  }
  if (!pg) {
    pg = new wasmMod.Playground();
  }
  return pg;
}

function parseJson(raw: string): unknown {
  return JSON.parse(raw);
}

async function dispatch(method: string, args: readonly unknown[]): Promise<unknown> {
  const p = await ensurePlayground();

  switch (method) {
    case "version":
      return wasmMod!.version();
    case "networkInfo":
      return parseJson(p.networkInfo());
    case "resetNetwork":
      return parseJson(p.resetNetwork());
    case "clearAll":
      return parseJson(p.clearAll());
    case "devAccounts":
      return parseJson(p.devAccounts());
    case "fundAccount": {
      const [name, night, dust] = args as [string, number, number];
      return parseJson(p.fundAccount(name, BigInt(Math.max(0, Math.floor(night))), BigInt(Math.max(0, Math.floor(dust)))));
    }
    case "transferNight": {
      const [from, to, amount] = args as [string, string, number];
      return parseJson(p.transferNight(from, to, BigInt(Math.max(0, Math.floor(amount)))));
    }
    case "createWalletAccount": {
      const [name, mnemonic] = args as [string, string | undefined];
      return parseJson(p.createWalletAccount(name, mnemonic ?? null));
    }
    case "generateMnemonic": {
      const [words] = args as [number];
      return p.generateMnemonic(words || 12);
    }
    case "validateMnemonic": {
      const [phrase] = args as [string];
      return p.validateMnemonic(phrase);
    }
    case "warp": {
      const [deltaSecs] = args as [number];
      return parseJson(p.warp(BigInt(Math.max(0, Math.floor(deltaSecs)))));
    }
    case "mineBlocks": {
      const [blocks] = args as [number];
      return parseJson(p.mineBlocks(BigInt(Math.max(1, Math.floor(blocks)))));
    }
    case "snapshot": {
      const [label] = args as [string | undefined];
      return parseJson(p.snapshot(label ?? null));
    }
    case "revertSnapshot": {
      const [id] = args as [number];
      return parseJson(p.revertSnapshot(BigInt(id)));
    }
    case "registerCborBase64": {
      const [name, cborB64, zkirMap] = args as [string, string, Record<string, string> | undefined];
      return parseJson(p.registerCborBase64(name, cborB64, JSON.stringify(zkirMap ?? {})));
    }
    case "registerLifted": {
      const [name, indexJs, contractInfoJson, zkirMap] = args as [
        string,
        string,
        string,
        Record<string, string> | undefined,
      ];
      return parseJson(p.registerLifted(name, indexJs, contractInfoJson, JSON.stringify(zkirMap ?? {})));
    }
    case "listCompiled":
      return parseJson(p.listCompiled());
    case "contractSurface": {
      const [name] = args as [string];
      return parseJson(p.contractSurface(name));
    }
    case "deploy": {
      const [contractName, sender, ctorArgs, privateState, witnesses] = args as [
        string,
        string,
        unknown[] | undefined,
        unknown,
        Record<string, unknown> | undefined,
      ];
      return parseJson(
        p.deploy(
          contractName,
          sender,
          JSON.stringify(ctorArgs ?? []),
          JSON.stringify(privateState ?? null),
          JSON.stringify(witnesses ?? {}),
        ),
      );
    }
    case "listDeployed":
      return parseJson(p.listDeployed());
    case "readLedger": {
      const [address] = args as [string];
      return parseJson(p.readLedger(address));
    }
    case "readPrivateState": {
      const [address, account] = args as [string, string];
      return parseJson(p.readPrivateState(address, account));
    }
    case "setPrivateState": {
      const [address, account, value] = args as [string, string, unknown];
      return parseJson(p.setPrivateState(address, account, JSON.stringify(value ?? null)));
    }
    case "setWitnessOverrides": {
      const [address, witnesses] = args as [string, Record<string, unknown>];
      p.setWitnessOverrides(address, JSON.stringify(witnesses ?? {}));
      return true;
    }
    case "callCircuit": {
      const [address, circuit, sender, callArgs, witnesses, privateState, simulate] = args as [
        string,
        string,
        string,
        unknown[] | undefined,
        Record<string, unknown> | null | undefined,
        unknown,
        boolean | undefined,
      ];
      return parseJson(
        p.callCircuit(
          address,
          circuit,
          sender,
          JSON.stringify(callArgs ?? []),
          witnesses ? JSON.stringify(witnesses) : null,
          privateState !== undefined ? JSON.stringify(privateState) : null,
          Boolean(simulate),
        ),
      );
    }
    case "coverage": {
      const [address] = args as [string];
      return parseJson(p.coverage(address));
    }
    case "audit": {
      const [name] = args as [string];
      return parseJson(p.audit(name));
    }
    case "profile": {
      const [name] = args as [string];
      return parseJson(p.profile(name));
    }
    case "codegen": {
      const [name, lang] = args as [string, string];
      return parseJson(p.codegen(name, lang));
    }
    case "formatCompact": {
      const [source] = args as [string];
      return p.formatCompact(source);
    }
    default:
      throw new Error(`Unknown Moonproof playground worker method: ${method}`);
  }
}

self.addEventListener("message", async (ev: MessageEvent<WorkerRequest>) => {
  const { id, method, args } = ev.data;
  try {
    const value = await dispatch(method, args);
    const reply: WorkerResponse = { id, ok: true, value };
    self.postMessage(reply);
  } catch (err) {
    const panicMsg = wasmMod?.takePanic?.();
    const message =
      panicMsg ??
      (typeof err === "string"
        ? err
        : err instanceof Error
          ? err.message
          : String(err));
    const reply: WorkerResponse = { id, ok: false, error: message };
    self.postMessage(reply);
  }
});
