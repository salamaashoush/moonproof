/**
 * Shared TypeScript types for the Moonproof Midnight Playground WASM worker,
 * simulator state, privacy auditor (MP001–MP005), Halo2 ZKIR profiler,
 * 9-language codegen, and persisted transaction history.
 */

export type Files = Readonly<Record<string, string>>;

export interface ParamSpec {
  readonly name: string;
  readonly typeLabel: string;
  readonly schema: Record<string, unknown>;
  readonly defaultValue: unknown;
}

export interface CircuitSpec {
  readonly name: string;
  readonly exported: boolean;
  readonly pure: boolean;
  readonly arguments: readonly ParamSpec[];
  readonly returnType: string;
}

export interface WitnessSpec {
  readonly name: string;
  readonly arguments: readonly ParamSpec[];
  readonly returnType: string;
  readonly returnSchema: Record<string, unknown>;
  readonly defaultReturn: unknown;
}

export interface LedgerFieldSpec {
  readonly index: number;
  readonly name: string;
  readonly kind: string;
  readonly typeLabel: string;
  readonly keyType?: string;
  readonly valueType?: string;
}

export interface ContractSurface {
  readonly name: string;
  readonly compilerVersion: string;
  readonly languageVersion: string;
  readonly runtimeVersion: string;
  readonly constructorArgs: readonly ParamSpec[];
  readonly circuits: readonly CircuitSpec[];
  readonly witnesses: readonly WitnessSpec[];
  readonly ledger: readonly LedgerFieldSpec[];
}

export interface DeployedSummary {
  readonly address: string;
  readonly contractName: string;
  readonly deployer: string;
  readonly deployedAtBlock: number;
  readonly deployedAtSecs: number;
  readonly callCount: number;
  readonly surface: ContractSurface;
  readonly ledger: Record<string, unknown>;
}

export interface DynamicLeakFinding {
  readonly rule: string;
  readonly severity: string;
  readonly witness: string;
  readonly sink: string;
  readonly message: string;
}

export interface CoverageSummary {
  readonly circuitsHit: number;
  readonly circuitsTotal: number;
  readonly branchesHit: number;
  readonly branchesTotal: number;
  readonly assertsPassed: number;
  readonly assertsReverted: number;
  readonly assertsTotal: number;
  readonly ledgerOpsHit: number;
  readonly ledgerOpsTotal: number;
  readonly emitsHit: number;
  readonly emitsTotal: number;
  readonly lcov: string;
}

export interface OpcodeCount {
  readonly opcode: string;
  readonly count: number;
}

export interface CircuitBudgetEstimate {
  readonly readTimePct: number;
  readonly computeTimePct: number;
  readonly blockUsagePct: number;
  readonly bytesWrittenPct: number;
  readonly bytesChurnedPct: number;
  readonly estimatedDustSpecks: number;
}

export interface CircuitProfile {
  readonly circuit: string;
  readonly zkirMajor: number;
  readonly k: number;
  readonly rows: number;
  readonly capacity: number;
  readonly utilizationBps: number;
  readonly utilizationPct: number;
  readonly nearCliff: boolean;
  readonly headroomRows: number;
  readonly publicInputs: number;
  readonly instructionCount: number;
  readonly topOpcodes: readonly OpcodeCount[];
  readonly budget: CircuitBudgetEstimate;
}

export interface ContractProfileReport {
  readonly contract: string;
  readonly ledgerEra: string;
  readonly circuits: readonly CircuitProfile[];
  readonly maxK: number;
  readonly totalRows: number;
  readonly cliffWarnings: number;
}

export interface TraceLine {
  readonly index: number;
  readonly kind: "call" | "witness" | "assert" | "ledger" | "revert";
  readonly text: string;
}

export interface CallOutcome {
  readonly ok: boolean;
  readonly simulated: boolean;
  readonly address: string;
  readonly contractName: string;
  readonly circuit: string;
  readonly sender: string;
  readonly blockHeight: number;
  readonly blockTimeSecs: number;
  readonly durationMs: number;
  readonly result?: unknown;
  readonly error?: string;
  readonly ledgerBefore: Record<string, unknown>;
  readonly ledgerAfter: Record<string, unknown>;
  readonly privateStateAfter: unknown;
  readonly traceText: string;
  readonly traceEvents: readonly TraceLine[];
  readonly dynamicLeaks: readonly DynamicLeakFinding[];
  readonly coverage: CoverageSummary;
  readonly circuitProfile?: CircuitProfile;
}

export interface StaticAuditFinding {
  readonly rule: string;
  readonly rule_id?: string;
  readonly severity: "high" | "medium" | "low" | "info" | string;
  readonly contract?: string;
  readonly circuit: string;
  readonly message: string;
  readonly remediation?: string;
  readonly details?: Record<string, unknown>;
}

