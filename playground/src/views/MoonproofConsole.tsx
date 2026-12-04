import { Repl, type ReplHandle, type ReplOutput } from "@barqjs/arc-workbench";
import { For } from "@barqjs/core";

import { shell } from "../shell.ts";

export const ansi = {
  bold: (s: string) => `\x1b[1m${s}\x1b[22m`,
  dim: (s: string) => `\x1b[2m${s}\x1b[22m`,
  red: (s: string) => `\x1b[31m${s}\x1b[39m`,
  green: (s: string) => `\x1b[32m${s}\x1b[39m`,
  yellow: (s: string) => `\x1b[33m${s}\x1b[39m`,
  cyan: (s: string) => `\x1b[36m${s}\x1b[39m`,
};

export interface MoonproofConsoleProps {
  readonly defaultContract: string | undefined;
  readonly onSubmit: (command: string, signal: AbortSignal) => Promise<ReplOutput[]>;
  readonly handle?: (handle: ReplHandle) => void;
}

const STARTER_CHIPS = [
  ":help",
  ":audit",
  ":profile",
  ":accounts",
  ":ledger",
  ":test",
  ":codegen rust",
  ":warp 3600",
] as const;

export function MoonproofConsole(props: MoonproofConsoleProps) {
  let replHandle: ReplHandle | undefined;

  const runChip = (cmd: string) => {
    replHandle?.run(cmd);
  };

  return (
    <Repl
      flush
      toolbar={false}
      prompt="moonproof>"
      placeholder="Run :deploy, :call increment, :audit, :profile, :codegen rust, :warp 3600, :test, or :help"
      onSubmit={props.onSubmit}
      handle={(h) => {
        replHandle = h;
        props.handle?.(h);
      }}
      empty={
        <div class={shell.consoleEmpty}>
          <div style="display:flex;align-items:center;gap:10px;">
            <strong style="font-size:13px;">Moonproof Midnight Console (WASM)</strong>
            <span style="font-size:12px;color:var(--muted-foreground);">
              Zero-Docker simulator · MP001–MP005 auditor · Halo2 ZKIR profiler · 9-lang codegen
            </span>
          </div>
          <div class={shell.rowWrap}>
            <For each={STARTER_CHIPS}>
              {(chip) => (
                <button type="button" class={shell.consoleChip} onClick={() => runChip(chip)}>
                  {chip}
                </button>
              )}
            </For>
          </div>
        </div>
      }
    />
  );
}

export function formatConsoleHelp(): string {
  return [
    `${ansi.bold("Moonproof Playground Console Commands")}`,
    `  ${ansi.cyan(":deploy [contract] [argsJson]")}   Deploy a compiled contract onto the local simulator`,
    `  ${ansi.cyan(":call <circuit> [argsJson]")}      Execute a circuit on the active deployed contract`,
    `  ${ansi.cyan(":simulate <circuit> [argsJson]")}  Dry-run a circuit without mutating state`,
    `  ${ansi.cyan(":ledger [contract]")}              Inspect live decoded ledger ADT state`,
    `  ${ansi.cyan(":audit [contract]")}               Run static MP001–MP005 privacy taint analysis`,
    `  ${ansi.cyan(":profile [contract]")}             Run Halo2 ZKIR k / rows / cliff / 5D budget profiler`,
    `  ${ansi.cyan(":coverage [contract]")}            Show IR branch/assert/circuit coverage`,
    `  ${ansi.cyan(":codegen <lang> [contract]")}      Emit typed SDK (ts, rust, py, go, kt, swift, cs, rb, dart)`,
    `  ${ansi.cyan(":snapshot [label]")}               Capture a full simulator state snapshot`,
    `  ${ansi.cyan(":revert <id>")}                    Restore simulator state to snapshot #id`,
    `  ${ansi.cyan(":warp <seconds>")}                 Advance block timestamp (Time Travel)`,
    `  ${ansi.cyan(":mine [blocks]")}                  Mine N simulator blocks`,
    `  ${ansi.cyan(":accounts")}                       List Midnight dev accounts and NIGHT/DUST balances`,
    `  ${ansi.cyan(":faucet [account]")}               Credit +100,000 NIGHT / +5,000 DUST`,
    `  ${ansi.cyan(":test")}                           Run all workspace *.test.ts suites`,
    `  ${ansi.cyan(":reset")}                          Reset simulator deployments & clock`,
  ].join("\n");
}
