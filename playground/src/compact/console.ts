import { type ReplCommand, type ReplOutput, type ReplSuggestion, type TestNode, ansiStyle } from "@barqjs/arc-workbench";

import { type ContractAnalysis, SEVERITY_WORDS } from "./analysis.ts";
import {
  CODEGEN_LANGUAGES,
  type CallOutcome,
  type CodegenLangId,
  type ContractSurface,
  type CoverageSummary,
  type DeployedSummary,
  type DevAccount,
  type NetworkStateInfo,
} from "./protocol.ts";
import type { PlaygroundSession } from "./session.ts";

/** What the console's commands read and change in the playground. */
export interface ConsoleHost {
  readonly session: PlaygroundSession;
  activeAccount(): string;
  accounts(): readonly DevAccount[];
  compiled(): readonly ContractSurface[];
  deployed(): readonly DeployedSummary[];
  network(): NetworkStateInfo | undefined;
  /** The contract a command without one is about: the one in front, else the first. */
  focusedContract(): string | undefined;
  deploy(contract: string, args: readonly unknown[]): Promise<DeployedSummary>;
  call(address: string, circuit: string, args: readonly unknown[], simulate: boolean): Promise<CallOutcome>;
  /** Reads the simulator's accounts, contracts and clock again after a change. */
  sync(): Promise<void>;
  /** Audits and profiles a contract again, as the Analysis panel shows it. */
  analyse(contract: string): Promise<ContractAnalysis>;
  /** Reads a deployed contract's coverage again, as the Tests view shows it. */
  coverage(contract: string, address: string): Promise<CoverageSummary>;
  runTests(): Promise<readonly TestNode[]>;
}

/** The console's first suggestions, before anything has run. */
export const CONSOLE_STARTERS: readonly string[] = [
  ":call increment",
  ":ledger",
  ":audit",
  ":profile",
  ":accounts",
  ":codegen rust",
  ":warp 3600",
  ":test",
];

const result = (text: string): ReplOutput => ({ kind: "result", text });
const info = (text: string): ReplOutput => ({ kind: "info", text });
const failure = (text: string): ReplOutput => ({ kind: "error", text });

/** A word, then JSON for the rest: `increment [1, "a"]`. */
function splitArgs(args: string): [string | undefined, unknown[]] {
  const at = args.search(/\s/);
  const head = at === -1 ? args : args.slice(0, at);
  const rest = at === -1 ? "" : args.slice(at).trim();
  if (rest === "") return [head === "" ? undefined : head, []];
  const parsed: unknown = JSON.parse(rest);
  return [head, Array.isArray(parsed) ? parsed : [parsed]];
}