export interface ContractAuditReport {
  readonly contract: string;
  readonly findings: readonly StaticAuditFinding[];
  readonly summary?: {
    readonly high?: number;
    readonly medium?: number;
    readonly low?: number;
    readonly info?: number;
  };
}

export interface AuditResultBundle {
  readonly report: ContractAuditReport;
  readonly sarif: Record<string, unknown>;
}

export interface GeneratedBinding {
  readonly language: string;
  readonly filename: string;
  readonly monacoLanguage: string;
  readonly source: string;
}

export interface DevAccount {
  readonly name: string;
  readonly label: string;
  readonly coinPublicKey: string;
  readonly encryptionPublicKey: string;
  readonly shieldedAddress: string;
  readonly unshieldedAddress: string;
  readonly nightBalance: number;
  readonly dustBalance: number;
  readonly mnemonic?: string;
}

export interface SnapshotSummary {
  readonly id: number;
  readonly label: string;
  readonly blockHeight: number;
  readonly blockTimeSecs: number;
}

export interface NetworkStateInfo {
  readonly networkId: string;
  readonly ledgerEra: string;
  readonly blockHeight: number;
  readonly blockTimeSecs: number;
  readonly compiledCount: number;
  readonly deployedCount: number;
  readonly snapshots: readonly SnapshotSummary[];
}

export interface TxRecord {
  readonly id: string;
  readonly timestamp: number;
  readonly kind: "deploy" | "call" | "simulate" | "transfer";
  readonly ok: boolean;
  readonly contractName: string;
  readonly address: string;
  readonly circuit: string;
  readonly sender: string;
  readonly args: readonly unknown[];
  readonly witnesses?: Readonly<Record<string, unknown>>;
  readonly blockHeight: number;
  readonly durationMs: number;
  readonly result?: unknown;
  readonly error?: string;
  readonly ledgerBefore?: Record<string, unknown>;
  readonly ledgerAfter?: Record<string, unknown>;
  readonly traceText?: string;
  readonly traceEvents?: readonly TraceLine[];
  readonly dynamicLeaks?: readonly DynamicLeakFinding[];
  readonly circuitProfile?: CircuitProfile;
}

export const CODEGEN_LANGUAGES = [
  { id: "typescript", label: "TypeScript", ext: "ts" },
  { id: "rust", label: "Rust", ext: "rs" },
  { id: "python", label: "Python", ext: "py" },
  { id: "go", label: "Go", ext: "go" },
  { id: "kotlin", label: "Kotlin", ext: "kt" },
  { id: "swift", label: "Swift", ext: "swift" },
  { id: "csharp", label: "C#", ext: "cs" },
  { id: "ruby", label: "Ruby", ext: "rb" },
  { id: "dart", label: "Dart / Flutter", ext: "dart" },
] as const;

export type CodegenLangId = (typeof CODEGEN_LANGUAGES)[number]["id"];

export interface CircuitCallOptions {
  readonly witnesses?: Readonly<Record<string, unknown>> | null;
  readonly privateState?: unknown;
  readonly simulate?: boolean;
}

/** What the simulator worker serves, the one contract between it and the page. */
export type SessionApi = {
  networkInfo(): NetworkStateInfo;
  resetNetwork(): NetworkStateInfo;
  clearAll(): NetworkStateInfo;
  devAccounts(): DevAccount[];
  fundAccount(name: string, night: number, dust: number): DevAccount;
  transferNight(
    from: string,
    to: string,
    amount: number,
  ): { from: string; to: string; amount: number; blockHeight: number };
  createWalletAccount(name: string, mnemonic?: string): DevAccount;
  generateMnemonic(words: 12 | 24): string;
  warp(deltaSecs: number): NetworkStateInfo;
  mineBlocks(blocks: number): NetworkStateInfo;
  snapshot(label?: string): SnapshotSummary;
  revertSnapshot(id: number): NetworkStateInfo;
  registerCborBase64(
    name: string,
    cborBase64: string,
    zkir: Readonly<Record<string, string>>,
  ): ContractSurface;
  registerLifted(
    name: string,
    indexJs: string,
    contractInfoJson: string,
    typedIr: string,
    zkir: Readonly<Record<string, string>>,
  ): ContractSurface;
  listCompiled(): ContractSurface[];
  deploy(
    contractName: string,
    sender: string,
    args: readonly unknown[],
    privateState: unknown,
    witnesses: Readonly<Record<string, unknown>>,
  ): DeployedSummary;
  listDeployed(): DeployedSummary[];
  readLedger(address: string): Record<string, unknown>;
  readPrivateState(address: string, account: string): unknown;
  setPrivateState(address: string, account: string, value: unknown): unknown;
  callCircuit(
    address: string,
    circuit: string,
    sender: string,
    args: readonly unknown[],
    options: CircuitCallOptions,
  ): CallOutcome;
  coverage(address: string): CoverageSummary;
  audit(name: string): AuditResultBundle;
  profile(name: string): ContractProfileReport;
  codegen(name: string, lang: string): GeneratedBinding;
};
