import type {
  AuditResultBundle,
  CallOutcome,
  ContractProfileReport,
  ContractSurface,
  CoverageSummary,
  DeployedSummary,
  DevAccount,
  GeneratedBinding,
  NetworkStateInfo,
  SnapshotSummary,
  WorkerRequest,
  WorkerResponse,
} from "./protocol.ts";

export class SessionStopped extends Error {
  constructor() {
    super("Moonproof WASM worker session stopped");
    this.name = "SessionStopped";
  }
}

/**
 * Typed RPC client for the Moonproof Playground WASM Web Worker.
 * Automatically boots on demand and restarts cleanly if the worker crashes.
 */
export class PlaygroundSession {
  private worker: Worker | undefined;
  private nextId = 1;
  private disposed = false;
  private readonly inflight = new Map<
    number,
    { resolve: (value: unknown) => void; reject: (err: Error) => void }
  >();

  private ensureWorker(): Worker {
    if (this.disposed) throw new SessionStopped();
    if (!this.worker) {
      const w = new Worker(new URL("../worker/session.worker.ts", import.meta.url), {
        type: "module",
      });
      w.addEventListener("message", (ev: MessageEvent<WorkerResponse>) => {
        const res = ev.data;
        const entry = this.inflight.get(res.id);
        if (!entry) return;
        this.inflight.delete(res.id);
        if (res.ok) {
          entry.resolve(res.value);
        } else {
          entry.reject(new Error(res.error ?? "WASM call failed"));
        }
      });
      w.addEventListener("error", (ev) => {
        const err = new Error(ev.message || "Moonproof WASM worker crashed");
        this.resetWorker(err);
      });
      this.worker = w;
    }
    return this.worker;
  }

  private resetWorker(err: Error): void {
    const w = this.worker;
    this.worker = undefined;
    if (w) {
      try {
        w.terminate();
      } catch {
        // Ignore terminate errors
      }
    }
    for (const entry of this.inflight.values()) {
      entry.reject(err);
    }
    this.inflight.clear();
  }

  call<T>(method: string, args: readonly unknown[] = []): Promise<T> {
    const w = this.ensureWorker();
    const id = this.nextId++;
    return new Promise<T>((resolve, reject) => {
      this.inflight.set(id, {
        resolve: resolve as (v: unknown) => void,
        reject,
      });
      const req: WorkerRequest = { id, method, args };
      w.postMessage(req);
    });
  }

  version(): Promise<string> {
    return this.call("version");
  }

  networkInfo(): Promise<NetworkStateInfo> {
    return this.call("networkInfo");
  }

  resetNetwork(): Promise<NetworkStateInfo> {
    return this.call("resetNetwork");
  }

  clearAll(): Promise<NetworkStateInfo> {
    return this.call("clearAll");
  }

  devAccounts(): Promise<DevAccount[]> {
    return this.call("devAccounts");
  }

  fundAccount(name: string, night: number, dust: number): Promise<DevAccount> {
    return this.call("fundAccount", [name, night, dust]);
  }

  transferNight(
    from: string,
    to: string,
    amount: number,
  ): Promise<{ from: string; to: string; amount: number; blockHeight: number }> {
    return this.call("transferNight", [from, to, amount]);
  }

  createWalletAccount(name: string, mnemonic?: string): Promise<DevAccount> {
    return this.call("createWalletAccount", [name, mnemonic]);
  }

  generateMnemonic(words: 12 | 24 = 12): Promise<string> {
    return this.call("generateMnemonic", [words]);
  }

  validateMnemonic(phrase: string): Promise<boolean> {
    return this.call("validateMnemonic", [phrase]);
  }

  warp(deltaSecs: number): Promise<NetworkStateInfo> {
    return this.call("warp", [deltaSecs]);
  }

  mineBlocks(blocks = 1): Promise<NetworkStateInfo> {
    return this.call("mineBlocks", [blocks]);
  }

  snapshot(label?: string): Promise<SnapshotSummary> {
    return this.call("snapshot", [label]);
  }

  revertSnapshot(id: number): Promise<NetworkStateInfo> {
    return this.call("revertSnapshot", [id]);
  }

  registerCborBase64(
    name: string,
    cborBase64: string,
    zkirMap?: Readonly<Record<string, string>>,
  ): Promise<ContractSurface> {
    return this.call("registerCborBase64", [name, cborBase64, zkirMap ?? {}]);
  }

  registerLifted(
    name: string,
    indexJs: string,
    contractInfoJson: string,
    zkirMap?: Readonly<Record<string, string>>,
  ): Promise<ContractSurface> {
    return this.call("registerLifted", [name, indexJs, contractInfoJson, zkirMap ?? {}]);
  }

  listCompiled(): Promise<ContractSurface[]> {
    return this.call("listCompiled");
  }

  contractSurface(name: string): Promise<ContractSurface> {
    return this.call("contractSurface", [name]);
  }

  deploy(
    contractName: string,
    sender: string,
    constructorArgs: readonly unknown[] = [],
    initialPrivateState: unknown = null,
    witnessOverrides: Readonly<Record<string, unknown>> = {},
  ): Promise<DeployedSummary> {
    return this.call("deploy", [
      contractName,
      sender,
      constructorArgs,
      initialPrivateState,
      witnessOverrides,
    ]);
  }

  listDeployed(): Promise<DeployedSummary[]> {
    return this.call("listDeployed");
  }

  readLedger(address: string): Promise<Record<string, unknown>> {
    return this.call("readLedger", [address]);
  }

  readPrivateState(address: string, account: string): Promise<unknown> {
    return this.call("readPrivateState", [address, account]);
  }

  setPrivateState(address: string, account: string, value: unknown): Promise<unknown> {
    return this.call("setPrivateState", [address, account, value]);
  }

  setWitnessOverrides(address: string, witnesses: Readonly<Record<string, unknown>>): Promise<boolean> {
    return this.call("setWitnessOverrides", [address, witnesses]);
  }

  callCircuit(
    address: string,
    circuitName: string,
    sender: string,
    args: readonly unknown[] = [],
    options?: {
      witnesses?: Readonly<Record<string, unknown>> | null;
      privateState?: unknown;
      simulate?: boolean;
    },
  ): Promise<CallOutcome> {
    return this.call("callCircuit", [
      address,
      circuitName,
      sender,
      args,
      options?.witnesses ?? null,
      options?.privateState,
      Boolean(options?.simulate),
    ]);
  }

  coverage(address: string): Promise<CoverageSummary> {
    return this.call("coverage", [address]);
  }

  audit(name: string): Promise<AuditResultBundle> {
    return this.call("audit", [name]);
  }

  profile(name: string): Promise<ContractProfileReport> {
    return this.call("profile", [name]);
  }

  codegen(name: string, lang: string): Promise<GeneratedBinding> {
    return this.call("codegen", [name, lang]);
  }

  formatCompact(source: string): Promise<string> {
    return this.call("formatCompact", [source]);
  }

  dispose(): void {
    this.disposed = true;
    this.resetWorker(new SessionStopped());
  }
}
