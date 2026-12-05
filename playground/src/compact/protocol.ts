/**
 * Shared TypeScript types for the Moonproof Midnight Playground WASM worker,
 * simulator state, privacy auditor (MP001–MP005), Halo2 ZKIR profiler,
 * and 9-language codegen.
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

/** A place in the Compact source as the lift records it: lines and columns from 1. */
export interface SourceSpan {
  readonly file?: string;
  readonly "start-line": number;
  readonly "start-col": number;
  readonly "end-line": number;
  readonly "end-col": number;
}

/** One circuit's coverage, and where it is written. */
export interface CircuitCoverage {
  readonly circuit: string;
  readonly exported: boolean;
  readonly calls: number;
  readonly branchesHit: number;
  readonly branchesTotal: number;
  readonly assertsHit: number;
  readonly assertsTotal: number;
  readonly ledgerOpsHit: number;
  readonly ledgerOpsTotal: number;
  readonly emitsHit: number;
  readonly emitsTotal: number;
  readonly span?: SourceSpan;
  readonly returnSpan?: SourceSpan;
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
  readonly circuits: readonly CircuitCoverage[];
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

/** A step of a call's trace, nested under the circuit it ran in. */
export interface TraceNode {
  readonly kind: "call" | "return" | "witness" | "ledger" | "emit" | "revert";
  readonly text: string;
  /** At the step's end: how many VM operations a ledger operation took. */
  readonly detail?: string;
  /** What the step carried: a call's arguments, a witness's answer, a return value. */
  readonly value?: unknown;
  readonly failed?: boolean;
  readonly children?: readonly TraceNode[];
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
  readonly trace: readonly TraceNode[];
  readonly dynamicLeaks: readonly DynamicLeakFinding[];
  readonly coverage: CoverageSummary;
  readonly circuitProfile?: CircuitProfile;
}

/** The audit's own severity words. */
export type AuditSeverity = "high" | "medium" | "low";

/** The public place a tainted value reached. */
export type AuditSink =
  | { readonly kind: "ledger_op"; readonly field?: string; readonly adt: string; readonly operation: string }
  | { readonly kind: "event_emit"; readonly event_version: number; readonly event_tag: number }
  | { readonly kind: "circuit_return" }
  | { readonly kind: "cross_contract_call"; readonly circuit: string }
  | { readonly kind: "commitment_opening"; readonly function: string }
  | { readonly kind: "control_flow_guard"; readonly effect: string }
  | { readonly kind: "unconstrained_witness" };

/** A finding of the static audit, as `moonproof audit --json` reports it. */
export interface StaticFinding {
  /** The rule's slug: `direct-witness-disclosure`. */
  readonly rule: string;
  readonly rule_id: string;
  readonly severity: AuditSeverity;
  readonly contract: string;
  readonly circuit: string;
  /** Where the value came from: `witness:localCount`, `arg:amount`, `field:Note.blinding`. */
  readonly source: string;
  readonly sink: AuditSink;
  readonly message: string;
  readonly remediation: string;
  /** The sink's statement, else the circuit's return, else its declaration: a point. */
  readonly span?: SourceSpan;
  /** The Compact file's name, as compactc was given it. */
  readonly source_file?: string;
}

/** A finding as the playground shows it: the audit's own, its sink in the audit's words, and whether `[audit] allow` lets it through. */
export interface AuditedFinding extends StaticFinding {
  /** "exported circuit return", "ledger `round` (Counter.increment)". */
  readonly sinkText: string;
  readonly allowed: boolean;
}

export interface AuditResultBundle {
  readonly contract: string;
  readonly circuitsAnalyzed: number;
  readonly witnessesFound: readonly string[];
  /** What the project's audit reports, then what its allowlist lets through. */
  readonly findings: readonly AuditedFinding[];
  /** SARIF 2.1.0 of `findings`, one result each in the same order, the allowed ones suppressed. */
  readonly sarif: SarifLog;
}

export interface SarifLog {
  readonly runs: readonly { readonly results: readonly unknown[]; readonly [key: string]: unknown }[];
  readonly [key: string]: unknown;
}

/** A rule the audit checks. */
export interface AuditRuleInfo {
  readonly id: string;
  readonly slug: string;
  /** "Direct witness disclosure". */
  readonly title: string;
  readonly description: string;
  readonly severity: AuditSeverity;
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
  readonly network: string;
  readonly ledgerEra: string;
  readonly blockHeight: number;
  readonly blockTimeSecs: number;
  readonly accountCount: number;
  readonly compiledContracts: readonly string[];
  readonly deployedCount: number;
  readonly snapshots: readonly SnapshotSummary[];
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
    sourceMap: string | undefined,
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
  /** `manifest` is the project's `moonproof.toml`, whose `[audit] allow` the audit honours. */
  audit(name: string, manifest: string | undefined): AuditResultBundle;
  auditRules(): AuditRuleInfo[];
  /** The `[audit] allow` entries of a manifest. */
  auditAllow(manifest: string): string[];
  /** `manifest` with `key` in its `[audit] allow`, the rest of it as written. */
  allowInManifest(manifest: string, key: string): string;
  disallowInManifest(manifest: string, key: string): string;
  profile(name: string): ContractProfileReport;
  codegen(name: string, lang: string): GeneratedBinding;
};
