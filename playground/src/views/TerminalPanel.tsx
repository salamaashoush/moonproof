import type { Playground } from "@barqjs/arc-playground";
import {
  type ShellCommand,
  Terminal,
  type TerminalBackend,
  ansi,
  createVirtualShell,
  toCrlf,
  virtualFsToShellFS,
} from "@barqjs/arc-terminal";
import type { VirtualFs } from "@barqjs/arc-workbench";
import { createMemo } from "@barqjs/core";

import type { LinuxToolchain } from "../linux/toolchain.ts";

export interface TerminalPanelProps {
  fs: VirtualFs;
  playground: Playground;
  toolchain: LinuxToolchain;
  /**
   * Optional custom backend (e.g. `@barqjs/arc-terminal`'s `createUnkernelBackend`
   * or `createSwitchableBackend`) to replace the default virtual POSIX shell.
   */
  backend?: TerminalBackend;
}

const MOONPROOF_SUBCOMMANDS = ["build", "test", "check", "audit", "profile", "help", "--version"];

function moonproofHelp(): string {
  return [
    `${ansi.bold("moonproof")} — Midnight Compact CLI (browser toolchain)`,
    "",
    `${ansi.dim("Usage:")} moonproof <command> [args]`,
    "",
    `${ansi.dim("Commands:")}`,
    `  ${ansi.cyan("build")}            Compile contracts with compactc, update bindings & simulator`,
    `  ${ansi.cyan("test")}             Run workspace *.test.ts suites against the simulator`,
    `  ${ansi.cyan("check")} [args...]  Validate moonproof.toml and Compact sources via toolchain`,
    `  ${ansi.cyan("audit")} [args...]  Run privacy audit via toolchain`,
    `  ${ansi.cyan("help")}             Show this help message`,
    `  ${ansi.cyan("--version")}        Print moonproof CLI version`,
    "",
    `${ansi.dim("Shell:")} ls, cd, cat, pwd, mkdir, rm, cp, mv, grep, find, echo, clear, help`,
  ].join("\r\n");
}

function createMoonproofCommand(
  fs: VirtualFs,
  playground: Playground,
  toolchain: LinuxToolchain,
): ShellCommand {
  return {
    description: "Moonproof Compact CLI (build, test, check, help)",
    usage: "moonproof <subcommand> [args]",
    complete: (ctx) => {
      if (ctx.args.length === 0) {
        return MOONPROOF_SUBCOMMANDS.filter((sub) => sub.startsWith(ctx.current));
      }
      return fs.files().filter((file) => file.startsWith(ctx.current));
    },
    async run(ctx) {
      const sub = ctx.args[0];
      if (!sub || sub === "help" || sub === "--help" || sub === "-h") {
        ctx.io.writeln(moonproofHelp());
        return 0;
      }

      if (sub === "build") {
        ctx.io.writeln(ansi.dim("Building Compact contracts with moonproof toolchain…"));
        try {
          const problems = (await playground.build()) ?? [];
          let errors = 0;
          for (const p of problems) {
            const loc =
              p.location === undefined
                ? ""
                : `${p.location.uri}:${String(p.location.line)}:${String(p.location.column)} `;
            const badge = p.severity === "error" ? ansi.red("error") : ansi.yellow("warning");
            ctx.io.writeln(`${badge} ${ansi.dim(loc)}${p.message}`);
            if (p.severity === "error") errors += 1;
          }
          if (errors > 0) {
            ctx.io.writeln(ansi.red(`build failed with ${String(errors)} error${errors === 1 ? "" : "s"}`));
            return 1;
          }
          ctx.io.writeln(ansi.green("build succeeded"));
          return 0;
        } catch (err) {
          ctx.io.writeln(ansi.red(`error: ${err instanceof Error ? err.message : String(err)}`));
          return 1;
        }
      }

      if (sub === "test") {
        ctx.io.writeln(ansi.dim("Running workspace tests…"));
        try {
          await playground.tests.run();
          const suites = playground.tests.tests();
          if (suites.length === 0) {
            ctx.io.writeln(ansi.dim("No test files found in workspace."));
            return 0;
          }
          let passed = 0;
          let failed = 0;
          for (const suite of suites) {
            ctx.io.writeln(ansi.bold(suite.name));
            const cases = suite.children ?? [];
            if (cases.length === 0) {
              if (suite.status === "failed") {
                failed += 1;
                ctx.io.writeln(`  ${ansi.red("FAIL")} ${suite.failure?.message ?? suite.name}`);
              } else if (suite.status === "passed") {
                passed += 1;
                ctx.io.writeln(`  ${ansi.green("PASS")} ${suite.name}`);
              }
            }
            for (const c of cases) {
              if (c.status === "passed") {
                passed += 1;
                ctx.io.writeln(`  ${ansi.green("PASS")} ${c.name}`);
              } else if (c.status === "failed") {
                failed += 1;
                ctx.io.writeln(`  ${ansi.red("FAIL")} ${c.name}${c.failure?.message ? ` — ${c.failure.message}` : ""}`);
              } else {
                ctx.io.writeln(`  ${ansi.dim((c.status ?? "pending").toUpperCase())} ${c.name}`);
              }
            }
          }
          const summary = `${String(passed)} passed, ${String(failed)} failed`;
          ctx.io.writeln(failed === 0 ? ansi.green(summary) : ansi.red(summary));
          return failed === 0 ? 0 : 1;
        } catch (err) {
          ctx.io.writeln(ansi.red(`error: ${err instanceof Error ? err.message : String(err)}`));
          return 1;
        }
      }

      if (sub === "check" || sub === "audit" || sub === "profile" || sub === "--version" || sub === "-V") {
        try {
          const res = await toolchain.exec(fs, ctx.args);
          if (res.stdout.trim() !== "") ctx.io.write(toCrlf(res.stdout));
          if (res.stderr.trim() !== "") ctx.io.write(ansi.red(toCrlf(res.stderr)));
          if (res.exitCode === 0 && res.stdout.trim() === "" && res.stderr.trim() === "") {
            ctx.io.writeln(ansi.green(`moonproof ${sub}: ok`));
          }
          return res.exitCode;
        } catch (err) {
          ctx.io.writeln(ansi.red(`error: ${err instanceof Error ? err.message : String(err)}`));
          return 1;
        }
      }

      ctx.io.writeln(ansi.red(`moonproof: unknown command "${sub}". Run "moonproof help".`));
      return 2;
    },
  };
}

export function TerminalPanel(props: TerminalPanelProps) {
  const backend = createMemo(
    () =>
      props.backend ??
      createVirtualShell({
        fs: virtualFsToShellFS(props.fs),
        host: "moonproof",
        user: "dev",
        banner: `${ansi.bold("Moonproof Terminal")} ${ansi.dim('— run "moonproof help" or POSIX commands (ls, cat, grep, …)')}`,
        commands: {
          moonproof: createMoonproofCommand(props.fs, props.playground, props.toolchain),
        },
      }),
  );

  return <Terminal flush backend={backend()} aria-label="Moonproof Terminal" />;
}
