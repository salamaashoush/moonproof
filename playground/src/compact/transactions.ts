import type { RunEntry } from "@barqjs/arc-workbench";

import type {
  CallOutcome,
  CircuitProfile,
  DynamicLeakFinding,
  TraceNode,
} from "./protocol.ts";

/** A deploy, a call or a simulation the playground ran, as the run log keeps it. */
export interface Transaction extends RunEntry {
  readonly kind: "deploy" | "call" | "simulate";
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
  readonly ledgerBefore?: Readonly<Record<string, unknown>>;
  readonly ledgerAfter?: Readonly<Record<string, unknown>>;
  readonly traceText?: string;
  readonly trace?: readonly TraceNode[];
  readonly dynamicLeaks?: readonly DynamicLeakFinding[];
  readonly circuitProfile?: CircuitProfile;
}

export const TRANSACTION_KINDS: Readonly<Record<Transaction["kind"], string>> = {
  deploy: "Deploy",
  call: "Call",
  simulate: "Simulate",
};

function cost(profile: CircuitProfile | undefined): RunEntry["cost"] {
  if (profile === undefined) return undefined;
  return {
    label: "DUST",
    value: `${profile.budget.estimatedDustSpecks.toLocaleString()} SPECKs`,
  };
}

/** What a call was given, as code writes it: `5, "a"`. */
function argumentsText(args: readonly unknown[]): string {
  return args.map((arg) => JSON.stringify(arg, (_key, value: unknown) => (typeof value === "bigint" ? String(value) : value))).join(", ");
}

export interface DeployRecord {
  readonly contractName: string;
  readonly address: string;
  readonly sender: string;
  readonly blockHeight: number;
  readonly ledger: Readonly<Record<string, unknown>>;
  readonly args: readonly unknown[];
  readonly witnesses: Readonly<Record<string, unknown>>;
  readonly network: string;
}

export function deployTransaction(deploy: DeployRecord): Transaction {
  return {
    id: crypto.randomUUID(),
    time: Date.now(),
    kind: "deploy",
    title: `${deploy.contractName}.constructor(${argumentsText(deploy.args)})`,
    scope: deploy.network,
    status: "passed",
    contractName: deploy.contractName,
    address: deploy.address,
    circuit: "constructor",
    sender: deploy.sender,
    args: deploy.args,
    witnesses: deploy.witnesses,
    blockHeight: deploy.blockHeight,
    durationMs: 0,
    ledgerAfter: deploy.ledger,
  };
}

export function callTransaction(
  outcome: CallOutcome,
  args: readonly unknown[],
  witnesses: Readonly<Record<string, unknown>> | undefined,
  network: string,
): Transaction {
  return {
    id: crypto.randomUUID(),
    time: Date.now(),
    kind: outcome.simulated ? "simulate" : "call",
    title: `${outcome.contractName}.${outcome.circuit}(${argumentsText(args)})`,
    scope: network,
    status: outcome.ok ? "passed" : "failed",
    cost: cost(outcome.circuitProfile),
    contractName: outcome.contractName,
    address: outcome.address,
    circuit: outcome.circuit,
    sender: outcome.sender,
    args,
    witnesses,
    blockHeight: outcome.blockHeight,
    durationMs: outcome.durationMs,
    result: outcome.result,
    error: outcome.error,
    ledgerBefore: outcome.ledgerBefore,
    ledgerAfter: outcome.ledgerAfter,
    traceText: outcome.traceText,
    trace: outcome.trace,
    dynamicLeaks: outcome.dynamicLeaks,
    circuitProfile: outcome.circuitProfile,
  };
}