/** The commands of the Compact console. `:help` and `:clear` are the REPL's own. */
export function consoleCommands(host: ConsoleHost): ReplCommand[] {
  const contractName = (given: string): string | undefined =>
    given === ""
      ? (host.focusedContract() ?? host.deployed()[0]?.contractName ?? host.compiled()[0]?.name)
      : given;
  const instanceOf = (name: string | undefined): DeployedSummary | undefined =>
    host.deployed().find((d) => d.contractName === name) ?? host.deployed()[0];
  const contractSuggestions = (): ReplSuggestion[] =>
    host.compiled().map((c) => ({
      label: c.name,
      kind: "module",
      detail: `${String(c.circuits.filter((one) => one.exported).length)} circuits`,
    }));
  const circuitSuggestions = (): ReplSuggestion[] => {
    const surface = instanceOf(contractName(""))?.surface;
    return (surface?.circuits ?? [])
      .filter((c) => c.exported)
      .map((c) => ({
        label: c.name,
        kind: "function",
        detail: `(${c.arguments.map((a) => `${a.name}: ${a.typeLabel}`).join(", ")}): ${c.returnType}`,
      }));
  };
  const call = (simulate: boolean) => async (args: string) => {
    const [circuit, values] = splitArgs(args);
    if (circuit === undefined) return failure(`Name a circuit: ${simulate ? ":simulate" : ":call"} increment`);
    const instance = instanceOf(contractName(""));
    if (instance === undefined) return failure("Nothing is deployed. :deploy deploys a contract.");
    const out = await host.call(instance.address, circuit, values, simulate);
    if (!out.ok) return failure(`REVERT ${out.error ?? ""}`);
    const size = out.circuitProfile
      ? ansiStyle.cyan(` k=${String(out.circuitProfile.k)}, ${String(out.circuitProfile.rows)} rows`)
      : "";
    return result(
      [
        `${ansiStyle.green(simulate ? "SIMULATED" : "OK")} ${out.contractName}.${out.circuit}()${size}`,
        `${ansiStyle.dim("return")} ${JSON.stringify(out.result ?? null)}`,
        `${ansiStyle.dim("ledger")} ${JSON.stringify(out.ledgerAfter)}`,
      ].join("\n"),
    );
  };

  return [
    {
      name: ":deploy",
      usage: ":deploy [contract] [args]",
      summary: "Deploy a compiled contract on the simulator",
      doc: "Constructor arguments are JSON: :deploy registry [\"alice\"]",
      args: (_prefix, { index }) => (index === 0 ? contractSuggestions() : []),
      run: async (args) => {
        const [given, values] = splitArgs(args);
        const name = contractName(given ?? "");
        if (name === undefined) return failure("No contract is compiled.");
        const dep = await host.deploy(name, values);
        return result(
          ansiStyle.green(`Deployed ${dep.contractName} at 0x${dep.address} (block #${String(dep.deployedAtBlock)})`),
        );
      },
    },
    {
      name: ":call",
      usage: ":call <circuit> [args]",
      summary: "Run a circuit of the deployed contract",
      doc: "Arguments are JSON: :call transfer [\"bob\", 10]",
      args: (_prefix, { index }) => (index === 0 ? circuitSuggestions() : []),
      run: call(false),
    },
    {
      name: ":simulate",
      usage: ":simulate <circuit> [args]",
      summary: "Run a circuit without changing the ledger",
      args: (_prefix, { index }) => (index === 0 ? circuitSuggestions() : []),
      run: call(true),
    },
    {
      name: ":ledger",
      usage: ":ledger [contract]",
      summary: "Show a deployed contract's ledger",
      args: (_prefix, { index }) => (index === 0 ? contractSuggestions() : []),
      run: async (args) => {
        const instance = instanceOf(contractName(args));
        if (instance === undefined) return failure("Nothing is deployed.");
        const state = await host.session.call("readLedger", [instance.address]);
        return result(JSON.stringify(state, null, 2));
      },
    },
    {
      name: ":audit",
      usage: ":audit [contract]",
      summary: "Find witness values that reach the public ledger (MP001 to MP005)",
      args: (_prefix, { index }) => (index === 0 ? contractSuggestions() : []),
      run: async (args) => {
        const name = contractName(args);
        if (name === undefined) return failure("No contract is compiled.");
        const { audit } = await host.analyse(name);
        const findings = audit.findings.filter((f) => !f.allowed);
        if (findings.length === 0) return result(`No privacy findings in ${name}.`);
        return info(
          findings
            .map(
              (f) =>
                `${ansiStyle.bold(SEVERITY_WORDS[f.severity])} ${f.rule_id} ${ansiStyle.bold(f.circuit)}: ${f.message}${f.remediation ? `\n  ${ansiStyle.dim("Fix:")} ${f.remediation}` : ""}`,
            )
            .join("\n"),
        );
      },
    },
    {
      name: ":profile",
      usage: ":profile [contract]",
      summary: "Size each circuit: k, rows and the 2^k cliff",
      args: (_prefix, { index }) => (index === 0 ? contractSuggestions() : []),
      run: async (args) => {
        const name = contractName(args);
        if (name === undefined) return failure("No contract is compiled.");
        const { profile: report } = await host.analyse(name);
        const header = ansiStyle.bold(
          `${report.contract} (${report.ledgerEra}), max k=${String(report.maxK)}, ${report.totalRows.toLocaleString()} rows`,
        );
        const rows = report.circuits.map(
          (c) =>
            `  ${c.circuit.padEnd(22)} k=${String(c.k).padEnd(3)} ${String(c.rows).padStart(7)} / ${String(c.capacity).padEnd(7)} (${c.utilizationPct.toFixed(1)}%)${c.nearCliff ? ansiStyle.red(" near the cliff") : ""}`,
        );
        return info([header, ...rows].join("\n"));
      },
    },
    {
      name: ":coverage",
      usage: ":coverage [contract]",
      summary: "Show which circuits, branches and asserts calls have reached",
      args: (_prefix, { index }) => (index === 0 ? contractSuggestions() : []),
      run: async (args) => {
        const instance = instanceOf(contractName(args));
        if (instance === undefined) return failure("Nothing is deployed.");
        const cov = await host.coverage(instance.contractName, instance.address);
        return result(
          `circuits ${String(cov.circuitsHit)}/${String(cov.circuitsTotal)} · branches ${String(cov.branchesHit)}/${String(cov.branchesTotal)} · asserts ${String(cov.assertsPassed)} passed, ${String(cov.assertsReverted)} reverted of ${String(cov.assertsTotal)} · ledger ops ${String(cov.ledgerOpsHit)}/${String(cov.ledgerOpsTotal)}`,
        );
      },
    },
    {
      name: ":codegen",
      usage: ":codegen <language> [contract]",
      summary: "Print the typed SDK for a contract",
      doc: `Languages: ${CODEGEN_LANGUAGES.map((l) => l.id).join(", ")}. The contract page's SDK tab has the whole file.`,
      args: (_prefix, { index }) =>
        index === 0
          ? CODEGEN_LANGUAGES.map((l) => ({ label: l.id, kind: "value", detail: l.label }))
          : index === 1
            ? contractSuggestions()
            : [],
      run: async (args) => {
        const [lang = "typescript", given = ""] = args.split(/\s+/);
        if (!CODEGEN_LANGUAGES.some((l) => l.id === lang)) {
          return failure(`No language ${lang}. One of ${CODEGEN_LANGUAGES.map((l) => l.id).join(", ")}.`);
        }
        const name = contractName(given);
        if (name === undefined) return failure("No contract is compiled.");
        const gen = await host.session.call("codegen", [name, lang as CodegenLangId]);
        const lines = gen.source.split("\n");
        return info(
          [
            ansiStyle.cyan(`// ${gen.filename} (${String(lines.length)} lines)`),
            ...lines.slice(0, 28),
            ...(lines.length > 28 ? [ansiStyle.dim("…")] : []),
          ].join("\n"),
        );
      },
    },
    {
      name: ":snapshot",
      usage: ":snapshot [label]",
      summary: "Keep the simulator's state to go back to",
      run: async (label) => {
        const snap = await host.session.call("snapshot", [label === "" ? undefined : label]);
        await host.sync();
        return result(ansiStyle.cyan(`Saved snapshot #${String(snap.id)} (${snap.label})`));
      },
    },
    {
      name: ":revert",
      usage: ":revert <snapshot>",
      summary: "Go back to a snapshot",
      args: (_prefix, { index }) =>
        (index === 0 ? (host.network()?.snapshots ?? []) : []).map((s) => ({
          label: String(s.id),
          kind: "value",
          detail: `${s.label}, block #${String(s.blockHeight)}`,
        })),
      run: async (args) => {
        const id = Number(args);
        if (args === "" || !Number.isInteger(id)) return failure("Name a snapshot: :revert 1");
        const net = await host.session.call("revertSnapshot", [id]);
        await host.sync();
        return result(ansiStyle.yellow(`Back at snapshot #${String(id)} (block #${String(net.blockHeight)})`));
      },
    },
    {
      name: ":warp",
      usage: ":warp [seconds]",
      summary: "Move the block clock forward, an hour by default",
      run: async (args) => {
        const secs = args === "" ? 3600 : Number(args);
        if (!Number.isFinite(secs)) return failure("Seconds are a number: :warp 3600");
        const net = await host.session.call("warp", [secs]);
        await host.sync();
        return result(
          ansiStyle.cyan(
            `+${String(secs)}s, block #${String(net.blockHeight)} at ${new Date(net.blockTimeSecs * 1000).toISOString()}`,
          ),
        );
      },
    },
    {
      name: ":mine",
      usage: ":mine [blocks]",
      summary: "Mine blocks, one by default",
      run: async (args) => {
        const blocks = args === "" ? 1 : Number(args);
        if (!Number.isInteger(blocks)) return failure("Blocks are a number: :mine 10");
        const net = await host.session.call("mineBlocks", [blocks]);
        await host.sync();
        return result(`Mined ${String(blocks)}, block #${String(net.blockHeight)}`);
      },
    },
    {
      name: ":accounts",
      summary: "List the simulator's accounts and their NIGHT and DUST",
      run: () =>
        info(
          host
            .accounts()
            .map(
              (a) =>
                `${a.name === host.activeAccount() ? ansiStyle.green("●") : ansiStyle.dim("○")} ${ansiStyle.bold(a.name.padEnd(10))} ${String(a.nightBalance).padStart(10)} NIGHT  ${String(a.dustBalance).padStart(7)} DUST  ${ansiStyle.dim(`${a.coinPublicKey.slice(0, 18)}…`)}`,
            )
            .join("\n"),
        ),
    },
    {
      name: ":faucet",
      usage: ":faucet [account]",
      summary: "Give an account 100,000 NIGHT and 5,000 DUST",
      args: (_prefix, { index }) =>
        (index === 0 ? host.accounts() : []).map((a) => ({ label: a.name, kind: "variable", detail: a.label })),
      run: async (args) => {
        const funded = await host.session.call("fundAccount", [args === "" ? host.activeAccount() : args, 100_000, 5_000]);
        await host.sync();
        return result(
          ansiStyle.green(
            `${funded.name} has ${funded.nightBalance.toLocaleString()} NIGHT and ${funded.dustBalance.toLocaleString()} DUST`,
          ),
        );
      },
    },
    {
      name: ":test",
      summary: "Run the workspace's *.test.ts files",
      run: async () => {
        const suites = await host.runTests();
        const cases = suites.flatMap((s) => s.children ?? []);
        const failed = cases.filter((c) => c.status === "failed").length;
        return failed === 0
          ? result(ansiStyle.green(`PASS, ${String(cases.length)} tests`))
          : failure(`FAIL, ${String(failed)} of ${String(cases.length)} tests`);
      },
    },
    {
      name: ":reset",
      summary: "Drop every deployment and start the clock again",
      run: async () => {
        await host.session.call("resetNetwork", []);
        await host.sync();
        return result(ansiStyle.yellow("The simulator starts again."));
      },
    },
  ];
}
