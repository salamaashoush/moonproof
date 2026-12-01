# CLI Reference

> Auto-generated directly from `moonproof 0.1.0` via `bun run docs:generate`. Do not edit by hand.

## Global Options & Automation

Every subcommand supports global `--json` (shorthand for `--output json`), `--color`, `-v`/`-q` verbosity levels, `--yes`, and `--no-keychain`.

| Flag / Env Var | Description |
| --- | --- |
| `--json` / `--output json` | Emit machine-readable JSON on `stdout`; diagnostics strictly on `stderr`. |
| `MOONPROOF_OUTPUT` | Default output mode (`human` or `json`). |
| `-v` / `-vv` / `-vvv` | Increase verbosity (`-vv` = circuit call traces in `moonproof test`; `-vvv` = full IR traces). |
| `-y` / `--yes` / `MOONPROOF_ASSUME_YES=1` | Skip interactive confirmations (required for non-interactive mainnet ops). |
| `MOONPROOF_WALLET_PASSWORD` | Read keystore password from env instead of TTY prompt. |
| `--no-keychain` | Bypass OS keychain read/write for the invocation. |

## Command Overview

| Command | Description |
| --- | --- |
| [`moonproof init`](#moonproof-init) | Scaffold a new moonproof project |
| [`moonproof dev`](#moonproof-dev) | Manage the local-dev container harness |
| [`moonproof prove`](#moonproof-prove) | Generate proofs locally or serve the Midnight HTTP proof-server |
| [`moonproof wallet`](#moonproof-wallet) | Create and manage wallets, accounts, balances, and transfers |
| [`moonproof network`](#moonproof-network) | Manage network presets and the active default network |
| [`moonproof faucet`](#moonproof-faucet) | Fund a wallet, account, or address (localdev genesis mint or testnet faucet) |
| [`moonproof toolchain`](#moonproof-toolchain) | Install and select pinned compactc toolchain versions |
| [`moonproof doctor`](#moonproof-doctor) | Run diagnostic checks on the local environment |
| [`moonproof config`](#moonproof-config) | Read, write, and inspect layered moonproof configuration |
| [`moonproof codegen`](#moonproof-codegen) | Emit typed contract bindings for any supported language |
| [`moonproof contract`](#moonproof-contract) | Manage, call, and read Compact contracts |
| [`moonproof build`](#moonproof-build) | Compile contracts, regenerate bindings, and build the project |
| [`moonproof check`](#moonproof-check) | Validate moonproof.toml, contract dependency graph, and static privacy rules |
| [`moonproof fmt`](#moonproof-fmt) | Format Compact (`.compact`) contracts using native `format-compact` |
| [`moonproof fixup`](#moonproof-fixup) | Migrate and format Compact contracts using native `fixup-compact` with `COMPACT_PATH` |
| [`moonproof lsp`](#moonproof-lsp) | Start the compiler-backed Compact Language Server (LSP) over stdio |
| [`moonproof mcp`](#moonproof-mcp) | Start the native Compact Model Context Protocol (MCP) server over stdio |
| [`moonproof agent`](#moonproof-agent) | Scaffold AGENTS.md, .mcp.json, and Compact Agent Skills for AI coding agents |
| [`moonproof deploy`](#moonproof-deploy) | Deploy contracts to the configured network |
| [`moonproof test`](#moonproof-test) | Run contract tests on the project's native test runner |
| [`moonproof watch`](#moonproof-watch) | Re-run a command on file changes (defaults to `moonproof build && moonproof test`) |
| [`moonproof verify`](#moonproof-verify) | Verify a deployed contract's on-chain verifier keys match the local build |
| [`moonproof profile`](#moonproof-profile) | Profile circuit ZK constraints (k/rows), 5D block-budget usage, and DUST deploy fees |
| [`moonproof audit`](#moonproof-audit) | Run static IR taint and privacy auditing on compiled Compact contracts |
| [`moonproof pkg`](#moonproof-pkg) | Manage Compact contract library dependencies via `COMPACT_PATH` and `moonproof.lock` |
| [`moonproof tx`](#moonproof-tx) | Balance, prove, submit, and look up transactions |
| [`moonproof inspect`](#moonproof-inspect) | Inspect Midnight artifacts such as proven transactions, addresses, and contracts |
| [`moonproof status`](#moonproof-status) | Show a unified dashboard of project contracts, deployments, network reachability, and wallets |
| [`moonproof console`](#moonproof-console) | Open an interactive Midnight REPL on Bun or Node with the `moonproof` module |
| [`moonproof run`](#moonproof-run) | Run a project script against the simulator or a configured network |
| [`moonproof completions`](#moonproof-completions) | Generate shell completion scripts |
| [`moonproof version`](#moonproof-version) | Print version, build, and toolchain identity |

## Contracts & Quality

### `moonproof init`

```text
Scaffold a new moonproof project

Usage: moonproof init [OPTIONS] <NAME>

Arguments:
  <NAME>
          Project name. Becomes the directory name and the `[project] name` field in moonproof.toml

Options:
      --language <LANGUAGE>
          Source language for the dApp scaffolding
          
          [default: rust]
          [possible values: rust, typescript, python, go, kotlin, swift, csharp, ruby]

  -v, --verbose...
          Increase log verbosity (-v = debug, -vv = trace + circuit call traces in `moonproof test`, -vvv = full IR execution traces)

  -q, --quiet...
          Decrease log verbosity (-q = warn, -qq = error)

      --template <TEMPLATE>
          Template variant within the chosen language. Currently only "counter" ships per language
          
          [default: counter]

      --output <output_mode>
          Output format for command results (`human` or `json`)

          Possible values:
          - human: Styled human-readable output (tables, status badges, hints)
          - json:  Machine-readable JSON on stdout; diagnostics strictly on stderr
          
          [env: MOONPROOF_OUTPUT=]
          [default: human]

      --ref <GIT_REF>
          Git ref (tag, branch, or commit) to fetch templates from. Without it (and without `--source`) the templates built into this binary are used

      --json
          Shorthand for `--output json` (applies to every subcommand)

      --source <SOURCE>
          Override the git source URL templates are fetched from. Defaults to the canonical moonproof repo on GitHub

      --color <COLOR>
          When to use ANSI colors in human output (`auto`, `always`, `never`)

          Possible values:
          - auto:   Enable color when stdout/stderr is a TTY and `NO_COLOR` is unset
          - always: Always emit ANSI color escapes
          - never:  Never emit ANSI color escapes
          
          [default: auto]

      --offline
          Skip the GitHub fetch and use the templates compiled into this CLI binary. Useful offline or in air-gapped CI

      --local-templates <LOCAL_TEMPLATES>
          Use templates from a local directory instead of GitHub or the bundled set. Path must follow `<dir>/<language>/<template>/`

      --log-format <LOG_FORMAT>
          Diagnostic log format on stderr
          
          [default: human]
          [possible values: human, json]

      --deps <DEPS>
          How to wire up the moonproof Cargo deps in the scaffolded project. `ssh` emits `ssh://git@github.com/...` URLs pinned to the commit this binary was built from. `https` emits public github URLs (combine with the scaffold's `.cargo/config.toml` so private repos resolve via the user's git auth). `local-paths` emits `path = ...` deps against a local moonproof checkout — pass `--workspace-root` or set `MOONPROOF_DEV_REPO`. Default: a debug build whose source checkout still exists uses that checkout (`local-paths`); any other build uses `ssh`

          Possible values:
          - ssh:         Emit `{ git = "ssh://git@github.com/..." }` deps. Default while the moonproof repo is private — relies on the user's ssh keys for resolution
          - https:       Emit `{ git = "https://..." }` deps. Combine with the scaffold's `.cargo/config.toml` (`net.git-fetch-with-cli = true`) so private repos resolve via the user's git auth
          - local-paths: Emit `{ path = "<workspace>/crates/<dir>" }` deps against a local moonproof checkout. For developing inside the repo
          - crates-io:   Emit crates.io version deps (`"0.1.0"` style). Use after the moonproof crates ship to crates.io. Version defaults to this CLI's `CARGO_PKG_VERSION`; override with `--deps-version`

      --no-keychain
          Bypass the OS keychain for this invocation; never read a cached unlock and never store a new one

      --workspace-root <WORKSPACE_ROOT>
          Local moonproof checkout used by `--deps local-paths`. Falls back to the `MOONPROOF_DEV_REPO` env var when omitted

  -y, --yes
          Skip every interactive confirmation prompt. Required for non-interactive automation against mainnet (where the wallet otherwise asks `[y/N]` before broadcasting). Also settable via the `MOONPROOF_ASSUME_YES=1` env var

      --deps-version <DEPS_VERSION>
          crates.io version requirement used by `--deps crates-io`. Defaults to the CLI's own `CARGO_PKG_VERSION`

  -h, --help
          Print help (see a summary with '-h')

  -V, --version
          Print version
```

### `moonproof build`

```text
Compile contracts, regenerate bindings, and build the project

Usage: moonproof build [OPTIONS]

Options:
      --contract <CONTRACT>
          Restrict to one named contract from `[contracts.*]`

  -v, --verbose...
          Increase log verbosity (-v = debug, -vv = trace + circuit call traces in `moonproof test`, -vvv = full IR execution traces)

      --no-codegen
          Skip the codegen step

  -q, --quiet...
          Decrease log verbosity (-q = warn, -qq = error)

      --no-cargo
          Skip the trailing `cargo build`

      --output <output_mode>
          Output format for command results (`human` or `json`)

          Possible values:
          - human: Styled human-readable output (tables, status badges, hints)
          - json:  Machine-readable JSON on stdout; diagnostics strictly on stderr
          
          [env: MOONPROOF_OUTPUT=]
          [default: human]

      --ir-source <IR_SOURCE>
          Where `runtime-ir.cbor` comes from: `auto` (default), `fork` (fork-compile the `.compact` source), or `lift` (lift the stock compactc output). Overrides `[toolchain] ir_source`

      --json
          Shorthand for `--output json` (applies to every subcommand)

      --color <COLOR>
          When to use ANSI colors in human output (`auto`, `always`, `never`)

          Possible values:
          - auto:   Enable color when stdout/stderr is a TTY and `NO_COLOR` is unset
          - always: Always emit ANSI color escapes
          - never:  Never emit ANSI color escapes
          
          [default: auto]

      --log-format <LOG_FORMAT>
          Diagnostic log format on stderr
          
          [default: human]
          [possible values: human, json]

      --no-keychain
          Bypass the OS keychain for this invocation; never read a cached unlock and never store a new one

  -y, --yes
          Skip every interactive confirmation prompt. Required for non-interactive automation against mainnet (where the wallet otherwise asks `[y/N]` before broadcasting). Also settable via the `MOONPROOF_ASSUME_YES=1` env var

  -h, --help
          Print help (see a summary with '-h')

  -V, --version
          Print version
```

### `moonproof test`

```text
Run contract tests on the project's native test runner

Usage: moonproof test [OPTIONS] [FILTER] [-- <PASSTHROUGH>...]

Arguments:
  [FILTER]
          Run only the tests whose name matches: a regular expression over the test's title for TypeScript tests, the language test command's own filter otherwise

  [PASSTHROUGH]...
          Forwarded to the test runner (anything after `--`). Lets callers pass cargo-test-specific args without moonproof re-implementing them: `moonproof test -- --nocapture`

Options:
      --integration
          Spin up the bollard sandbox before running tests, run `cargo test -- --ignored` (the harness-required tests gated behind `#[ignore]`), then tear the sandbox down. Mirrors `anchor test`'s auto-validator and `aztec test`'s sandbox boot

  -v, --verbose...
          Increase log verbosity (-v = debug, -vv = trace + circuit call traces in `moonproof test`, -vvv = full IR execution traces)

      --coverage
          Run `cargo llvm-cov` instead of `cargo test`. Requires the `cargo-llvm-cov` binary on PATH; surface a helpful install hint when it's missing

  -q, --quiet...
          Decrease log verbosity (-q = warn, -qq = error)

      --output <output_mode>
          Output format for command results (`human` or `json`)

          Possible values:
          - human: Styled human-readable output (tables, status badges, hints)
          - json:  Machine-readable JSON on stdout; diagnostics strictly on stderr
          
          [env: MOONPROOF_OUTPUT=]
          [default: human]

      --watch
          Re-run on file changes (`.compact`, `runtime-ir.cbor`, `manifest.toml`, `*.rs`, `Cargo.toml`). Same notify-rs machinery `moonproof codegen --watch` uses; 300ms debounce

      --fuzz <FUZZ_RUNS>
          Set the `MOONPROOF_FUZZ_RUNS` env var for the cargo invocation. Tests that opt into the simulator's `fuzz()` cheatcode can read this to scale per-iteration runs (defaults to whatever the test code passes — 64 in `FuzzConfig::default()`)

      --json
          Shorthand for `--output json` (applies to every subcommand)

      --color <COLOR>
          When to use ANSI colors in human output (`auto`, `always`, `never`)

          Possible values:
          - auto:   Enable color when stdout/stderr is a TTY and `NO_COLOR` is unset
          - always: Always emit ANSI color escapes
          - never:  Never emit ANSI color escapes
          
          [default: auto]

      --no-build
          Skip the implicit `moonproof build` preflight (compactc + codegen). Useful when the contracts are known fresh and the caller only changed test code

  -j, --workers <WORKERS>
          How many test files run at once (TypeScript tests)

      --log-format <LOG_FORMAT>
          Diagnostic log format on stderr
          
          [default: human]
          [possible values: human, json]

      --no-keychain
          Bypass the OS keychain for this invocation; never read a cached unlock and never store a new one

      --reporter <REPORTER>
          A reporter, as the runner names it: `junit` or `dots` on bun test (junit with `-- --reporter-outfile=<file>`), `dot`, `json`, `junit`, `tap` and the rest on vitest. Repeatable

      --retries <RETRIES>
          Retry a failing test this many times (TypeScript tests)

  -y, --yes
          Skip every interactive confirmation prompt. Required for non-interactive automation against mainnet (where the wallet otherwise asks `[y/N]` before broadcasting). Also settable via the `MOONPROOF_ASSUME_YES=1` env var

      --shard <SHARD>
          Run one shard of the suite, `X/N` (TypeScript tests)

  -u, --update-snapshots
          Rewrite snapshot baselines (TypeScript tests)

      --chain <CHAIN>
          The chain TypeScript tests run on: `simulator`, the default, or a configured network such as `localdev`; sets `use.chainKind`

      --wallet <WALLET>
          The wallet that signs on a network chain (TypeScript tests). Defaults to `[wallet] default_wallet`

      --runtime <RUNTIME>
          The JavaScript runtime TypeScript tests run on: `bun` or `node`. Defaults to `MOONPROOF_JS_RUNTIME`, else Bun when installed, else Node (with vitest)

      --trace
          Print per-circuit simulator execution traces (`MOONPROOF_TRACE=1`)

      --coverage-format <COVERAGE_FORMAT>
          Output format for `--coverage` (`table`, `json`, or `lcov`)
          
          [default: table]
          [possible values: table, json, lcov]

      --coverage-min <COVERAGE_MIN>
          Minimum exported-circuit coverage percentage (`0..=100`) required when `--coverage` is set; exits non-zero if below threshold

      --privacy-audit[=<PRIVACY_AUDIT>]
          Audit simulator runs for witness values appearing in on-chain public transcripts (`--privacy-audit` / `--privacy-audit=fail` fails on leaks; `--privacy-audit=report` aggregates findings without failing)
          
          [possible values: fail, report]

  -h, --help
          Print help (see a summary with '-h')

  -V, --version
          Print version
```

### `moonproof check`

```text
Validate moonproof.toml, contract dependency graph, and static privacy rules

Usage: moonproof check [OPTIONS]

Options:
      --no-audit
          Skip static privacy auditing (validate config and contract graph only)

  -v, --verbose...
          Increase log verbosity (-v = debug, -vv = trace + circuit call traces in `moonproof test`, -vvv = full IR execution traces)

      --fail-on <FAIL_ON>
          Minimum privacy finding severity that fails the check (`high`, `medium`, `low`, `none`). Defaults to `[audit] fail_on` or `high`
          
          [possible values: high, medium, low, none]

  -q, --quiet...
          Decrease log verbosity (-q = warn, -qq = error)

      --output <output_mode>
          Output format for command results (`human` or `json`)

          Possible values:
          - human: Styled human-readable output (tables, status badges, hints)
          - json:  Machine-readable JSON on stdout; diagnostics strictly on stderr
          
          [env: MOONPROOF_OUTPUT=]
          [default: human]

      --taint-args
          Also treat exported circuit arguments as taint sources during privacy auditing

      --json
          Shorthand for `--output json` (applies to every subcommand)

      --color <COLOR>
          When to use ANSI colors in human output (`auto`, `always`, `never`)

          Possible values:
          - auto:   Enable color when stdout/stderr is a TTY and `NO_COLOR` is unset
          - always: Always emit ANSI color escapes
          - never:  Never emit ANSI color escapes
          
          [default: auto]

      --log-format <LOG_FORMAT>
          Diagnostic log format on stderr
          
          [default: human]
          [possible values: human, json]

      --no-keychain
          Bypass the OS keychain for this invocation; never read a cached unlock and never store a new one

  -y, --yes
          Skip every interactive confirmation prompt. Required for non-interactive automation against mainnet (where the wallet otherwise asks `[y/N]` before broadcasting). Also settable via the `MOONPROOF_ASSUME_YES=1` env var

  -h, --help
          Print help (see a summary with '-h')

  -V, --version
          Print version
```

### `moonproof fmt`

```text
Format Compact (`.compact`) contracts using native `format-compact`

Usage: moonproof fmt [OPTIONS] [PATHS]...

Arguments:
  [PATHS]...
          Compact `.compact` files or directories to format (defaults to project contracts)

Options:
      --check
          Check formatting without modifying files (exits non-zero if any file would change)

  -v, --verbose...
          Increase log verbosity (-v = debug, -vv = trace + circuit call traces in `moonproof test`, -vvv = full IR execution traces)

      --diff
          Print a line-level diff for any file that differs from canonical formatting

  -q, --quiet...
          Decrease log verbosity (-q = warn, -qq = error)

      --line-length <LINE_LENGTH>
          Target line length forwarded to `format-compact --line-length` (default: 100)

      --output <output_mode>
          Output format for command results (`human` or `json`)

          Possible values:
          - human: Styled human-readable output (tables, status badges, hints)
          - json:  Machine-readable JSON on stdout; diagnostics strictly on stderr
          
          [env: MOONPROOF_OUTPUT=]
          [default: human]

      --json
          Shorthand for `--output json` (applies to every subcommand)

      --stdin
          Read Compact source from stdin and print formatted output to stdout

      --color <COLOR>
          When to use ANSI colors in human output (`auto`, `always`, `never`)

          Possible values:
          - auto:   Enable color when stdout/stderr is a TTY and `NO_COLOR` is unset
          - always: Always emit ANSI color escapes
          - never:  Never emit ANSI color escapes
          
          [default: auto]

      --log-format <LOG_FORMAT>
          Diagnostic log format on stderr
          
          [default: human]
          [possible values: human, json]

      --no-keychain
          Bypass the OS keychain for this invocation; never read a cached unlock and never store a new one

  -y, --yes
          Skip every interactive confirmation prompt. Required for non-interactive automation against mainnet (where the wallet otherwise asks `[y/N]` before broadcasting). Also settable via the `MOONPROOF_ASSUME_YES=1` env var

  -h, --help
          Print help (see a summary with '-h')

  -V, --version
          Print version
```

### `moonproof fixup`

```text
Migrate and format Compact contracts using native `fixup-compact` with `COMPACT_PATH`

Usage: moonproof fixup [OPTIONS] [PATHS]...

Arguments:
  [PATHS]...
          Compact `.compact` files or directories to migrate (defaults to project contracts)

Options:
      --check
          Check whether migration changes are needed without modifying files

  -v, --verbose...
          Increase log verbosity (-v = debug, -vv = trace + circuit call traces in `moonproof test`, -vvv = full IR execution traces)

      --diff
          Print a line-level diff for any file that would be updated

  -q, --quiet...
          Decrease log verbosity (-q = warn, -qq = error)

      --output <output_mode>
          Output format for command results (`human` or `json`)

          Possible values:
          - human: Styled human-readable output (tables, status badges, hints)
          - json:  Machine-readable JSON on stdout; diagnostics strictly on stderr
          
          [env: MOONPROOF_OUTPUT=]
          [default: human]

      --update-uint-ranges
          Forward `--update-Uint-ranges` to `fixup-compact`

      --json
          Shorthand for `--output json` (applies to every subcommand)

      --line-length <LINE_LENGTH>
          Target line length forwarded to `fixup-compact --line-length` (default: 100)

      --color <COLOR>
          When to use ANSI colors in human output (`auto`, `always`, `never`)

          Possible values:
          - auto:   Enable color when stdout/stderr is a TTY and `NO_COLOR` is unset
          - always: Always emit ANSI color escapes
          - never:  Never emit ANSI color escapes
          
          [default: auto]

      --log-format <LOG_FORMAT>
          Diagnostic log format on stderr
          
          [default: human]
          [possible values: human, json]

      --no-keychain
          Bypass the OS keychain for this invocation; never read a cached unlock and never store a new one

  -y, --yes
          Skip every interactive confirmation prompt. Required for non-interactive automation against mainnet (where the wallet otherwise asks `[y/N]` before broadcasting). Also settable via the `MOONPROOF_ASSUME_YES=1` env var

  -h, --help
          Print help (see a summary with '-h')

  -V, --version
          Print version
```

### `moonproof audit`

```text
Run static IR taint and privacy auditing on compiled Compact contracts

Usage: moonproof audit [OPTIONS]

Options:
  -c, --contract <CONTRACTS>
          Contract name(s) from `[contracts.*]` to audit (defaults to all)

  -v, --verbose...
          Increase log verbosity (-v = debug, -vv = trace + circuit call traces in `moonproof test`, -vvv = full IR execution traces)

      --dir <DIR>
          Audit a standalone compiled contract directory (supports both `runtime-ir.cbor` and stock `contract/index.js` via the lifter)

  -q, --quiet...
          Decrease log verbosity (-q = warn, -qq = error)

      --format <FORMAT>
          Output format (`human`, `json`, or `sarif`)
          
          [default: human]
          [possible values: human, json, sarif]

      --output <output_mode>
          Output format for command results (`human` or `json`)

          Possible values:
          - human: Styled human-readable output (tables, status badges, hints)
          - json:  Machine-readable JSON on stdout; diagnostics strictly on stderr
          
          [env: MOONPROOF_OUTPUT=]
          [default: human]

      --json
          Shorthand for `--output json` (applies to every subcommand)

  -o, --out <OUT>
          Write the rendered report to a file in addition to stdout

      --color <COLOR>
          When to use ANSI colors in human output (`auto`, `always`, `never`)

          Possible values:
          - auto:   Enable color when stdout/stderr is a TTY and `NO_COLOR` is unset
          - always: Always emit ANSI color escapes
          - never:  Never emit ANSI color escapes
          
          [default: auto]

      --fail-on <FAIL_ON>
          Fail with non-zero exit code on findings at or above this severity (`high`, `medium`, `low`, `none`). Defaults to `[audit] fail_on` or `high`
          
          [possible values: high, medium, low, none]

      --log-format <LOG_FORMAT>
          Diagnostic log format on stderr
          
          [default: human]
          [possible values: human, json]

      --taint-args
          Also treat exported circuit arguments as private taint sources (`arg:<name>`)

      --allow <ALLOW>
          Allowlist pattern suppressing an expected disclosure (repeatable; merged with `[audit] allow` in `moonproof.toml`)

      --no-keychain
          Bypass the OS keychain for this invocation; never read a cached unlock and never store a new one

      --ir-source <IR_SOURCE>
          Force lifting from stock `contract/index.js` even if `runtime-ir.cbor` exists

  -y, --yes
          Skip every interactive confirmation prompt. Required for non-interactive automation against mainnet (where the wallet otherwise asks `[y/N]` before broadcasting). Also settable via the `MOONPROOF_ASSUME_YES=1` env var

  -h, --help
          Print help (see a summary with '-h')

  -V, --version
          Print version
```

### `moonproof profile`

```text
Profile circuit ZK constraints (k/rows), 5D block-budget usage, and DUST deploy fees

Usage: moonproof profile [OPTIONS]

Options:
  -c, --contract <CONTRACTS>
          Contract name(s) from `[contracts.*]` to profile (defaults to all)

  -v, --verbose...
          Increase log verbosity (-v = debug, -vv = trace + circuit call traces in `moonproof test`, -vvv = full IR execution traces)

      --dir <DIR>
          Profile a standalone compiled contract output directory instead of reading `moonproof.toml`

  -q, --quiet...
          Decrease log verbosity (-q = warn, -qq = error)

      --file <FILE>
          Path to the profile baseline file to write or compare against
          
          [default: .moonproof-profile]

      --output <output_mode>
          Output format for command results (`human` or `json`)

          Possible values:
          - human: Styled human-readable output (tables, status badges, hints)
          - json:  Machine-readable JSON on stdout; diagnostics strictly on stderr
          
          [env: MOONPROOF_OUTPUT=]
          [default: human]

      --json
          Shorthand for `--output json` (applies to every subcommand)

      --opcodes
          Include per-opcode ZKIR instruction histograms from `.zkir` JSON files

      --color <COLOR>
          When to use ANSI colors in human output (`auto`, `always`, `never`)

          Possible values:
          - auto:   Enable color when stdout/stderr is a TTY and `NO_COLOR` is unset
          - always: Always emit ANSI color escapes
          - never:  Never emit ANSI color escapes
          
          [default: auto]

      --network <NETWORK>
          Price against live network `LedgerParameters` fetched from the network's indexer instead of deterministic offline `INITIAL_PARAMETERS`

      --log-format <LOG_FORMAT>
          Diagnostic log format on stderr
          
          [default: human]
          [possible values: human, json]

      --max-tx-bytes <MAX_TX_BYTES>
          Optional tighter per-transaction byte cap for incremental-deploy planning

      --diff
          Compare the current build against the committed profile baseline without overwriting it

      --no-keychain
          Bypass the OS keychain for this invocation; never read a cached unlock and never store a new one

      --check
          CI regression gate: compare against the profile baseline and exit non-zero on regressions

  -y, --yes
          Skip every interactive confirmation prompt. Required for non-interactive automation against mainnet (where the wallet otherwise asks `[y/N]` before broadcasting). Also settable via the `MOONPROOF_ASSUME_YES=1` env var

      --max-row-growth-pct <MAX_ROW_GROWTH_PCT>
          Maximum allowed circuit row growth percentage for `--check` (default: `0`)
          
          [default: 0]

      --max-dust-growth-pct <MAX_DUST_GROWTH_PCT>
          Maximum allowed deploy DUST fee growth percentage for `--check` (unlimited if omitted)

      --allow-k-increase
          Allow Halo2 `k` increases under `--check`

      --allow-pass-increase
          Allow deploy transaction / maintenance pass increases under `--check`

  -h, --help
          Print help (see a summary with '-h')

  -V, --version
          Print version
```

### `moonproof deploy`

```text
Deploy contracts to the configured network

Usage: moonproof deploy [OPTIONS] [CONTRACTS]...

Arguments:
  [CONTRACTS]...
          Names of the contracts to deploy.  When empty, every contract in `[contracts.*]` is considered

Options:
      --network <NETWORK>
          Network preset name from `[networks.<name>]` (defaults to `default_network`)

  -v, --verbose...
          Increase log verbosity (-v = debug, -vv = trace + circuit call traces in `moonproof test`, -vvv = full IR execution traces)

  -q, --quiet...
          Decrease log verbosity (-q = warn, -qq = error)

      --wallet <KEYSTORE>
          Wallet to use for the deployer signing keys.  Defaults to `[wallet] default_wallet`

      --force
          Re-deploy even when the local cache + on-chain state agree. Also overrides the reconciliation check: a diverged `plan_hash` in the journal aborts the deploy unless `--force` is passed

      --output <output_mode>
          Output format for command results (`human` or `json`)

          Possible values:
          - human: Styled human-readable output (tables, status badges, hints)
          - json:  Machine-readable JSON on stdout; diagnostics strictly on stderr
          
          [env: MOONPROOF_OUTPUT=]
          [default: human]

      --json
          Shorthand for `--output json` (applies to every subcommand)

      --wait <WAIT>
          How long to wait per submission. Submission wait-stage. Defaults to the network-appropriate stage when omitted: `finalized` for fund-class networks (mainnet, preprod), `in-block` for everything else
          
          [possible values: submitted, in-block, finalized]

      --color <COLOR>
          When to use ANSI colors in human output (`auto`, `always`, `never`)

          Possible values:
          - auto:   Enable color when stdout/stderr is a TTY and `NO_COLOR` is unset
          - always: Always emit ANSI color escapes
          - never:  Never emit ANSI color escapes
          
          [default: auto]

      --dry-run
          Skip the actual submission — print the plan only

      --log-format <LOG_FORMAT>
          Diagnostic log format on stderr
          
          [default: human]
          [possible values: human, json]

      --plan
          Emit the typed deploy plan as JSON (one object per contract). Stronger form of `--dry-run` aimed at CI gating: walks every per-contract input, computes `plan_hash` + `cache_state`, exits without touching the network

      --no-keychain
          Bypass the OS keychain for this invocation; never read a cached unlock and never store a new one

      --resume
          Continue an interrupted multi-contract deploy. Skips contracts whose journal state is `completed`; retries `failed` and `in-flight`. Errors when a recorded `plan_hash` no longer matches the current build (suggesting `--force`)

      --incremental
          Deploy a contract too large for one transaction across several: the ledger + a subset of circuits in the deploy, then the remaining circuits via maintenance transactions. Without this flag, a deploy that would exceed the per-transaction limits (the ledger's byte limit, and the node's share of the block limits as the ledger's cost model prices it) is rejected up front with a hint to re-run with `--incremental`

  -y, --yes
          Skip every interactive confirmation prompt. Required for non-interactive automation against mainnet (where the wallet otherwise asks `[y/N]` before broadcasting). Also settable via the `MOONPROOF_ASSUME_YES=1` env var

      --max-tx-bytes <MAX_TX_BYTES>
          A per-transaction byte cap tighter than the ledger's and the node's, which always apply: the incremental planner packs under it, and a single-shot deploy over it gets the oversize hint

      --build
          Compile each target's `.compact` source before deploying (the `compactc` step of `moonproof build`), refreshing `runtime-ir.cbor` + `keys/` when stale. Uses whatever compactc is reachable: the runtime-ir fork emits `runtime-ir.cbor` directly, the upstream compactc's output is lifted. See `--ir-source`

      --ir-source <IR_SOURCE>
          With `--build`, where `runtime-ir.cbor` comes from: `auto` (default), `fork` (fork-compile the `.compact` source), or `lift` (lift the stock compactc output). Overrides `[toolchain] ir_source`

  -h, --help
          Print help (see a summary with '-h')

  -V, --version
          Print version
```

### `moonproof verify`

```text
Verify a deployed contract's on-chain verifier keys match the local build

Usage: moonproof verify [OPTIONS] [CONTRACTS]...

Arguments:
  [CONTRACTS]...
          Names of contracts to verify.  When empty, every contract in `[contracts.*]` with a deployment-cache entry is verified

Options:
      --address <ADDRESS>
          Override the contract address (defaults to `.moonproof/deployments/<network>.toml` for the contract)

  -v, --verbose...
          Increase log verbosity (-v = debug, -vv = trace + circuit call traces in `moonproof test`, -vvv = full IR execution traces)

      --network <NETWORK>
          Network preset name from `[networks.<name>]`. Defaults to `default_network`

  -q, --quiet...
          Decrease log verbosity (-q = warn, -qq = error)

      --output <output_mode>
          Output format for command results (`human` or `json`)

          Possible values:
          - human: Styled human-readable output (tables, status badges, hints)
          - json:  Machine-readable JSON on stdout; diagnostics strictly on stderr
          
          [env: MOONPROOF_OUTPUT=]
          [default: human]

      --json
          Shorthand for `--output json` (applies to every subcommand)

      --color <COLOR>
          When to use ANSI colors in human output (`auto`, `always`, `never`)

          Possible values:
          - auto:   Enable color when stdout/stderr is a TTY and `NO_COLOR` is unset
          - always: Always emit ANSI color escapes
          - never:  Never emit ANSI color escapes
          
          [default: auto]

      --log-format <LOG_FORMAT>
          Diagnostic log format on stderr
          
          [default: human]
          [possible values: human, json]

      --no-keychain
          Bypass the OS keychain for this invocation; never read a cached unlock and never store a new one

  -y, --yes
          Skip every interactive confirmation prompt. Required for non-interactive automation against mainnet (where the wallet otherwise asks `[y/N]` before broadcasting). Also settable via the `MOONPROOF_ASSUME_YES=1` env var

  -h, --help
          Print help (see a summary with '-h')

  -V, --version
          Print version
```

### `moonproof contract`

```text
Manage, call, and read Compact contracts

Usage: moonproof contract [OPTIONS] <COMMAND>

Commands:
  new   Scaffold a new `.compact` source + register it in moonproof.toml
  call  Call a circuit on a deployed contract
  read  Read a ledger field from a deployed contract
  list  List contracts cached at `.moonproof/deployments/<network>.toml`
  env   Export deployed contract addresses as `.env` lines, `export` lines, or JSON

Options:
  -v, --verbose...
          Increase log verbosity (-v = debug, -vv = trace + circuit call traces in `moonproof test`, -vvv = full IR execution traces)

  -q, --quiet...
          Decrease log verbosity (-q = warn, -qq = error)

      --output <output_mode>
          Output format for command results (`human` or `json`)

          Possible values:
          - human: Styled human-readable output (tables, status badges, hints)
          - json:  Machine-readable JSON on stdout; diagnostics strictly on stderr
          
          [env: MOONPROOF_OUTPUT=]
          [default: human]

      --json
          Shorthand for `--output json` (applies to every subcommand)

      --color <COLOR>
          When to use ANSI colors in human output (`auto`, `always`, `never`)

          Possible values:
          - auto:   Enable color when stdout/stderr is a TTY and `NO_COLOR` is unset
          - always: Always emit ANSI color escapes
          - never:  Never emit ANSI color escapes
          
          [default: auto]

      --log-format <LOG_FORMAT>
          Diagnostic log format on stderr
          
          [default: human]
          [possible values: human, json]

      --no-keychain
          Bypass the OS keychain for this invocation; never read a cached unlock and never store a new one

  -y, --yes
          Skip every interactive confirmation prompt. Required for non-interactive automation against mainnet (where the wallet otherwise asks `[y/N]` before broadcasting). Also settable via the `MOONPROOF_ASSUME_YES=1` env var

  -h, --help
          Print help (see a summary with '-h')

  -V, --version
          Print version
```

#### Subcommands

##### `moonproof contract new`

```text
Scaffold a new `.compact` source + register it in moonproof.toml

Usage: moonproof contract new [OPTIONS] <NAME>

Arguments:
  <NAME>
          Contract identifier — also the `[contracts.<name>]` key

Options:
      --template <TEMPLATE>
          Built-in template ID or path to a local file / HTTPS URL
          
          [default: counter]

  -v, --verbose...
          Increase log verbosity (-v = debug, -vv = trace + circuit call traces in `moonproof test`, -vvv = full IR execution traces)

      --no-compile
          Skip the first compactc + codegen + `cargo check` pass

  -q, --quiet...
          Decrease log verbosity (-q = warn, -qq = error)

      --output <output_mode>
          Output format for command results (`human` or `json`)

          Possible values:
          - human: Styled human-readable output (tables, status badges, hints)
          - json:  Machine-readable JSON on stdout; diagnostics strictly on stderr
          
          [env: MOONPROOF_OUTPUT=]
          [default: human]

      --json
          Shorthand for `--output json` (applies to every subcommand)

      --color <COLOR>
          When to use ANSI colors in human output (`auto`, `always`, `never`)

          Possible values:
          - auto:   Enable color when stdout/stderr is a TTY and `NO_COLOR` is unset
          - always: Always emit ANSI color escapes
          - never:  Never emit ANSI color escapes
          
          [default: auto]

      --log-format <LOG_FORMAT>
          Diagnostic log format on stderr
          
          [default: human]
          [possible values: human, json]

      --no-keychain
          Bypass the OS keychain for this invocation; never read a cached unlock and never store a new one

  -y, --yes
          Skip every interactive confirmation prompt. Required for non-interactive automation against mainnet (where the wallet otherwise asks `[y/N]` before broadcasting). Also settable via the `MOONPROOF_ASSUME_YES=1` env var

  -h, --help
          Print help (see a summary with '-h')

  -V, --version
          Print version
```

##### `moonproof contract call`

```text
Call a circuit on a deployed contract

Usage: moonproof contract call [OPTIONS] <NAME> <CIRCUIT> [ARGS]...

Arguments:
  <NAME>
          Contract name (key in `[contracts.*]`)

  <CIRCUIT>
          Circuit name (must be exported + provable)

  [ARGS]...
          Positional circuit arguments.  Each value is parsed against the IR's `TypeDescriptor` for that position — Boolean accepts `true`/`false`/`1`/`0`, Uint accepts `100k` / `1.5M` / `0xff` / `1_000`, Bytes/Field accept hex (with or without a `0x` prefix), Vector accepts JSON arrays or comma-separated lists, Struct/Tuple accept JSON literals, Enum accepts the variant name.  Sentinels (`@wallet`, `@contract:<name>`, `@now`, `@nonce`, `@domain:<label>`, …) resolve at call time

Options:
      --field <FIELDS>
          `--field <path>=<value>` — override or fill in a struct field (nested via `.`).  Repeatable.  Useful when the surrounding arg is a struct and only some fields need a sentinel

  -v, --verbose...
          Increase log verbosity (-v = debug, -vv = trace + circuit call traces in `moonproof test`, -vvv = full IR execution traces)

  -q, --quiet...
          Decrease log verbosity (-q = warn, -qq = error)

      --show-signature
          `--show-signature` — print the typed signature derived from the IR and exit without submitting a transaction

      --output <output_mode>
          Output format for command results (`human` or `json`)

          Possible values:
          - human: Styled human-readable output (tables, status badges, hints)
          - json:  Machine-readable JSON on stdout; diagnostics strictly on stderr
          
          [env: MOONPROOF_OUTPUT=]
          [default: human]

      --witness <WITNESSES>
          `--witness <name>=<value>` — supply a constant return value for the named witness.  Repeatable; covers "witness reads private state, doesn't mutate it"

      --json
          Shorthand for `--output json` (applies to every subcommand)

      --witnesses-script <WITNESSES_SCRIPT>
          `--witnesses-script <path>` — child-process witness backend speaking JSON-line stdio (one request per call on stdin, one response on stdout).  Any executable that can read/write JSON lines works (Python, Node, Bash, compiled Go, etc.)

      --color <COLOR>
          When to use ANSI colors in human output (`auto`, `always`, `never`)

          Possible values:
          - auto:   Enable color when stdout/stderr is a TTY and `NO_COLOR` is unset
          - always: Always emit ANSI color escapes
          - never:  Never emit ANSI color escapes
          
          [default: auto]

      --private-state <PRIVATE_STATE>
          `--private-state <json>` — initial private state passed into the call (default `null`)

      --coin <COIN>
          `--coin <index>` — pick the live shielded coin at the given `mt_index`-tracked position; populates a `QualifiedShieldedCoinInfo`-shaped argument from the wallet's shielded state

      --log-format <LOG_FORMAT>
          Diagnostic log format on stderr
          
          [default: human]
          [possible values: human, json]

      --coin-color <COIN_COLOR>
          `--coin-color <NIGHT|hex>` / `--coin-token <hex>` — token type for the coin descriptor.  Used both to filter `--coin` matches and to specify the deposit color for fresh `ShieldedCoinInfo` args

      --no-keychain
          Bypass the OS keychain for this invocation; never read a cached unlock and never store a new one

      --coin-token <COIN_TOKEN>
          Alias for `--coin-color`

  -y, --yes
          Skip every interactive confirmation prompt. Required for non-interactive automation against mainnet (where the wallet otherwise asks `[y/N]` before broadcasting). Also settable via the `MOONPROOF_ASSUME_YES=1` env var

      --coin-value <COIN_VALUE>
          `--coin-value <amount>` — value used when assembling a fresh `ShieldedCoinInfo` deposit descriptor.  Accepts the same `100k` / `1.5M` / `0xff` styles as Uint args

      --include-spent
          `--include-spent` — allow `--coin <index>` to point at a known-spent coin; useful for testing rejection paths

      --recipient <RECIPIENT>
          `--recipient <bech32>` — bech32 shielded address used for circuits with a `ZswapCoinPublicKey`-shaped recipient argument.  Decodes to the underlying coin pubkey bytes

      --address <ADDRESS>
          Override the contract address (defaults to the deployment cache entry for this contract on `--network`)

      --network <NETWORK>
          Network preset

      --wallet <KEYSTORE>
          Wallet name

      --wait <WAIT>
          How long to wait for the call tx. Submission wait-stage. Defaults to the network-appropriate stage when omitted: `finalized` for fund-class networks (mainnet, preprod), `in-block` for everything else
          
          [possible values: submitted, in-block, finalized]

      --emit-unproven-tx <EMIT_UNPROVEN_TX>
          Build the unproven transaction and stop. Does not prove, balance, or submit. Implies `--no-submit`. The output file gets the tagged-serialized `UnprovenTx` bytes — feed it to `moonproof prove tx --in <file>` (or any Midnight proof-server) to generate the proof externally

      --emit-proven-tx <EMIT_PROVEN_TX>
          Build + prove and stop before fee-balancing. Output is the tagged-serialized `ProvenTx`

      --emit-tx <EMIT_TX>
          Build + prove + balance and stop before submission. Output is the tagged-serialized `FinalizedTx` — the exact bytes the node would have received. Useful for offline signing flows or handing the prepared tx to a separate node operator

      --no-submit
          Skip submission to the chain. When combined with one of the `--emit-*` flags, the pipeline runs only as far as the chosen emit demands. Without an emit flag this still runs the full build + prove + balance pipeline (useful for timing)

  -h, --help
          Print help (see a summary with '-h')

  -V, --version
          Print version
```

##### `moonproof contract read`

```text
Read a ledger field from a deployed contract

Usage: moonproof contract read [OPTIONS] <NAME> <FIELD>

Arguments:
  <NAME>
          Contract name

  <FIELD>
          Ledger field name

Options:
      --address <ADDRESS>
          Override the contract address (defaults to deployment cache)

  -v, --verbose...
          Increase log verbosity (-v = debug, -vv = trace + circuit call traces in `moonproof test`, -vvv = full IR execution traces)

      --network <NETWORK>
          Network preset

  -q, --quiet...
          Decrease log verbosity (-q = warn, -qq = error)

      --output <output_mode>
          Output format for command results (`human` or `json`)

          Possible values:
          - human: Styled human-readable output (tables, status badges, hints)
          - json:  Machine-readable JSON on stdout; diagnostics strictly on stderr
          
          [env: MOONPROOF_OUTPUT=]
          [default: human]

      --json
          Shorthand for `--output json` (applies to every subcommand)

      --color <COLOR>
          When to use ANSI colors in human output (`auto`, `always`, `never`)

          Possible values:
          - auto:   Enable color when stdout/stderr is a TTY and `NO_COLOR` is unset
          - always: Always emit ANSI color escapes
          - never:  Never emit ANSI color escapes
          
          [default: auto]

      --log-format <LOG_FORMAT>
          Diagnostic log format on stderr
          
          [default: human]
          [possible values: human, json]

      --no-keychain
          Bypass the OS keychain for this invocation; never read a cached unlock and never store a new one

  -y, --yes
          Skip every interactive confirmation prompt. Required for non-interactive automation against mainnet (where the wallet otherwise asks `[y/N]` before broadcasting). Also settable via the `MOONPROOF_ASSUME_YES=1` env var

  -h, --help
          Print help (see a summary with '-h')

  -V, --version
          Print version
```

##### `moonproof contract list`

```text
List contracts cached at `.moonproof/deployments/<network>.toml`

Usage: moonproof contract list [OPTIONS]

Options:
      --network <NETWORK>
          Network preset (defaults to `default_network`)

  -v, --verbose...
          Increase log verbosity (-v = debug, -vv = trace + circuit call traces in `moonproof test`, -vvv = full IR execution traces)

  -q, --quiet...
          Decrease log verbosity (-q = warn, -qq = error)

      --output <output_mode>
          Output format for command results (`human` or `json`)

          Possible values:
          - human: Styled human-readable output (tables, status badges, hints)
          - json:  Machine-readable JSON on stdout; diagnostics strictly on stderr
          
          [env: MOONPROOF_OUTPUT=]
          [default: human]

      --json
          Shorthand for `--output json` (applies to every subcommand)

      --color <COLOR>
          When to use ANSI colors in human output (`auto`, `always`, `never`)

          Possible values:
          - auto:   Enable color when stdout/stderr is a TTY and `NO_COLOR` is unset
          - always: Always emit ANSI color escapes
          - never:  Never emit ANSI color escapes
          
          [default: auto]

      --log-format <LOG_FORMAT>
          Diagnostic log format on stderr
          
          [default: human]
          [possible values: human, json]

      --no-keychain
          Bypass the OS keychain for this invocation; never read a cached unlock and never store a new one

  -y, --yes
          Skip every interactive confirmation prompt. Required for non-interactive automation against mainnet (where the wallet otherwise asks `[y/N]` before broadcasting). Also settable via the `MOONPROOF_ASSUME_YES=1` env var

  -h, --help
          Print help (see a summary with '-h')

  -V, --version
          Print version
```

##### `moonproof contract env`

```text
Export deployed contract addresses as `.env` lines, `export` lines, or JSON

Usage: moonproof contract env [OPTIONS]

Options:
      --network <NETWORK>
          Network preset (defaults to `default_network`)

  -v, --verbose...
          Increase log verbosity (-v = debug, -vv = trace + circuit call traces in `moonproof test`, -vvv = full IR execution traces)

      --export
          Prefix each line with `export ` for shell evaluation (`eval "$(moonproof contract env --export)"`)

  -q, --quiet...
          Decrease log verbosity (-q = warn, -qq = error)

      --output <output_mode>
          Output format for command results (`human` or `json`)

          Possible values:
          - human: Styled human-readable output (tables, status badges, hints)
          - json:  Machine-readable JSON on stdout; diagnostics strictly on stderr
          
          [env: MOONPROOF_OUTPUT=]
          [default: human]

      --write <WRITE>
          Write the generated environment lines directly to a file (e.g. `.env.midnight`)

      --json
          Shorthand for `--output json` (applies to every subcommand)

      --color <COLOR>
          When to use ANSI colors in human output (`auto`, `always`, `never`)

          Possible values:
          - auto:   Enable color when stdout/stderr is a TTY and `NO_COLOR` is unset
          - always: Always emit ANSI color escapes
          - never:  Never emit ANSI color escapes
          
          [default: auto]

      --log-format <LOG_FORMAT>
          Diagnostic log format on stderr
          
          [default: human]
          [possible values: human, json]

      --no-keychain
          Bypass the OS keychain for this invocation; never read a cached unlock and never store a new one

  -y, --yes
          Skip every interactive confirmation prompt. Required for non-interactive automation against mainnet (where the wallet otherwise asks `[y/N]` before broadcasting). Also settable via the `MOONPROOF_ASSUME_YES=1` env var

  -h, --help
          Print help (see a summary with '-h')

  -V, --version
          Print version
```

### `moonproof pkg`

```text
Manage Compact contract library dependencies via `COMPACT_PATH` and `moonproof.lock`

Usage: moonproof pkg [OPTIONS] <COMMAND>

Commands:
  install  Resolve and materialize all `[dependencies]` into `.moonproof/deps/` and update `moonproof.lock`
  add      Add a Compact library dependency to `moonproof.toml` and install it
  remove   Remove a Compact library dependency from `moonproof.toml`, `moonproof.lock`, and `.moonproof/deps/`
  list     List declared and installed Compact library dependencies
  verify   Verify `.moonproof/deps/` integrity against `moonproof.lock` SHA-256 digests offline
  path     Print the resolved `COMPACT_PATH` for scripts, editors, and `format-compact`

Options:
  -v, --verbose...
          Increase log verbosity (-v = debug, -vv = trace + circuit call traces in `moonproof test`, -vvv = full IR execution traces)

  -q, --quiet...
          Decrease log verbosity (-q = warn, -qq = error)

      --output <output_mode>
          Output format for command results (`human` or `json`)

          Possible values:
          - human: Styled human-readable output (tables, status badges, hints)
          - json:  Machine-readable JSON on stdout; diagnostics strictly on stderr
          
          [env: MOONPROOF_OUTPUT=]
          [default: human]

      --json
          Shorthand for `--output json` (applies to every subcommand)

      --color <COLOR>
          When to use ANSI colors in human output (`auto`, `always`, `never`)

          Possible values:
          - auto:   Enable color when stdout/stderr is a TTY and `NO_COLOR` is unset
          - always: Always emit ANSI color escapes
          - never:  Never emit ANSI color escapes
          
          [default: auto]

      --log-format <LOG_FORMAT>
          Diagnostic log format on stderr
          
          [default: human]
          [possible values: human, json]

      --no-keychain
          Bypass the OS keychain for this invocation; never read a cached unlock and never store a new one

  -y, --yes
          Skip every interactive confirmation prompt. Required for non-interactive automation against mainnet (where the wallet otherwise asks `[y/N]` before broadcasting). Also settable via the `MOONPROOF_ASSUME_YES=1` env var

  -h, --help
          Print help (see a summary with '-h')

  -V, --version
          Print version
```

#### Subcommands

##### `moonproof pkg install`

```text
Resolve and materialize all `[dependencies]` into `.moonproof/deps/` and update `moonproof.lock`

Usage: moonproof pkg install [OPTIONS]

Options:
      --locked
          Fail if `moonproof.lock` is missing, out of date, or content hashes diverge

  -v, --verbose...
          Increase log verbosity (-v = debug, -vv = trace + circuit call traces in `moonproof test`, -vvv = full IR execution traces)

  -q, --quiet...
          Decrease log verbosity (-q = warn, -qq = error)

      --output <output_mode>
          Output format for command results (`human` or `json`)

          Possible values:
          - human: Styled human-readable output (tables, status badges, hints)
          - json:  Machine-readable JSON on stdout; diagnostics strictly on stderr
          
          [env: MOONPROOF_OUTPUT=]
          [default: human]

      --json
          Shorthand for `--output json` (applies to every subcommand)

      --color <COLOR>
          When to use ANSI colors in human output (`auto`, `always`, `never`)

          Possible values:
          - auto:   Enable color when stdout/stderr is a TTY and `NO_COLOR` is unset
          - always: Always emit ANSI color escapes
          - never:  Never emit ANSI color escapes
          
          [default: auto]

      --log-format <LOG_FORMAT>
          Diagnostic log format on stderr
          
          [default: human]
          [possible values: human, json]

      --no-keychain
          Bypass the OS keychain for this invocation; never read a cached unlock and never store a new one

  -y, --yes
          Skip every interactive confirmation prompt. Required for non-interactive automation against mainnet (where the wallet otherwise asks `[y/N]` before broadcasting). Also settable via the `MOONPROOF_ASSUME_YES=1` env var

  -h, --help
          Print help (see a summary with '-h')

  -V, --version
          Print version
```

##### `moonproof pkg add`

```text
Add a Compact library dependency to `moonproof.toml` and install it

Usage: moonproof pkg add [OPTIONS] <NAME>

Arguments:
  <NAME>
          Package import namespace under `.moonproof/deps/` (e.g. `openzeppelin`)

Options:
      --path <PATH>
          Local path dependency (relative to project root)

  -v, --verbose...
          Increase log verbosity (-v = debug, -vv = trace + circuit call traces in `moonproof test`, -vvv = full IR execution traces)

      --git <GIT>
          Git repository URL (`https://...`, `ssh://...`, `file://...`)

  -q, --quiet...
          Decrease log verbosity (-q = warn, -qq = error)

      --output <output_mode>
          Output format for command results (`human` or `json`)

          Possible values:
          - human: Styled human-readable output (tables, status badges, hints)
          - json:  Machine-readable JSON on stdout; diagnostics strictly on stderr
          
          [env: MOONPROOF_OUTPUT=]
          [default: human]

      --tag <TAG>
          Git tag to pin (for `--git`)

      --branch <BRANCH>
          Git branch to track (for `--git`)

      --json
          Shorthand for `--output json` (applies to every subcommand)

      --color <COLOR>
          When to use ANSI colors in human output (`auto`, `always`, `never`)

          Possible values:
          - auto:   Enable color when stdout/stderr is a TTY and `NO_COLOR` is unset
          - always: Always emit ANSI color escapes
          - never:  Never emit ANSI color escapes
          
          [default: auto]

      --rev <REV>
          Exact git commit SHA (for `--git`)

      --log-format <LOG_FORMAT>
          Diagnostic log format on stderr
          
          [default: human]
          [possible values: human, json]

      --npm <NPM>
          npm package name (e.g. `@openzeppelin/compact-contracts`), fetched without Node.js

      --no-keychain
          Bypass the OS keychain for this invocation; never read a cached unlock and never store a new one

      --version <VERSION>
          Exact npm package version (for `--npm`)

      --registry <REGISTRY>
          Custom npm registry base URL (defaults to `https://registry.npmjs.org`)

  -y, --yes
          Skip every interactive confirmation prompt. Required for non-interactive automation against mainnet (where the wallet otherwise asks `[y/N]` before broadcasting). Also settable via the `MOONPROOF_ASSUME_YES=1` env var

      --subdir <SUBDIR>
          Subdirectory within the package containing the `.compact` root (e.g. `contracts/src`)

  -h, --help
          Print help (see a summary with '-h')
```

##### `moonproof pkg remove`

```text
Remove a Compact library dependency from `moonproof.toml`, `moonproof.lock`, and `.moonproof/deps/`

Usage: moonproof pkg remove [OPTIONS] <NAME>

Arguments:
  <NAME>
          Package name to remove from `[dependencies]`

Options:
  -v, --verbose...
          Increase log verbosity (-v = debug, -vv = trace + circuit call traces in `moonproof test`, -vvv = full IR execution traces)

  -q, --quiet...
          Decrease log verbosity (-q = warn, -qq = error)

      --output <output_mode>
          Output format for command results (`human` or `json`)

          Possible values:
          - human: Styled human-readable output (tables, status badges, hints)
          - json:  Machine-readable JSON on stdout; diagnostics strictly on stderr
          
          [env: MOONPROOF_OUTPUT=]
          [default: human]

      --json
          Shorthand for `--output json` (applies to every subcommand)

      --color <COLOR>
          When to use ANSI colors in human output (`auto`, `always`, `never`)

          Possible values:
          - auto:   Enable color when stdout/stderr is a TTY and `NO_COLOR` is unset
          - always: Always emit ANSI color escapes
          - never:  Never emit ANSI color escapes
          
          [default: auto]

      --log-format <LOG_FORMAT>
          Diagnostic log format on stderr
          
          [default: human]
          [possible values: human, json]

      --no-keychain
          Bypass the OS keychain for this invocation; never read a cached unlock and never store a new one

  -y, --yes
          Skip every interactive confirmation prompt. Required for non-interactive automation against mainnet (where the wallet otherwise asks `[y/N]` before broadcasting). Also settable via the `MOONPROOF_ASSUME_YES=1` env var

  -h, --help
          Print help (see a summary with '-h')

  -V, --version
          Print version
```

##### `moonproof pkg list`

```text
List declared and installed Compact library dependencies

Usage: moonproof pkg list [OPTIONS]

Options:
  -v, --verbose...
          Increase log verbosity (-v = debug, -vv = trace + circuit call traces in `moonproof test`, -vvv = full IR execution traces)

  -q, --quiet...
          Decrease log verbosity (-q = warn, -qq = error)

      --output <output_mode>
          Output format for command results (`human` or `json`)

          Possible values:
          - human: Styled human-readable output (tables, status badges, hints)
          - json:  Machine-readable JSON on stdout; diagnostics strictly on stderr
          
          [env: MOONPROOF_OUTPUT=]
          [default: human]

      --json
          Shorthand for `--output json` (applies to every subcommand)

      --color <COLOR>
          When to use ANSI colors in human output (`auto`, `always`, `never`)

          Possible values:
          - auto:   Enable color when stdout/stderr is a TTY and `NO_COLOR` is unset
          - always: Always emit ANSI color escapes
          - never:  Never emit ANSI color escapes
          
          [default: auto]

      --log-format <LOG_FORMAT>
          Diagnostic log format on stderr
          
          [default: human]
          [possible values: human, json]

      --no-keychain
          Bypass the OS keychain for this invocation; never read a cached unlock and never store a new one

  -y, --yes
          Skip every interactive confirmation prompt. Required for non-interactive automation against mainnet (where the wallet otherwise asks `[y/N]` before broadcasting). Also settable via the `MOONPROOF_ASSUME_YES=1` env var

  -h, --help
          Print help (see a summary with '-h')

  -V, --version
          Print version
```

##### `moonproof pkg verify`

```text
Verify `.moonproof/deps/` integrity against `moonproof.lock` SHA-256 digests offline

Usage: moonproof pkg verify [OPTIONS]

Options:
  -v, --verbose...
          Increase log verbosity (-v = debug, -vv = trace + circuit call traces in `moonproof test`, -vvv = full IR execution traces)

  -q, --quiet...
          Decrease log verbosity (-q = warn, -qq = error)

      --output <output_mode>
          Output format for command results (`human` or `json`)

          Possible values:
          - human: Styled human-readable output (tables, status badges, hints)
          - json:  Machine-readable JSON on stdout; diagnostics strictly on stderr
          
          [env: MOONPROOF_OUTPUT=]
          [default: human]

      --json
          Shorthand for `--output json` (applies to every subcommand)

      --color <COLOR>
          When to use ANSI colors in human output (`auto`, `always`, `never`)

          Possible values:
          - auto:   Enable color when stdout/stderr is a TTY and `NO_COLOR` is unset
          - always: Always emit ANSI color escapes
          - never:  Never emit ANSI color escapes
          
          [default: auto]

      --log-format <LOG_FORMAT>
          Diagnostic log format on stderr
          
          [default: human]
          [possible values: human, json]

      --no-keychain
          Bypass the OS keychain for this invocation; never read a cached unlock and never store a new one

  -y, --yes
          Skip every interactive confirmation prompt. Required for non-interactive automation against mainnet (where the wallet otherwise asks `[y/N]` before broadcasting). Also settable via the `MOONPROOF_ASSUME_YES=1` env var

  -h, --help
          Print help (see a summary with '-h')

  -V, --version
          Print version
```

##### `moonproof pkg path`

```text
Print the resolved `COMPACT_PATH` for scripts, editors, and `format-compact`

Usage: moonproof pkg path [OPTIONS]

Options:
  -v, --verbose...
          Increase log verbosity (-v = debug, -vv = trace + circuit call traces in `moonproof test`, -vvv = full IR execution traces)

  -q, --quiet...
          Decrease log verbosity (-q = warn, -qq = error)

      --output <output_mode>
          Output format for command results (`human` or `json`)

          Possible values:
          - human: Styled human-readable output (tables, status badges, hints)
          - json:  Machine-readable JSON on stdout; diagnostics strictly on stderr
          
          [env: MOONPROOF_OUTPUT=]
          [default: human]

      --json
          Shorthand for `--output json` (applies to every subcommand)

      --color <COLOR>
          When to use ANSI colors in human output (`auto`, `always`, `never`)

          Possible values:
          - auto:   Enable color when stdout/stderr is a TTY and `NO_COLOR` is unset
          - always: Always emit ANSI color escapes
          - never:  Never emit ANSI color escapes
          
          [default: auto]

      --log-format <LOG_FORMAT>
          Diagnostic log format on stderr
          
          [default: human]
          [possible values: human, json]

      --no-keychain
          Bypass the OS keychain for this invocation; never read a cached unlock and never store a new one

  -y, --yes
          Skip every interactive confirmation prompt. Required for non-interactive automation against mainnet (where the wallet otherwise asks `[y/N]` before broadcasting). Also settable via the `MOONPROOF_ASSUME_YES=1` env var

  -h, --help
          Print help (see a summary with '-h')

  -V, --version
          Print version
```

### `moonproof codegen`

```text
Emit typed contract bindings for any supported language

Usage: moonproof codegen [OPTIONS]

Options:
      --lang <LANG>
          Target language for the emitted bindings. When omitted, emits every entry in `[[codegen.targets]]` (falling back to `[project] language` or `rust`)

          Possible values:
          - rust:   In-process Rust emitter targeting `moonproof_runtime` directly
          - ts:     TypeScript emitter targeting `@moonproof/runtime`
          - python: Python emitter targeting the `UniFFI` bindgen output of `moonproof-ffi`
          - kotlin: Kotlin emitter targeting `moonproof-ffi`
          - swift:  Swift emitter targeting `moonproof-ffi`
          - go:     Go emitter targeting `moonproof-ffi` via `NordSecurity`'s `uniffi-bindgen-go`
          - csharp: .NET / C# emitter targeting `moonproof-ffi` via `NordSecurity`'s `uniffi-bindgen-cs`
          - ruby:   Ruby emitter targeting `moonproof-ffi`
          - dart:   Dart / Flutter emitter targeting `moonproof_sdk`

  -v, --verbose...
          Increase log verbosity (-v = debug, -vv = trace + circuit call traces in `moonproof test`, -vvv = full IR execution traces)

      --contract <CONTRACT>
          Restrict emission to one named contract from `[contracts.*]` in moonproof.toml.  When omitted, every declared contract emits

  -q, --quiet...
          Decrease log verbosity (-q = warn, -qq = error)

      --out <OUT>
          Where to write generated source.  Defaults to `[codegen] out_dir` (which itself defaults to `src/contracts/`)

      --output <output_mode>
          Output format for command results (`human` or `json`)

          Possible values:
          - human: Styled human-readable output (tables, status badges, hints)
          - json:  Machine-readable JSON on stdout; diagnostics strictly on stderr
          
          [env: MOONPROOF_OUTPUT=]
          [default: human]

      --check
          Compare the about-to-emit IR against the committed `<name>.ir.lock.json` for each contract.  Exits non-zero on any structural change without writing anything

      --json
          Shorthand for `--output json` (applies to every subcommand)

      --color <COLOR>
          When to use ANSI colors in human output (`auto`, `always`, `never`)

          Possible values:
          - auto:   Enable color when stdout/stderr is a TTY and `NO_COLOR` is unset
          - always: Always emit ANSI color escapes
          - never:  Never emit ANSI color escapes
          
          [default: auto]

      --watch
          Re-run codegen whenever a contract's `runtime-ir.cbor` / `manifest.toml` / `.compact` source changes.  Blocks until interrupted

      --log-format <LOG_FORMAT>
          Diagnostic log format on stderr
          
          [default: human]
          [possible values: human, json]

      --no-keychain
          Bypass the OS keychain for this invocation; never read a cached unlock and never store a new one

  -y, --yes
          Skip every interactive confirmation prompt. Required for non-interactive automation against mainnet (where the wallet otherwise asks `[y/N]` before broadcasting). Also settable via the `MOONPROOF_ASSUME_YES=1` env var

  -h, --help
          Print help (see a summary with '-h')

  -V, --version
          Print version
```

### `moonproof watch`

```text
Re-run a command on file changes (defaults to `moonproof build && moonproof test`)

Usage: moonproof watch [OPTIONS] [-- <COMMAND>...]

Arguments:
  [COMMAND]...
          Command to re-run. When empty, defaults to `moonproof build && moonproof test`. Anything after `--` is forwarded verbatim — pipes / env / multi-word commands are supported by routing through `sh -c`

Options:
      --filter <FILTER>
          Glob-ish pattern restricting which files trigger a re-run. Substring match: `--filter src/` only re-runs on changes under `src/`. Repeatable

  -v, --verbose...
          Increase log verbosity (-v = debug, -vv = trace + circuit call traces in `moonproof test`, -vvv = full IR execution traces)

      --debounce <DEBOUNCE>
          Debounce window for coalescing rapid bursts of events. Default 300ms — same window `moonproof codegen --watch` uses
          
          [default: 300ms]

  -q, --quiet...
          Decrease log verbosity (-q = warn, -qq = error)

      --output <output_mode>
          Output format for command results (`human` or `json`)

          Possible values:
          - human: Styled human-readable output (tables, status badges, hints)
          - json:  Machine-readable JSON on stdout; diagnostics strictly on stderr
          
          [env: MOONPROOF_OUTPUT=]
          [default: human]

      --json
          Shorthand for `--output json` (applies to every subcommand)

      --color <COLOR>
          When to use ANSI colors in human output (`auto`, `always`, `never`)

          Possible values:
          - auto:   Enable color when stdout/stderr is a TTY and `NO_COLOR` is unset
          - always: Always emit ANSI color escapes
          - never:  Never emit ANSI color escapes
          
          [default: auto]

      --log-format <LOG_FORMAT>
          Diagnostic log format on stderr
          
          [default: human]
          [possible values: human, json]

      --no-keychain
          Bypass the OS keychain for this invocation; never read a cached unlock and never store a new one

  -y, --yes
          Skip every interactive confirmation prompt. Required for non-interactive automation against mainnet (where the wallet otherwise asks `[y/N]` before broadcasting). Also settable via the `MOONPROOF_ASSUME_YES=1` env var

  -h, --help
          Print help (see a summary with '-h')

  -V, --version
          Print version
```

## Runtime & Network

### `moonproof dev`

```text
Manage the local-dev container harness

Usage: moonproof dev [OPTIONS] <COMMAND>

Commands:
  start   Pull, create, and start the harness containers; wait for ready
  stop    Stop and remove the harness containers
  status  Report container + health status of every harness service
  reset   `stop --volumes` followed by `start` (full chain-state wipe)
  logs    Stream container logs

Options:
  -v, --verbose...
          Increase log verbosity (-v = debug, -vv = trace + circuit call traces in `moonproof test`, -vvv = full IR execution traces)

  -q, --quiet...
          Decrease log verbosity (-q = warn, -qq = error)

      --output <output_mode>
          Output format for command results (`human` or `json`)

          Possible values:
          - human: Styled human-readable output (tables, status badges, hints)
          - json:  Machine-readable JSON on stdout; diagnostics strictly on stderr
          
          [env: MOONPROOF_OUTPUT=]
          [default: human]

      --json
          Shorthand for `--output json` (applies to every subcommand)

      --color <COLOR>
          When to use ANSI colors in human output (`auto`, `always`, `never`)

          Possible values:
          - auto:   Enable color when stdout/stderr is a TTY and `NO_COLOR` is unset
          - always: Always emit ANSI color escapes
          - never:  Never emit ANSI color escapes
          
          [default: auto]

      --log-format <LOG_FORMAT>
          Diagnostic log format on stderr
          
          [default: human]
          [possible values: human, json]

      --no-keychain
          Bypass the OS keychain for this invocation; never read a cached unlock and never store a new one

  -y, --yes
          Skip every interactive confirmation prompt. Required for non-interactive automation against mainnet (where the wallet otherwise asks `[y/N]` before broadcasting). Also settable via the `MOONPROOF_ASSUME_YES=1` env var

  -h, --help
          Print help (see a summary with '-h')

  -V, --version
          Print version
```

#### Subcommands

##### `moonproof dev start`

```text
Pull, create, and start the harness containers; wait for ready

Usage: moonproof dev start [OPTIONS]

Options:
      --detach
          Return as soon as containers are up; default behaviour

  -v, --verbose...
          Increase log verbosity (-v = debug, -vv = trace + circuit call traces in `moonproof test`, -vvv = full IR execution traces)

      --foreground
          Stream multiplexed container logs to stdout until interrupted

  -q, --quiet...
          Decrease log verbosity (-q = warn, -qq = error)

      --no-wait
          Skip the readiness wait (containers may not yet be serving)

      --output <output_mode>
          Output format for command results (`human` or `json`)

          Possible values:
          - human: Styled human-readable output (tables, status badges, hints)
          - json:  Machine-readable JSON on stdout; diagnostics strictly on stderr
          
          [env: MOONPROOF_OUTPUT=]
          [default: human]

      --json
          Shorthand for `--output json` (applies to every subcommand)

      --no-proof-server
          Skip the proof-server docker container. Run `moonproof prove serve` (in another shell or via the new lib path) instead, or use `cliProvingProvider` / `localProvingProvider` from `@moonproof/sdk`. Saves the 2 GiB image pull on first `dev start` and lets you swap proving backends per session

      --color <COLOR>
          When to use ANSI colors in human output (`auto`, `always`, `never`)

          Possible values:
          - auto:   Enable color when stdout/stderr is a TTY and `NO_COLOR` is unset
          - always: Always emit ANSI color escapes
          - never:  Never emit ANSI color escapes
          
          [default: auto]

      --ledger <LEDGER>
          Ledger generation to bring up: `8` (mainnet's) or `9` (release-candidate across node, indexer and proof-server). Defaults to the generation this binary was built against

      --log-format <LOG_FORMAT>
          Diagnostic log format on stderr
          
          [default: human]
          [possible values: human, json]

      --no-keychain
          Bypass the OS keychain for this invocation; never read a cached unlock and never store a new one

  -y, --yes
          Skip every interactive confirmation prompt. Required for non-interactive automation against mainnet (where the wallet otherwise asks `[y/N]` before broadcasting). Also settable via the `MOONPROOF_ASSUME_YES=1` env var

  -h, --help
          Print help (see a summary with '-h')

  -V, --version
          Print version
```

##### `moonproof dev stop`

```text
Stop and remove the harness containers

Usage: moonproof dev stop [OPTIONS]

Options:
  -v, --verbose...
          Increase log verbosity (-v = debug, -vv = trace + circuit call traces in `moonproof test`, -vvv = full IR execution traces)

      --volumes
          Also remove the chain-state volumes (full wipe)

  -q, --quiet...
          Decrease log verbosity (-q = warn, -qq = error)

      --output <output_mode>
          Output format for command results (`human` or `json`)

          Possible values:
          - human: Styled human-readable output (tables, status badges, hints)
          - json:  Machine-readable JSON on stdout; diagnostics strictly on stderr
          
          [env: MOONPROOF_OUTPUT=]
          [default: human]

      --json
          Shorthand for `--output json` (applies to every subcommand)

      --color <COLOR>
          When to use ANSI colors in human output (`auto`, `always`, `never`)

          Possible values:
          - auto:   Enable color when stdout/stderr is a TTY and `NO_COLOR` is unset
          - always: Always emit ANSI color escapes
          - never:  Never emit ANSI color escapes
          
          [default: auto]

      --log-format <LOG_FORMAT>
          Diagnostic log format on stderr
          
          [default: human]
          [possible values: human, json]

      --no-keychain
          Bypass the OS keychain for this invocation; never read a cached unlock and never store a new one

  -y, --yes
          Skip every interactive confirmation prompt. Required for non-interactive automation against mainnet (where the wallet otherwise asks `[y/N]` before broadcasting). Also settable via the `MOONPROOF_ASSUME_YES=1` env var

  -h, --help
          Print help (see a summary with '-h')

  -V, --version
          Print version
```

##### `moonproof dev status`

```text
Report container + health status of every harness service

Usage: moonproof dev status [OPTIONS]

Options:
  -v, --verbose...
          Increase log verbosity (-v = debug, -vv = trace + circuit call traces in `moonproof test`, -vvv = full IR execution traces)

  -q, --quiet...
          Decrease log verbosity (-q = warn, -qq = error)

      --output <output_mode>
          Output format for command results (`human` or `json`)

          Possible values:
          - human: Styled human-readable output (tables, status badges, hints)
          - json:  Machine-readable JSON on stdout; diagnostics strictly on stderr
          
          [env: MOONPROOF_OUTPUT=]
          [default: human]

      --json
          Shorthand for `--output json` (applies to every subcommand)

      --color <COLOR>
          When to use ANSI colors in human output (`auto`, `always`, `never`)

          Possible values:
          - auto:   Enable color when stdout/stderr is a TTY and `NO_COLOR` is unset
          - always: Always emit ANSI color escapes
          - never:  Never emit ANSI color escapes
          
          [default: auto]

      --log-format <LOG_FORMAT>
          Diagnostic log format on stderr
          
          [default: human]
          [possible values: human, json]

      --no-keychain
          Bypass the OS keychain for this invocation; never read a cached unlock and never store a new one

  -y, --yes
          Skip every interactive confirmation prompt. Required for non-interactive automation against mainnet (where the wallet otherwise asks `[y/N]` before broadcasting). Also settable via the `MOONPROOF_ASSUME_YES=1` env var

  -h, --help
          Print help (see a summary with '-h')

  -V, --version
          Print version
```

##### `moonproof dev reset`

```text
`stop --volumes` followed by `start` (full chain-state wipe)

Usage: moonproof dev reset [OPTIONS]

Options:
  -v, --verbose...
          Increase log verbosity (-v = debug, -vv = trace + circuit call traces in `moonproof test`, -vvv = full IR execution traces)

  -q, --quiet...
          Decrease log verbosity (-q = warn, -qq = error)

      --output <output_mode>
          Output format for command results (`human` or `json`)

          Possible values:
          - human: Styled human-readable output (tables, status badges, hints)
          - json:  Machine-readable JSON on stdout; diagnostics strictly on stderr
          
          [env: MOONPROOF_OUTPUT=]
          [default: human]

      --json
          Shorthand for `--output json` (applies to every subcommand)

      --color <COLOR>
          When to use ANSI colors in human output (`auto`, `always`, `never`)

          Possible values:
          - auto:   Enable color when stdout/stderr is a TTY and `NO_COLOR` is unset
          - always: Always emit ANSI color escapes
          - never:  Never emit ANSI color escapes
          
          [default: auto]

      --log-format <LOG_FORMAT>
          Diagnostic log format on stderr
          
          [default: human]
          [possible values: human, json]

      --no-keychain
          Bypass the OS keychain for this invocation; never read a cached unlock and never store a new one

  -y, --yes
          Skip every interactive confirmation prompt. Required for non-interactive automation against mainnet (where the wallet otherwise asks `[y/N]` before broadcasting). Also settable via the `MOONPROOF_ASSUME_YES=1` env var

  -h, --help
          Print help (see a summary with '-h')

  -V, --version
          Print version
```

##### `moonproof dev logs`

```text
Stream container logs

Usage: moonproof dev logs [OPTIONS] [SERVICE]

Arguments:
  [SERVICE]
          Service name (node, indexer, proof-server). Omit to multiplex every service with colour-coded prefixes

Options:
  -f, --follow
          

  -v, --verbose...
          Increase log verbosity (-v = debug, -vv = trace + circuit call traces in `moonproof test`, -vvv = full IR execution traces)

  -q, --quiet...
          Decrease log verbosity (-q = warn, -qq = error)

      --tail <TAIL>
          Number of lines to show from the tail
          
          [default: 100]

      --output <output_mode>
          Output format for command results (`human` or `json`)

          Possible values:
          - human: Styled human-readable output (tables, status badges, hints)
          - json:  Machine-readable JSON on stdout; diagnostics strictly on stderr
          
          [env: MOONPROOF_OUTPUT=]
          [default: human]

      --since <SINCE>
          Only show events emitted within this duration (e.g. `5m`, `1h`)

      --json
          Shorthand for `--output json` (applies to every subcommand)

      --color <COLOR>
          When to use ANSI colors in human output (`auto`, `always`, `never`)

          Possible values:
          - auto:   Enable color when stdout/stderr is a TTY and `NO_COLOR` is unset
          - always: Always emit ANSI color escapes
          - never:  Never emit ANSI color escapes
          
          [default: auto]

      --log-format <LOG_FORMAT>
          Diagnostic log format on stderr
          
          [default: human]
          [possible values: human, json]

      --no-keychain
          Bypass the OS keychain for this invocation; never read a cached unlock and never store a new one

  -y, --yes
          Skip every interactive confirmation prompt. Required for non-interactive automation against mainnet (where the wallet otherwise asks `[y/N]` before broadcasting). Also settable via the `MOONPROOF_ASSUME_YES=1` env var

  -h, --help
          Print help (see a summary with '-h')

  -V, --version
          Print version
```

### `moonproof console`

```text
Open an interactive Midnight REPL on Bun or Node with the `moonproof` module

Usage: moonproof console [OPTIONS]

Options:
      --network <NETWORK>
          Network preset name from `[networks.<name>]`. Defaults to `default_network`

  -v, --verbose...
          Increase log verbosity (-v = debug, -vv = trace + circuit call traces in `moonproof test`, -vvv = full IR execution traces)

  -q, --quiet...
          Decrease log verbosity (-q = warn, -qq = error)

      --wallet <WALLET>
          Wallet name to unlock for the session

      --history-path <HISTORY_PATH>
          Override the persistent history file location. Defaults to `<config_dir>/moonproof/repl_history`

      --output <output_mode>
          Output format for command results (`human` or `json`)

          Possible values:
          - human: Styled human-readable output (tables, status badges, hints)
          - json:  Machine-readable JSON on stdout; diagnostics strictly on stderr
          
          [env: MOONPROOF_OUTPUT=]
          [default: human]

      --json
          Shorthand for `--output json` (applies to every subcommand)

      --runtime <RUNTIME>
          The JavaScript runtime: `bun` or `node`. Defaults to `MOONPROOF_JS_RUNTIME`, else Bun when installed, else Node

      --color <COLOR>
          When to use ANSI colors in human output (`auto`, `always`, `never`)

          Possible values:
          - auto:   Enable color when stdout/stderr is a TTY and `NO_COLOR` is unset
          - always: Always emit ANSI color escapes
          - never:  Never emit ANSI color escapes
          
          [default: auto]

      --log-format <LOG_FORMAT>
          Diagnostic log format on stderr
          
          [default: human]
          [possible values: human, json]

      --no-keychain
          Bypass the OS keychain for this invocation; never read a cached unlock and never store a new one

  -y, --yes
          Skip every interactive confirmation prompt. Required for non-interactive automation against mainnet (where the wallet otherwise asks `[y/N]` before broadcasting). Also settable via the `MOONPROOF_ASSUME_YES=1` env var

  -h, --help
          Print help (see a summary with '-h')

  -V, --version
          Print version
```

### `moonproof run`

```text
Run a project script against the simulator or a configured network

Usage: moonproof run [OPTIONS] <FILE> [ARGS]...

Arguments:
  <FILE>
          Script file to run (`.ts`, `.js`, `.py`, `.go`, `.rb`, `.swift`, `.cs`, `.kt`, `.kts`, `.rs`) or a `[scripts.<name>]` entry from `moonproof.toml`

  [ARGS]...
          Arguments passed through to the script

Options:
      --network <NETWORK>
          Network preset name from `[networks.<name>]`. Sets `MOONPROOF_NETWORK` and `MOONPROOF_CHAIN` for the script

  -v, --verbose...
          Increase log verbosity (-v = debug, -vv = trace + circuit call traces in `moonproof test`, -vvv = full IR execution traces)

  -q, --quiet...
          Decrease log verbosity (-q = warn, -qq = error)

      --wallet <WALLET>
          Wallet name to unlock when the script connects to a network. Sets `MOONPROOF_WALLET`

      --output <output_mode>
          Output format for command results (`human` or `json`)

          Possible values:
          - human: Styled human-readable output (tables, status badges, hints)
          - json:  Machine-readable JSON on stdout; diagnostics strictly on stderr
          
          [env: MOONPROOF_OUTPUT=]
          [default: human]

      --runtime <RUNTIME>
          JavaScript runtime for `.ts`/`.js` scripts: `bun` or `node`. Defaults to `MOONPROOF_JS_RUNTIME`, else Bun when installed, else Node

      --json
          Shorthand for `--output json` (applies to every subcommand)

      --color <COLOR>
          When to use ANSI colors in human output (`auto`, `always`, `never`)

          Possible values:
          - auto:   Enable color when stdout/stderr is a TTY and `NO_COLOR` is unset
          - always: Always emit ANSI color escapes
          - never:  Never emit ANSI color escapes
          
          [default: auto]

      --log-format <LOG_FORMAT>
          Diagnostic log format on stderr
          
          [default: human]
          [possible values: human, json]

      --no-keychain
          Bypass the OS keychain for this invocation; never read a cached unlock and never store a new one

  -y, --yes
          Skip every interactive confirmation prompt. Required for non-interactive automation against mainnet (where the wallet otherwise asks `[y/N]` before broadcasting). Also settable via the `MOONPROOF_ASSUME_YES=1` env var

  -h, --help
          Print help (see a summary with '-h')

  -V, --version
          Print version
```

### `moonproof status`

```text
Show a unified dashboard of project contracts, deployments, network reachability, and wallets

Usage: moonproof status [OPTIONS]

Options:
      --network <NETWORK>
          Network preset (defaults to `default_network`)

  -v, --verbose...
          Increase log verbosity (-v = debug, -vv = trace + circuit call traces in `moonproof test`, -vvv = full IR execution traces)

      --offline
          Skip live HTTP reachability probes against indexer and proof server

  -q, --quiet...
          Decrease log verbosity (-q = warn, -qq = error)

      --output <output_mode>
          Output format for command results (`human` or `json`)

          Possible values:
          - human: Styled human-readable output (tables, status badges, hints)
          - json:  Machine-readable JSON on stdout; diagnostics strictly on stderr
          
          [env: MOONPROOF_OUTPUT=]
          [default: human]

      --json
          Shorthand for `--output json` (applies to every subcommand)

      --color <COLOR>
          When to use ANSI colors in human output (`auto`, `always`, `never`)

          Possible values:
          - auto:   Enable color when stdout/stderr is a TTY and `NO_COLOR` is unset
          - always: Always emit ANSI color escapes
          - never:  Never emit ANSI color escapes
          
          [default: auto]

      --log-format <LOG_FORMAT>
          Diagnostic log format on stderr
          
          [default: human]
          [possible values: human, json]

      --no-keychain
          Bypass the OS keychain for this invocation; never read a cached unlock and never store a new one

  -y, --yes
          Skip every interactive confirmation prompt. Required for non-interactive automation against mainnet (where the wallet otherwise asks `[y/N]` before broadcasting). Also settable via the `MOONPROOF_ASSUME_YES=1` env var

  -h, --help
          Print help (see a summary with '-h')

  -V, --version
          Print version
```

### `moonproof faucet`

```text
Fund a wallet, account, or address (localdev genesis mint or testnet faucet)

Usage: moonproof faucet [OPTIONS] <--wallet <KEYSTORE>|--account <ACCOUNT>|--address <ADDRESS>|--batch>

Options:
  -v, --verbose...
          Increase log verbosity (-v = debug, -vv = trace + circuit call traces in `moonproof test`, -vvv = full IR execution traces)

      --wallet <KEYSTORE>
          Fund a moonproof-managed encrypted wallet (NIGHT + auto-DUST on localdev)

      --account <ACCOUNT>
          Fund a single account from `[accounts]` in moonproof.toml (localdev)

  -q, --quiet...
          Decrease log verbosity (-q = warn, -qq = error)

      --address <ADDRESS>
          Fund an arbitrary bech32 address

      --output <output_mode>
          Output format for command results (`human` or `json`)

          Possible values:
          - human: Styled human-readable output (tables, status badges, hints)
          - json:  Machine-readable JSON on stdout; diagnostics strictly on stderr
          
          [env: MOONPROOF_OUTPUT=]
          [default: human]

      --batch
          Fund the first N accounts from `[accounts]` (localdev, default 3)

      --json
          Shorthand for `--output json` (applies to every subcommand)

      --color <COLOR>
          When to use ANSI colors in human output (`auto`, `always`, `never`)

          Possible values:
          - auto:   Enable color when stdout/stderr is a TTY and `NO_COLOR` is unset
          - always: Always emit ANSI color escapes
          - never:  Never emit ANSI color escapes
          
          [default: auto]

      --count <COUNT>
          Number of accounts to fund when `--batch` is used
          
          [default: 3]

      --amount <AMOUNT>
          Amount in smallest NIGHT units (localdev); defaults to the built-in constant

      --log-format <LOG_FORMAT>
          Diagnostic log format on stderr
          
          [default: human]
          [possible values: human, json]

      --network <NETWORK>
          Network preset name (defaults to `default_network`). Automatically uses the local genesis mint on `localdev` and the public testnet faucet on `preview` / `preprod`

      --no-keychain
          Bypass the OS keychain for this invocation; never read a cached unlock and never store a new one

      --no-wait
          Skip polling the indexer for drip arrival (public testnet faucet only)

  -y, --yes
          Skip every interactive confirmation prompt. Required for non-interactive automation against mainnet (where the wallet otherwise asks `[y/N]` before broadcasting). Also settable via the `MOONPROOF_ASSUME_YES=1` env var

      --timeout <TIMEOUT>
          Seconds to poll the indexer for drip arrival (public testnet faucet only)
          
          [default: 180]

  -h, --help
          Print help (see a summary with '-h')

  -V, --version
          Print version
```

### `moonproof network`

```text
Manage network presets and the active default network

Usage: moonproof network [OPTIONS] <COMMAND>

Commands:
  list  List configured networks across all layers (project, user, defaults). Marks the active `default_network` with `*`
  use   Set the active `default_network` for subsequent commands

Options:
  -v, --verbose...
          Increase log verbosity (-v = debug, -vv = trace + circuit call traces in `moonproof test`, -vvv = full IR execution traces)

  -q, --quiet...
          Decrease log verbosity (-q = warn, -qq = error)

      --output <output_mode>
          Output format for command results (`human` or `json`)

          Possible values:
          - human: Styled human-readable output (tables, status badges, hints)
          - json:  Machine-readable JSON on stdout; diagnostics strictly on stderr
          
          [env: MOONPROOF_OUTPUT=]
          [default: human]

      --json
          Shorthand for `--output json` (applies to every subcommand)

      --color <COLOR>
          When to use ANSI colors in human output (`auto`, `always`, `never`)

          Possible values:
          - auto:   Enable color when stdout/stderr is a TTY and `NO_COLOR` is unset
          - always: Always emit ANSI color escapes
          - never:  Never emit ANSI color escapes
          
          [default: auto]

      --log-format <LOG_FORMAT>
          Diagnostic log format on stderr
          
          [default: human]
          [possible values: human, json]

      --no-keychain
          Bypass the OS keychain for this invocation; never read a cached unlock and never store a new one

  -y, --yes
          Skip every interactive confirmation prompt. Required for non-interactive automation against mainnet (where the wallet otherwise asks `[y/N]` before broadcasting). Also settable via the `MOONPROOF_ASSUME_YES=1` env var

  -h, --help
          Print help (see a summary with '-h')

  -V, --version
          Print version
```

#### Subcommands

##### `moonproof network list`

```text
List configured networks across all layers (project, user, defaults). Marks the active `default_network` with `*`

Usage: moonproof network list [OPTIONS]

Options:
  -v, --verbose...
          Increase log verbosity (-v = debug, -vv = trace + circuit call traces in `moonproof test`, -vvv = full IR execution traces)

  -q, --quiet...
          Decrease log verbosity (-q = warn, -qq = error)

      --output <output_mode>
          Output format for command results (`human` or `json`)

          Possible values:
          - human: Styled human-readable output (tables, status badges, hints)
          - json:  Machine-readable JSON on stdout; diagnostics strictly on stderr
          
          [env: MOONPROOF_OUTPUT=]
          [default: human]

      --json
          Shorthand for `--output json` (applies to every subcommand)

      --color <COLOR>
          When to use ANSI colors in human output (`auto`, `always`, `never`)

          Possible values:
          - auto:   Enable color when stdout/stderr is a TTY and `NO_COLOR` is unset
          - always: Always emit ANSI color escapes
          - never:  Never emit ANSI color escapes
          
          [default: auto]

      --log-format <LOG_FORMAT>
          Diagnostic log format on stderr
          
          [default: human]
          [possible values: human, json]

      --no-keychain
          Bypass the OS keychain for this invocation; never read a cached unlock and never store a new one

  -y, --yes
          Skip every interactive confirmation prompt. Required for non-interactive automation against mainnet (where the wallet otherwise asks `[y/N]` before broadcasting). Also settable via the `MOONPROOF_ASSUME_YES=1` env var

  -h, --help
          Print help (see a summary with '-h')

  -V, --version
          Print version
```

##### `moonproof network use`

```text
Set the active `default_network` for subsequent commands

Usage: moonproof network use [OPTIONS] <NAME>

Arguments:
  <NAME>
          Network preset name. Must be declared in `[networks.<name>]` (in the project, user, or defaults layer)

Options:
      --scope <SCOPE>
          Write to project-scope config instead of the user-scope config
          
          [default: user]
          [possible values: project, user]

  -v, --verbose...
          Increase log verbosity (-v = debug, -vv = trace + circuit call traces in `moonproof test`, -vvv = full IR execution traces)

  -q, --quiet...
          Decrease log verbosity (-q = warn, -qq = error)

      --output <output_mode>
          Output format for command results (`human` or `json`)

          Possible values:
          - human: Styled human-readable output (tables, status badges, hints)
          - json:  Machine-readable JSON on stdout; diagnostics strictly on stderr
          
          [env: MOONPROOF_OUTPUT=]
          [default: human]

      --json
          Shorthand for `--output json` (applies to every subcommand)

      --color <COLOR>
          When to use ANSI colors in human output (`auto`, `always`, `never`)

          Possible values:
          - auto:   Enable color when stdout/stderr is a TTY and `NO_COLOR` is unset
          - always: Always emit ANSI color escapes
          - never:  Never emit ANSI color escapes
          
          [default: auto]

      --log-format <LOG_FORMAT>
          Diagnostic log format on stderr
          
          [default: human]
          [possible values: human, json]

      --no-keychain
          Bypass the OS keychain for this invocation; never read a cached unlock and never store a new one

  -y, --yes
          Skip every interactive confirmation prompt. Required for non-interactive automation against mainnet (where the wallet otherwise asks `[y/N]` before broadcasting). Also settable via the `MOONPROOF_ASSUME_YES=1` env var

  -h, --help
          Print help (see a summary with '-h')

  -V, --version
          Print version
```

### `moonproof tx`

```text
Balance, prove, submit, and look up transactions

Usage: moonproof tx [OPTIONS] <COMMAND>

Commands:
  status   Fetch + decode a finalized transaction by its hash
  balance  Add a dust-fee spend to an unproven transaction. Input is a tagged-serialized unproven tx (hex); output is the balanced unproven tx (hex), ready for `tx prove`
  prove    Prove every preimage of an unproven transaction. Input is the balanced unproven tx (hex); output is the sealed tx (hex), ready for `tx submit`. Routes through the network's HTTP proof-server when one is configured, otherwise proves in-process
  submit   Submit a finalized or proven transaction (`--stage finalized|proven`) to the node and wait for the requested stage
  send     Balance, sign, prove, and submit an unproven transaction in one pass. Input is the unproven tx (hex); output is the tx hash

Options:
  -v, --verbose...
          Increase log verbosity (-v = debug, -vv = trace + circuit call traces in `moonproof test`, -vvv = full IR execution traces)

  -q, --quiet...
          Decrease log verbosity (-q = warn, -qq = error)

      --output <output_mode>
          Output format for command results (`human` or `json`)

          Possible values:
          - human: Styled human-readable output (tables, status badges, hints)
          - json:  Machine-readable JSON on stdout; diagnostics strictly on stderr
          
          [env: MOONPROOF_OUTPUT=]
          [default: human]

      --json
          Shorthand for `--output json` (applies to every subcommand)

      --color <COLOR>
          When to use ANSI colors in human output (`auto`, `always`, `never`)

          Possible values:
          - auto:   Enable color when stdout/stderr is a TTY and `NO_COLOR` is unset
          - always: Always emit ANSI color escapes
          - never:  Never emit ANSI color escapes
          
          [default: auto]

      --log-format <LOG_FORMAT>
          Diagnostic log format on stderr
          
          [default: human]
          [possible values: human, json]

      --no-keychain
          Bypass the OS keychain for this invocation; never read a cached unlock and never store a new one

  -y, --yes
          Skip every interactive confirmation prompt. Required for non-interactive automation against mainnet (where the wallet otherwise asks `[y/N]` before broadcasting). Also settable via the `MOONPROOF_ASSUME_YES=1` env var

  -h, --help
          Print help (see a summary with '-h')

  -V, --version
          Print version
```

#### Subcommands

##### `moonproof tx status`

```text
Fetch + decode a finalized transaction by its hash

Usage: moonproof tx status [OPTIONS] <HASH_OR_ID>

Arguments:
  <HASH_OR_ID>
          Transaction hash (32-byte) or identifier (33-byte), hex-encoded. Accepts an optional `0x` prefix; both lookups are tried, like the block explorer. Pass `-` to read the value from stdin

Options:
      --network <NETWORK>
          Network preset name; defaults to `default_network`

  -v, --verbose...
          Increase log verbosity (-v = debug, -vv = trace + circuit call traces in `moonproof test`, -vvv = full IR execution traces)

  -q, --quiet...
          Decrease log verbosity (-q = warn, -qq = error)

      --watch
          Poll the indexer until the transaction is indexed (or `--timeout` elapses) instead of failing immediately. Handles indexer lag right after a submission. (`--wait` elsewhere means a submission stage; status polls, hence `--watch`.)

      --output <output_mode>
          Output format for command results (`human` or `json`)

          Possible values:
          - human: Styled human-readable output (tables, status badges, hints)
          - json:  Machine-readable JSON on stdout; diagnostics strictly on stderr
          
          [env: MOONPROOF_OUTPUT=]
          [default: human]

      --timeout <TIMEOUT>
          Poll budget for `--watch` (e.g. `30s`, `2m`). Default `2m`
          
          [default: 2m]

      --json
          Shorthand for `--output json` (applies to every subcommand)

      --color <COLOR>
          When to use ANSI colors in human output (`auto`, `always`, `never`)

          Possible values:
          - auto:   Enable color when stdout/stderr is a TTY and `NO_COLOR` is unset
          - always: Always emit ANSI color escapes
          - never:  Never emit ANSI color escapes
          
          [default: auto]

      --log-format <LOG_FORMAT>
          Diagnostic log format on stderr
          
          [default: human]
          [possible values: human, json]

      --no-keychain
          Bypass the OS keychain for this invocation; never read a cached unlock and never store a new one

  -y, --yes
          Skip every interactive confirmation prompt. Required for non-interactive automation against mainnet (where the wallet otherwise asks `[y/N]` before broadcasting). Also settable via the `MOONPROOF_ASSUME_YES=1` env var

  -h, --help
          Print help (see a summary with '-h')

  -V, --version
          Print version
```

##### `moonproof tx balance`

```text
Add a dust-fee spend to an unproven transaction. Input is a tagged-serialized unproven tx (hex); output is the balanced unproven tx (hex), ready for `tx prove`

Usage: moonproof tx balance [OPTIONS] [TX]

Arguments:
  [TX]
          Tagged-serialized unproven transaction, hex-encoded. Omit to read from `--file` or stdin

Options:
      --file <FILE>
          Read the hex transaction from a file (`-` for stdin) instead of the positional argument

  -v, --verbose...
          Increase log verbosity (-v = debug, -vv = trace + circuit call traces in `moonproof test`, -vvv = full IR execution traces)

      --out <OUT>
          Write the resulting hex to a file (`-` for stdout) instead of stdout

  -q, --quiet...
          Decrease log verbosity (-q = warn, -qq = error)

      --output <output_mode>
          Output format for command results (`human` or `json`)

          Possible values:
          - human: Styled human-readable output (tables, status badges, hints)
          - json:  Machine-readable JSON on stdout; diagnostics strictly on stderr
          
          [env: MOONPROOF_OUTPUT=]
          [default: human]

      --wallet <KEYSTORE>
          Wallet name; defaults to `[wallet] default_wallet`

      --json
          Shorthand for `--output json` (applies to every subcommand)

      --network <NETWORK>
          Network preset name; defaults to `default_network`

      --color <COLOR>
          When to use ANSI colors in human output (`auto`, `always`, `never`)

          Possible values:
          - auto:   Enable color when stdout/stderr is a TTY and `NO_COLOR` is unset
          - always: Always emit ANSI color escapes
          - never:  Never emit ANSI color escapes
          
          [default: auto]

      --log-format <LOG_FORMAT>
          Diagnostic log format on stderr
          
          [default: human]
          [possible values: human, json]

      --no-keychain
          Bypass the OS keychain for this invocation; never read a cached unlock and never store a new one

  -y, --yes
          Skip every interactive confirmation prompt. Required for non-interactive automation against mainnet (where the wallet otherwise asks `[y/N]` before broadcasting). Also settable via the `MOONPROOF_ASSUME_YES=1` env var

  -h, --help
          Print help (see a summary with '-h')

  -V, --version
          Print version
```

##### `moonproof tx prove`

```text
Prove every preimage of an unproven transaction. Input is the balanced unproven tx (hex); output is the sealed tx (hex), ready for `tx submit`. Routes through the network's HTTP proof-server when one is configured, otherwise proves in-process

Usage: moonproof tx prove [OPTIONS] [TX]

Arguments:
  [TX]
          Tagged-serialized unproven transaction, hex-encoded. Omit to read from `--file` or stdin

Options:
      --file <FILE>
          Read the hex transaction from a file (`-` for stdin) instead of the positional argument

  -v, --verbose...
          Increase log verbosity (-v = debug, -vv = trace + circuit call traces in `moonproof test`, -vvv = full IR execution traces)

      --out <OUT>
          Write the resulting hex to a file (`-` for stdout) instead of stdout

  -q, --quiet...
          Decrease log verbosity (-q = warn, -qq = error)

      --network <NETWORK>
          Network preset name; defaults to `default_network`. Selects the proving backend (in-process unless the preset sets `proof_server_url`)

      --output <output_mode>
          Output format for command results (`human` or `json`)

          Possible values:
          - human: Styled human-readable output (tables, status badges, hints)
          - json:  Machine-readable JSON on stdout; diagnostics strictly on stderr
          
          [env: MOONPROOF_OUTPUT=]
          [default: human]

      --json
          Shorthand for `--output json` (applies to every subcommand)

      --color <COLOR>
          When to use ANSI colors in human output (`auto`, `always`, `never`)

          Possible values:
          - auto:   Enable color when stdout/stderr is a TTY and `NO_COLOR` is unset
          - always: Always emit ANSI color escapes
          - never:  Never emit ANSI color escapes
          
          [default: auto]

      --log-format <LOG_FORMAT>
          Diagnostic log format on stderr
          
          [default: human]
          [possible values: human, json]

      --no-keychain
          Bypass the OS keychain for this invocation; never read a cached unlock and never store a new one

  -y, --yes
          Skip every interactive confirmation prompt. Required for non-interactive automation against mainnet (where the wallet otherwise asks `[y/N]` before broadcasting). Also settable via the `MOONPROOF_ASSUME_YES=1` env var

  -h, --help
          Print help (see a summary with '-h')

  -V, --version
          Print version
```

##### `moonproof tx submit`

```text
Submit a finalized or proven transaction (`--stage finalized|proven`) to the node and wait for the requested stage

Usage: moonproof tx submit [OPTIONS] [TX]

Arguments:
  [TX]
          Tagged-serialized transaction, hex-encoded. Omit to read from `--file` or stdin

Options:
      --file <FILE>
          Read the transaction from a file (`-` for stdin) instead of the positional argument

  -v, --verbose...
          Increase log verbosity (-v = debug, -vv = trace + circuit call traces in `moonproof test`, -vvv = full IR execution traces)

  -q, --quiet...
          Decrease log verbosity (-q = warn, -qq = error)

      --stage <STAGE>
          Input stage: `finalized` (default) submits as-is; `proven` runs wallet fee-balancing before submission

          Possible values:
          - proven:    Tagged `ProvenTx` — runs balance + submit + wait
          - finalized: Tagged `FinalizedTx` — submits as-is + waits
          
          [default: finalized]

      --output <output_mode>
          Output format for command results (`human` or `json`)

          Possible values:
          - human: Styled human-readable output (tables, status badges, hints)
          - json:  Machine-readable JSON on stdout; diagnostics strictly on stderr
          
          [env: MOONPROOF_OUTPUT=]
          [default: human]

      --wallet <KEYSTORE>
          Wallet name (used for fee balancing when `--stage proven`)

      --json
          Shorthand for `--output json` (applies to every subcommand)

      --network <NETWORK>
          Network preset name; defaults to `default_network`

      --color <COLOR>
          When to use ANSI colors in human output (`auto`, `always`, `never`)

          Possible values:
          - auto:   Enable color when stdout/stderr is a TTY and `NO_COLOR` is unset
          - always: Always emit ANSI color escapes
          - never:  Never emit ANSI color escapes
          
          [default: auto]

      --wait <WAIT>
          Submission wait-stage. Defaults to the network-appropriate stage when omitted: `finalized` for fund-class networks (mainnet, preprod), `in-block` for everything else
          
          [possible values: submitted, in-block, finalized]

      --log-format <LOG_FORMAT>
          Diagnostic log format on stderr
          
          [default: human]
          [possible values: human, json]

      --watch
          After the submission lands, poll the indexer until the tx is indexed and print its decoded status

      --no-keychain
          Bypass the OS keychain for this invocation; never read a cached unlock and never store a new one

  -y, --yes
          Skip every interactive confirmation prompt. Required for non-interactive automation against mainnet (where the wallet otherwise asks `[y/N]` before broadcasting). Also settable via the `MOONPROOF_ASSUME_YES=1` env var

  -h, --help
          Print help (see a summary with '-h')

  -V, --version
          Print version
```

##### `moonproof tx send`

```text
Balance, sign, prove, and submit an unproven transaction in one pass. Input is the unproven tx (hex); output is the tx hash

Usage: moonproof tx send [OPTIONS] [TX]

Arguments:
  [TX]
          Tagged-serialized unproven transaction, hex-encoded. Omit to read from `--file` or stdin

Options:
      --file <FILE>
          Read the hex transaction from a file (`-` for stdin) instead of the positional argument

  -v, --verbose...
          Increase log verbosity (-v = debug, -vv = trace + circuit call traces in `moonproof test`, -vvv = full IR execution traces)

  -q, --quiet...
          Decrease log verbosity (-q = warn, -qq = error)

      --wallet <KEYSTORE>
          Wallet name; defaults to `[wallet] default_wallet`

      --network <NETWORK>
          Network preset name; defaults to `default_network`

      --output <output_mode>
          Output format for command results (`human` or `json`)

          Possible values:
          - human: Styled human-readable output (tables, status badges, hints)
          - json:  Machine-readable JSON on stdout; diagnostics strictly on stderr
          
          [env: MOONPROOF_OUTPUT=]
          [default: human]

      --json
          Shorthand for `--output json` (applies to every subcommand)

      --wait <WAIT>
          Submission wait-stage. Defaults to the network-appropriate stage when omitted: `finalized` for fund-class networks (mainnet, preprod), `in-block` for everything else
          
          [possible values: submitted, in-block, finalized]

      --color <COLOR>
          When to use ANSI colors in human output (`auto`, `always`, `never`)

          Possible values:
          - auto:   Enable color when stdout/stderr is a TTY and `NO_COLOR` is unset
          - always: Always emit ANSI color escapes
          - never:  Never emit ANSI color escapes
          
          [default: auto]

      --watch
          After the submission lands, poll the indexer until the tx is indexed and print its decoded status

      --log-format <LOG_FORMAT>
          Diagnostic log format on stderr
          
          [default: human]
          [possible values: human, json]

      --no-keychain
          Bypass the OS keychain for this invocation; never read a cached unlock and never store a new one

  -y, --yes
          Skip every interactive confirmation prompt. Required for non-interactive automation against mainnet (where the wallet otherwise asks `[y/N]` before broadcasting). Also settable via the `MOONPROOF_ASSUME_YES=1` env var

  -h, --help
          Print help (see a summary with '-h')

  -V, --version
          Print version
```

### `moonproof inspect`

```text
Inspect Midnight artifacts such as proven transactions, addresses, and contracts

Usage: moonproof inspect [OPTIONS] <COMMAND>

Commands:
  tx        Decode and inspect a tagged-serialized `ProvenTx` (hex, file, or stdin)
  address   Decode and classify a Midnight Bech32m address or 32-byte hex address
  contract  Inspect a project contract's IR schema, circuits, digests, and deployed address

Options:
  -v, --verbose...
          Increase log verbosity (-v = debug, -vv = trace + circuit call traces in `moonproof test`, -vvv = full IR execution traces)

  -q, --quiet...
          Decrease log verbosity (-q = warn, -qq = error)

      --output <output_mode>
          Output format for command results (`human` or `json`)

          Possible values:
          - human: Styled human-readable output (tables, status badges, hints)
          - json:  Machine-readable JSON on stdout; diagnostics strictly on stderr
          
          [env: MOONPROOF_OUTPUT=]
          [default: human]

      --json
          Shorthand for `--output json` (applies to every subcommand)

      --color <COLOR>
          When to use ANSI colors in human output (`auto`, `always`, `never`)

          Possible values:
          - auto:   Enable color when stdout/stderr is a TTY and `NO_COLOR` is unset
          - always: Always emit ANSI color escapes
          - never:  Never emit ANSI color escapes
          
          [default: auto]

      --log-format <LOG_FORMAT>
          Diagnostic log format on stderr
          
          [default: human]
          [possible values: human, json]

      --no-keychain
          Bypass the OS keychain for this invocation; never read a cached unlock and never store a new one

  -y, --yes
          Skip every interactive confirmation prompt. Required for non-interactive automation against mainnet (where the wallet otherwise asks `[y/N]` before broadcasting). Also settable via the `MOONPROOF_ASSUME_YES=1` env var

  -h, --help
          Print help (see a summary with '-h')

  -V, --version
          Print version
```

#### Subcommands

##### `moonproof inspect tx`

```text
Decode and inspect a tagged-serialized `ProvenTx` (hex, file, or stdin)

Usage: moonproof inspect tx [OPTIONS] [TX]

Arguments:
  [TX]
          Hex-encoded `ProvenTx` payload (with or without `0x`), path to a file containing hex or raw bytes, or `-` to read from stdin

Options:
      --file <FILE>
          Read the `ProvenTx` payload from a file (hex text or raw tagged bytes)

  -v, --verbose...
          Increase log verbosity (-v = debug, -vv = trace + circuit call traces in `moonproof test`, -vvv = full IR execution traces)

  -q, --quiet...
          Decrease log verbosity (-q = warn, -qq = error)

      --output <output_mode>
          Output format for command results (`human` or `json`)

          Possible values:
          - human: Styled human-readable output (tables, status badges, hints)
          - json:  Machine-readable JSON on stdout; diagnostics strictly on stderr
          
          [env: MOONPROOF_OUTPUT=]
          [default: human]

      --json
          Shorthand for `--output json` (applies to every subcommand)

      --color <COLOR>
          When to use ANSI colors in human output (`auto`, `always`, `never`)

          Possible values:
          - auto:   Enable color when stdout/stderr is a TTY and `NO_COLOR` is unset
          - always: Always emit ANSI color escapes
          - never:  Never emit ANSI color escapes
          
          [default: auto]

      --log-format <LOG_FORMAT>
          Diagnostic log format on stderr
          
          [default: human]
          [possible values: human, json]

      --no-keychain
          Bypass the OS keychain for this invocation; never read a cached unlock and never store a new one

  -y, --yes
          Skip every interactive confirmation prompt. Required for non-interactive automation against mainnet (where the wallet otherwise asks `[y/N]` before broadcasting). Also settable via the `MOONPROOF_ASSUME_YES=1` env var

  -h, --help
          Print help (see a summary with '-h')

  -V, --version
          Print version
```

##### `moonproof inspect address`

```text
Decode and classify a Midnight Bech32m address or 32-byte hex address

Usage: moonproof inspect address [OPTIONS] <ADDRESS>

Arguments:
  <ADDRESS>
          Midnight Bech32m address (`mn_addr_...`, `mn_shield-addr_...`, ...) or hex string

Options:
      --network <NETWORK>
          Network preset used when matching hex addresses against `.moonproof/deployments/<net>.toml`

  -v, --verbose...
          Increase log verbosity (-v = debug, -vv = trace + circuit call traces in `moonproof test`, -vvv = full IR execution traces)

  -q, --quiet...
          Decrease log verbosity (-q = warn, -qq = error)

      --output <output_mode>
          Output format for command results (`human` or `json`)

          Possible values:
          - human: Styled human-readable output (tables, status badges, hints)
          - json:  Machine-readable JSON on stdout; diagnostics strictly on stderr
          
          [env: MOONPROOF_OUTPUT=]
          [default: human]

      --json
          Shorthand for `--output json` (applies to every subcommand)

      --color <COLOR>
          When to use ANSI colors in human output (`auto`, `always`, `never`)

          Possible values:
          - auto:   Enable color when stdout/stderr is a TTY and `NO_COLOR` is unset
          - always: Always emit ANSI color escapes
          - never:  Never emit ANSI color escapes
          
          [default: auto]

      --log-format <LOG_FORMAT>
          Diagnostic log format on stderr
          
          [default: human]
          [possible values: human, json]

      --no-keychain
          Bypass the OS keychain for this invocation; never read a cached unlock and never store a new one

  -y, --yes
          Skip every interactive confirmation prompt. Required for non-interactive automation against mainnet (where the wallet otherwise asks `[y/N]` before broadcasting). Also settable via the `MOONPROOF_ASSUME_YES=1` env var

  -h, --help
          Print help (see a summary with '-h')

  -V, --version
          Print version
```

##### `moonproof inspect contract`

```text
Inspect a project contract's IR schema, circuits, digests, and deployed address

Usage: moonproof inspect contract [OPTIONS] <NAME>

Arguments:
  <NAME>
          Contract name (key in `[contracts.*]`)

Options:
      --network <NETWORK>
          Network preset for the deployed-address lookup

  -v, --verbose...
          Increase log verbosity (-v = debug, -vv = trace + circuit call traces in `moonproof test`, -vvv = full IR execution traces)

  -q, --quiet...
          Decrease log verbosity (-q = warn, -qq = error)

      --output <output_mode>
          Output format for command results (`human` or `json`)

          Possible values:
          - human: Styled human-readable output (tables, status badges, hints)
          - json:  Machine-readable JSON on stdout; diagnostics strictly on stderr
          
          [env: MOONPROOF_OUTPUT=]
          [default: human]

      --json
          Shorthand for `--output json` (applies to every subcommand)

      --color <COLOR>
          When to use ANSI colors in human output (`auto`, `always`, `never`)

          Possible values:
          - auto:   Enable color when stdout/stderr is a TTY and `NO_COLOR` is unset
          - always: Always emit ANSI color escapes
          - never:  Never emit ANSI color escapes
          
          [default: auto]

      --log-format <LOG_FORMAT>
          Diagnostic log format on stderr
          
          [default: human]
          [possible values: human, json]

      --no-keychain
          Bypass the OS keychain for this invocation; never read a cached unlock and never store a new one

  -y, --yes
          Skip every interactive confirmation prompt. Required for non-interactive automation against mainnet (where the wallet otherwise asks `[y/N]` before broadcasting). Also settable via the `MOONPROOF_ASSUME_YES=1` env var

  -h, --help
          Print help (see a summary with '-h')

  -V, --version
          Print version
```

## Wallets & Keys

### `moonproof wallet`

```text
Create and manage wallets, accounts, balances, and transfers

Usage: moonproof wallet [OPTIONS] <COMMAND>

Commands:
  new              Generate a fresh BIP39 mnemonic and write an encrypted wallet
  import           Import an existing wallet (mnemonic / seed-hex / file / hardware)
  list             List wallets on disk
  show             Show addresses, balances, and lock state for a wallet
  rename           Rename a wallet (re-encrypts under the new name's AAD)
  delete           Delete a wallet from disk
  unlock           Decrypt a wallet and (optionally) cache the unlock in the OS keychain
  lock             Purge a cached unlock from the OS keychain
  export-pubkeys   Print public keys / addresses for a wallet (no password required)
  address          Print the configured wallet's bech32 address(es)
  balance          Print the configured wallet's balances by token
  transfer         Build, sign, submit, and wait for a transfer
  register-dust    Register the wallet's NIGHT UTXOs for DUST generation
  coins            List the wallet's shielded coins (nonce, color, value, `mt_index`)
  account          Manage the project-level [accounts] aliases
  sync             Sync the wallet against the indexer and persist a snapshot to the disk private-state store. Loads any prior snapshot, resumes sync, saves the updated snapshot. Other commands (balance/transfer/deploy/...) re-sync from scratch on every run; this is the explicit "fetch + persist" path for callers that want to warm the cache
  pending          List pending + finalized transactions recorded by prior submissions in the disk store
  history          List transaction-history entries recorded by prior submissions in the disk store
  rotate-password  Re-encrypt a wallet under a new password
  export-seed      Print the wallet's seed (hex). Requires explicit --confirm. The seed is unrecoverable secret material — handle with care
  sign             Sign an off-chain message with the wallet's signing key
  verify           Verify an off-chain message signature against a verifying key
  deregister-dust  Inverse of `register-dust`: free the wallet's NIGHT UTXO registration so it stops generating DUST
  use              Set the active default wallet for subsequent commands. Writes `[wallet] default_wallet` to the user-scope config so every later `--wallet`-defaulting command picks the chosen wallet without re-typing it
  migrate          Re-encrypt a wallet under the current default KDF parameters
  verify-file      Validate the wallet file's on-disk format integrity without decrypting it
  path             Print the wallet file path on disk
  serve            Run the HTTP wallet host: keeps this wallet continuously synced and exposes balance / transfer / sign endpoints to local web services

Options:
  -v, --verbose...
          Increase log verbosity (-v = debug, -vv = trace + circuit call traces in `moonproof test`, -vvv = full IR execution traces)

  -q, --quiet...
          Decrease log verbosity (-q = warn, -qq = error)

      --output <output_mode>
          Output format for command results (`human` or `json`)

          Possible values:
          - human: Styled human-readable output (tables, status badges, hints)
          - json:  Machine-readable JSON on stdout; diagnostics strictly on stderr
          
          [env: MOONPROOF_OUTPUT=]
          [default: human]

      --json
          Shorthand for `--output json` (applies to every subcommand)

      --color <COLOR>
          When to use ANSI colors in human output (`auto`, `always`, `never`)

          Possible values:
          - auto:   Enable color when stdout/stderr is a TTY and `NO_COLOR` is unset
          - always: Always emit ANSI color escapes
          - never:  Never emit ANSI color escapes
          
          [default: auto]

      --log-format <LOG_FORMAT>
          Diagnostic log format on stderr
          
          [default: human]
          [possible values: human, json]

      --no-keychain
          Bypass the OS keychain for this invocation; never read a cached unlock and never store a new one

  -y, --yes
          Skip every interactive confirmation prompt. Required for non-interactive automation against mainnet (where the wallet otherwise asks `[y/N]` before broadcasting). Also settable via the `MOONPROOF_ASSUME_YES=1` env var

  -h, --help
          Print help (see a summary with '-h')

  -V, --version
          Print version
```

#### Subcommands

##### `moonproof wallet new`

```text
Generate a fresh BIP39 mnemonic and write an encrypted wallet

Usage: moonproof wallet new [OPTIONS] <NAME>

Arguments:
  <NAME>
          

Options:
      --scope <SCOPE>
          [default: project]
          [possible values: project, user]

  -v, --verbose...
          Increase log verbosity (-v = debug, -vv = trace + circuit call traces in `moonproof test`, -vvv = full IR execution traces)

  -q, --quiet...
          Decrease log verbosity (-q = warn, -qq = error)

      --words <WORDS>
          BIP39 mnemonic word count (12, 15, 18, 21, 24)
          
          [default: 24]

      --output <output_mode>
          Output format for command results (`human` or `json`)

          Possible values:
          - human: Styled human-readable output (tables, status badges, hints)
          - json:  Machine-readable JSON on stdout; diagnostics strictly on stderr
          
          [env: MOONPROOF_OUTPUT=]
          [default: human]

      --show-mnemonic
          Echo the generated mnemonic to stdout once after creation

      --cache-in-keychain
          Cache the unlocked seed in the OS keychain immediately

      --json
          Shorthand for `--output json` (applies to every subcommand)

      --color <COLOR>
          When to use ANSI colors in human output (`auto`, `always`, `never`)

          Possible values:
          - auto:   Enable color when stdout/stderr is a TTY and `NO_COLOR` is unset
          - always: Always emit ANSI color escapes
          - never:  Never emit ANSI color escapes
          
          [default: auto]

      --network <NETWORK>
          Network preset to encode the displayed addresses for. Defaults to `default_network` (`moonproof network use <NAME>`). The wallet itself stores only the seed and works on any network at sync time — this flag only affects what's printed at creation

      --log-format <LOG_FORMAT>
          Diagnostic log format on stderr
          
          [default: human]
          [possible values: human, json]

      --no-keychain
          Bypass the OS keychain for this invocation; never read a cached unlock and never store a new one

  -y, --yes
          Skip every interactive confirmation prompt. Required for non-interactive automation against mainnet (where the wallet otherwise asks `[y/N]` before broadcasting). Also settable via the `MOONPROOF_ASSUME_YES=1` env var

  -h, --help
          Print help (see a summary with '-h')

  -V, --version
          Print version
```

##### `moonproof wallet import`

```text
Import an existing wallet (mnemonic / seed-hex / file / hardware)

Usage: moonproof wallet import [OPTIONS] <NAME>

Arguments:
  <NAME>
          

Options:
      --from <FROM>
          [default: mnemonic]
          [possible values: mnemonic, seedhex, file, hardware]

  -v, --verbose...
          Increase log verbosity (-v = debug, -vv = trace + circuit call traces in `moonproof test`, -vvv = full IR execution traces)

      --hardware <HARDWARE>
          Required when `--from hardware` is passed
          
          [possible values: ledger]

  -q, --quiet...
          Decrease log verbosity (-q = warn, -qq = error)

      --file <FILE>
          File path; required when `--from file` is passed

      --output <output_mode>
          Output format for command results (`human` or `json`)

          Possible values:
          - human: Styled human-readable output (tables, status badges, hints)
          - json:  Machine-readable JSON on stdout; diagnostics strictly on stderr
          
          [env: MOONPROOF_OUTPUT=]
          [default: human]

      --json
          Shorthand for `--output json` (applies to every subcommand)

      --scope <SCOPE>
          [default: project]
          [possible values: project, user]

      --cache-in-keychain
          

      --color <COLOR>
          When to use ANSI colors in human output (`auto`, `always`, `never`)

          Possible values:
          - auto:   Enable color when stdout/stderr is a TTY and `NO_COLOR` is unset
          - always: Always emit ANSI color escapes
          - never:  Never emit ANSI color escapes
          
          [default: auto]

      --log-format <LOG_FORMAT>
          Diagnostic log format on stderr
          
          [default: human]
          [possible values: human, json]

      --no-keychain
          Bypass the OS keychain for this invocation; never read a cached unlock and never store a new one

  -y, --yes
          Skip every interactive confirmation prompt. Required for non-interactive automation against mainnet (where the wallet otherwise asks `[y/N]` before broadcasting). Also settable via the `MOONPROOF_ASSUME_YES=1` env var

  -h, --help
          Print help (see a summary with '-h')

  -V, --version
          Print version
```

##### `moonproof wallet list`

```text
List wallets on disk

Usage: moonproof wallet list [OPTIONS]

Options:
      --scope <SCOPE>
          [default: both]
          [possible values: project, user, both]

  -v, --verbose...
          Increase log verbosity (-v = debug, -vv = trace + circuit call traces in `moonproof test`, -vvv = full IR execution traces)

      --format <FORMAT>
          [default: table]
          [possible values: table, json]

  -q, --quiet...
          Decrease log verbosity (-q = warn, -qq = error)

      --output <output_mode>
          Output format for command results (`human` or `json`)

          Possible values:
          - human: Styled human-readable output (tables, status badges, hints)
          - json:  Machine-readable JSON on stdout; diagnostics strictly on stderr
          
          [env: MOONPROOF_OUTPUT=]
          [default: human]

      --json
          Shorthand for `--output json` (applies to every subcommand)

      --color <COLOR>
          When to use ANSI colors in human output (`auto`, `always`, `never`)

          Possible values:
          - auto:   Enable color when stdout/stderr is a TTY and `NO_COLOR` is unset
          - always: Always emit ANSI color escapes
          - never:  Never emit ANSI color escapes
          
          [default: auto]

      --log-format <LOG_FORMAT>
          Diagnostic log format on stderr
          
          [default: human]
          [possible values: human, json]

      --no-keychain
          Bypass the OS keychain for this invocation; never read a cached unlock and never store a new one

  -y, --yes
          Skip every interactive confirmation prompt. Required for non-interactive automation against mainnet (where the wallet otherwise asks `[y/N]` before broadcasting). Also settable via the `MOONPROOF_ASSUME_YES=1` env var

  -h, --help
          Print help (see a summary with '-h')

  -V, --version
          Print version
```

##### `moonproof wallet show`

```text
Show addresses, balances, and lock state for a wallet

Usage: moonproof wallet show [OPTIONS] <NAME>

Arguments:
  <NAME>
          

Options:
      --format <FORMAT>
          [default: table]
          [possible values: table, json]

  -v, --verbose...
          Increase log verbosity (-v = debug, -vv = trace + circuit call traces in `moonproof test`, -vvv = full IR execution traces)

  -q, --quiet...
          Decrease log verbosity (-q = warn, -qq = error)

      --output <output_mode>
          Output format for command results (`human` or `json`)

          Possible values:
          - human: Styled human-readable output (tables, status badges, hints)
          - json:  Machine-readable JSON on stdout; diagnostics strictly on stderr
          
          [env: MOONPROOF_OUTPUT=]
          [default: human]

      --json
          Shorthand for `--output json` (applies to every subcommand)

      --color <COLOR>
          When to use ANSI colors in human output (`auto`, `always`, `never`)

          Possible values:
          - auto:   Enable color when stdout/stderr is a TTY and `NO_COLOR` is unset
          - always: Always emit ANSI color escapes
          - never:  Never emit ANSI color escapes
          
          [default: auto]

      --log-format <LOG_FORMAT>
          Diagnostic log format on stderr
          
          [default: human]
          [possible values: human, json]

      --no-keychain
          Bypass the OS keychain for this invocation; never read a cached unlock and never store a new one

  -y, --yes
          Skip every interactive confirmation prompt. Required for non-interactive automation against mainnet (where the wallet otherwise asks `[y/N]` before broadcasting). Also settable via the `MOONPROOF_ASSUME_YES=1` env var

  -h, --help
          Print help (see a summary with '-h')

  -V, --version
          Print version
```

##### `moonproof wallet rename`

```text
Rename a wallet (re-encrypts under the new name's AAD)

Usage: moonproof wallet rename [OPTIONS] <OLD> <NEW>

Arguments:
  <OLD>
          

  <NEW>
          

Options:
  -v, --verbose...
          Increase log verbosity (-v = debug, -vv = trace + circuit call traces in `moonproof test`, -vvv = full IR execution traces)

  -q, --quiet...
          Decrease log verbosity (-q = warn, -qq = error)

      --output <output_mode>
          Output format for command results (`human` or `json`)

          Possible values:
          - human: Styled human-readable output (tables, status badges, hints)
          - json:  Machine-readable JSON on stdout; diagnostics strictly on stderr
          
          [env: MOONPROOF_OUTPUT=]
          [default: human]

      --json
          Shorthand for `--output json` (applies to every subcommand)

      --color <COLOR>
          When to use ANSI colors in human output (`auto`, `always`, `never`)

          Possible values:
          - auto:   Enable color when stdout/stderr is a TTY and `NO_COLOR` is unset
          - always: Always emit ANSI color escapes
          - never:  Never emit ANSI color escapes
          
          [default: auto]

      --log-format <LOG_FORMAT>
          Diagnostic log format on stderr
          
          [default: human]
          [possible values: human, json]

      --no-keychain
          Bypass the OS keychain for this invocation; never read a cached unlock and never store a new one

  -y, --yes
          Skip every interactive confirmation prompt. Required for non-interactive automation against mainnet (where the wallet otherwise asks `[y/N]` before broadcasting). Also settable via the `MOONPROOF_ASSUME_YES=1` env var

  -h, --help
          Print help (see a summary with '-h')

  -V, --version
          Print version
```

##### `moonproof wallet delete`

```text
Delete a wallet from disk

Usage: moonproof wallet delete [OPTIONS] <NAME>

Arguments:
  <NAME>
          

Options:
      --confirm
          

  -v, --verbose...
          Increase log verbosity (-v = debug, -vv = trace + circuit call traces in `moonproof test`, -vvv = full IR execution traces)

  -q, --quiet...
          Decrease log verbosity (-q = warn, -qq = error)

      --output <output_mode>
          Output format for command results (`human` or `json`)

          Possible values:
          - human: Styled human-readable output (tables, status badges, hints)
          - json:  Machine-readable JSON on stdout; diagnostics strictly on stderr
          
          [env: MOONPROOF_OUTPUT=]
          [default: human]

      --json
          Shorthand for `--output json` (applies to every subcommand)

      --color <COLOR>
          When to use ANSI colors in human output (`auto`, `always`, `never`)

          Possible values:
          - auto:   Enable color when stdout/stderr is a TTY and `NO_COLOR` is unset
          - always: Always emit ANSI color escapes
          - never:  Never emit ANSI color escapes
          
          [default: auto]

      --log-format <LOG_FORMAT>
          Diagnostic log format on stderr
          
          [default: human]
          [possible values: human, json]

      --no-keychain
          Bypass the OS keychain for this invocation; never read a cached unlock and never store a new one

  -y, --yes
          Skip every interactive confirmation prompt. Required for non-interactive automation against mainnet (where the wallet otherwise asks `[y/N]` before broadcasting). Also settable via the `MOONPROOF_ASSUME_YES=1` env var

  -h, --help
          Print help (see a summary with '-h')

  -V, --version
          Print version
```

##### `moonproof wallet unlock`

```text
Decrypt a wallet and (optionally) cache the unlock in the OS keychain

Usage: moonproof wallet unlock [OPTIONS] <NAME>

Arguments:
  <NAME>
          

Options:
      --cache-in-keychain
          

  -v, --verbose...
          Increase log verbosity (-v = debug, -vv = trace + circuit call traces in `moonproof test`, -vvv = full IR execution traces)

  -q, --quiet...
          Decrease log verbosity (-q = warn, -qq = error)

      --ttl <TTL>
          Override the configured keychain TTL (e.g. `1h`, `30m`, `8h`)

      --output <output_mode>
          Output format for command results (`human` or `json`)

          Possible values:
          - human: Styled human-readable output (tables, status badges, hints)
          - json:  Machine-readable JSON on stdout; diagnostics strictly on stderr
          
          [env: MOONPROOF_OUTPUT=]
          [default: human]

      --json
          Shorthand for `--output json` (applies to every subcommand)

      --color <COLOR>
          When to use ANSI colors in human output (`auto`, `always`, `never`)

          Possible values:
          - auto:   Enable color when stdout/stderr is a TTY and `NO_COLOR` is unset
          - always: Always emit ANSI color escapes
          - never:  Never emit ANSI color escapes
          
          [default: auto]

      --log-format <LOG_FORMAT>
          Diagnostic log format on stderr
          
          [default: human]
          [possible values: human, json]

      --no-keychain
          Bypass the OS keychain for this invocation; never read a cached unlock and never store a new one

  -y, --yes
          Skip every interactive confirmation prompt. Required for non-interactive automation against mainnet (where the wallet otherwise asks `[y/N]` before broadcasting). Also settable via the `MOONPROOF_ASSUME_YES=1` env var

  -h, --help
          Print help (see a summary with '-h')

  -V, --version
          Print version
```

##### `moonproof wallet lock`

```text
Purge a cached unlock from the OS keychain

Usage: moonproof wallet lock [OPTIONS] <NAME>

Arguments:
  <NAME>
          

Options:
  -v, --verbose...
          Increase log verbosity (-v = debug, -vv = trace + circuit call traces in `moonproof test`, -vvv = full IR execution traces)

  -q, --quiet...
          Decrease log verbosity (-q = warn, -qq = error)

      --output <output_mode>
          Output format for command results (`human` or `json`)

          Possible values:
          - human: Styled human-readable output (tables, status badges, hints)
          - json:  Machine-readable JSON on stdout; diagnostics strictly on stderr
          
          [env: MOONPROOF_OUTPUT=]
          [default: human]

      --json
          Shorthand for `--output json` (applies to every subcommand)

      --color <COLOR>
          When to use ANSI colors in human output (`auto`, `always`, `never`)

          Possible values:
          - auto:   Enable color when stdout/stderr is a TTY and `NO_COLOR` is unset
          - always: Always emit ANSI color escapes
          - never:  Never emit ANSI color escapes
          
          [default: auto]

      --log-format <LOG_FORMAT>
          Diagnostic log format on stderr
          
          [default: human]
          [possible values: human, json]

      --no-keychain
          Bypass the OS keychain for this invocation; never read a cached unlock and never store a new one

  -y, --yes
          Skip every interactive confirmation prompt. Required for non-interactive automation against mainnet (where the wallet otherwise asks `[y/N]` before broadcasting). Also settable via the `MOONPROOF_ASSUME_YES=1` env var

  -h, --help
          Print help (see a summary with '-h')

  -V, --version
          Print version
```

##### `moonproof wallet export-pubkeys`

```text
Print public keys / addresses for a wallet (no password required)

Usage: moonproof wallet export-pubkeys [OPTIONS] <NAME>

Arguments:
  <NAME>
          

Options:
      --format <FORMAT>
          [default: bech32]
          [possible values: bech32, hex, json]

  -v, --verbose...
          Increase log verbosity (-v = debug, -vv = trace + circuit call traces in `moonproof test`, -vvv = full IR execution traces)

  -q, --quiet...
          Decrease log verbosity (-q = warn, -qq = error)

      --output <output_mode>
          Output format for command results (`human` or `json`)

          Possible values:
          - human: Styled human-readable output (tables, status badges, hints)
          - json:  Machine-readable JSON on stdout; diagnostics strictly on stderr
          
          [env: MOONPROOF_OUTPUT=]
          [default: human]

      --json
          Shorthand for `--output json` (applies to every subcommand)

      --color <COLOR>
          When to use ANSI colors in human output (`auto`, `always`, `never`)

          Possible values:
          - auto:   Enable color when stdout/stderr is a TTY and `NO_COLOR` is unset
          - always: Always emit ANSI color escapes
          - never:  Never emit ANSI color escapes
          
          [default: auto]

      --log-format <LOG_FORMAT>
          Diagnostic log format on stderr
          
          [default: human]
          [possible values: human, json]

      --no-keychain
          Bypass the OS keychain for this invocation; never read a cached unlock and never store a new one

  -y, --yes
          Skip every interactive confirmation prompt. Required for non-interactive automation against mainnet (where the wallet otherwise asks `[y/N]` before broadcasting). Also settable via the `MOONPROOF_ASSUME_YES=1` env var

  -h, --help
          Print help (see a summary with '-h')

  -V, --version
          Print version
```

##### `moonproof wallet address`

```text
Print the configured wallet's bech32 address(es)

Usage: moonproof wallet address [OPTIONS]

Options:
  -v, --verbose...
          Increase log verbosity (-v = debug, -vv = trace + circuit call traces in `moonproof test`, -vvv = full IR execution traces)

      --wallet <KEYSTORE>
          Wallet name; defaults to `[wallet] default_wallet` in config

  -q, --quiet...
          Decrease log verbosity (-q = warn, -qq = error)

      --role <ROLE>
          [default: all]
          [possible values: night, dust, shielded, all]

      --output <output_mode>
          Output format for command results (`human` or `json`)

          Possible values:
          - human: Styled human-readable output (tables, status badges, hints)
          - json:  Machine-readable JSON on stdout; diagnostics strictly on stderr
          
          [env: MOONPROOF_OUTPUT=]
          [default: human]

      --json
          Shorthand for `--output json` (applies to every subcommand)

      --color <COLOR>
          When to use ANSI colors in human output (`auto`, `always`, `never`)

          Possible values:
          - auto:   Enable color when stdout/stderr is a TTY and `NO_COLOR` is unset
          - always: Always emit ANSI color escapes
          - never:  Never emit ANSI color escapes
          
          [default: auto]

      --log-format <LOG_FORMAT>
          Diagnostic log format on stderr
          
          [default: human]
          [possible values: human, json]

      --no-keychain
          Bypass the OS keychain for this invocation; never read a cached unlock and never store a new one

  -y, --yes
          Skip every interactive confirmation prompt. Required for non-interactive automation against mainnet (where the wallet otherwise asks `[y/N]` before broadcasting). Also settable via the `MOONPROOF_ASSUME_YES=1` env var

  -h, --help
          Print help (see a summary with '-h')

  -V, --version
          Print version
```

##### `moonproof wallet balance`

```text
Print the configured wallet's balances by token

Usage: moonproof wallet balance [OPTIONS]

Options:
  -v, --verbose...
          Increase log verbosity (-v = debug, -vv = trace + circuit call traces in `moonproof test`, -vvv = full IR execution traces)

      --wallet <KEYSTORE>
          

      --network <NETWORK>
          Network preset name from `[networks.<name>]` in config

  -q, --quiet...
          Decrease log verbosity (-q = warn, -qq = error)

      --output <output_mode>
          Output format for command results (`human` or `json`)

          Possible values:
          - human: Styled human-readable output (tables, status badges, hints)
          - json:  Machine-readable JSON on stdout; diagnostics strictly on stderr
          
          [env: MOONPROOF_OUTPUT=]
          [default: human]

      --json
          Shorthand for `--output json` (applies to every subcommand)

      --color <COLOR>
          When to use ANSI colors in human output (`auto`, `always`, `never`)

          Possible values:
          - auto:   Enable color when stdout/stderr is a TTY and `NO_COLOR` is unset
          - always: Always emit ANSI color escapes
          - never:  Never emit ANSI color escapes
          
          [default: auto]

      --log-format <LOG_FORMAT>
          Diagnostic log format on stderr
          
          [default: human]
          [possible values: human, json]

      --no-keychain
          Bypass the OS keychain for this invocation; never read a cached unlock and never store a new one

  -y, --yes
          Skip every interactive confirmation prompt. Required for non-interactive automation against mainnet (where the wallet otherwise asks `[y/N]` before broadcasting). Also settable via the `MOONPROOF_ASSUME_YES=1` env var

  -h, --help
          Print help (see a summary with '-h')

  -V, --version
          Print version
```

##### `moonproof wallet transfer`

```text
Build, sign, submit, and wait for a transfer

Usage: moonproof wallet transfer [OPTIONS] <ADDRESS> <AMOUNT>

Arguments:
  <ADDRESS>
          Recipient bech32 address

  <AMOUNT>
          Amount in smallest units of the chosen token

Options:
      --token <TOKEN>
          Token to transfer: `NIGHT`, `dust`, or a hex-encoded token type
          
          [default: NIGHT]

  -v, --verbose...
          Increase log verbosity (-v = debug, -vv = trace + circuit call traces in `moonproof test`, -vvv = full IR execution traces)

      --memo <MEMO>
          

  -q, --quiet...
          Decrease log verbosity (-q = warn, -qq = error)

      --output <output_mode>
          Output format for command results (`human` or `json`)

          Possible values:
          - human: Styled human-readable output (tables, status badges, hints)
          - json:  Machine-readable JSON on stdout; diagnostics strictly on stderr
          
          [env: MOONPROOF_OUTPUT=]
          [default: human]

      --wait <WAIT>
          Submission wait-stage. Defaults to the network-appropriate stage when omitted: `finalized` for fund-class networks (mainnet, preprod), `in-block` for everything else
          
          [possible values: submitted, in-block, finalized]

      --json
          Shorthand for `--output json` (applies to every subcommand)

      --wallet <KEYSTORE>
          

      --color <COLOR>
          When to use ANSI colors in human output (`auto`, `always`, `never`)

          Possible values:
          - auto:   Enable color when stdout/stderr is a TTY and `NO_COLOR` is unset
          - always: Always emit ANSI color escapes
          - never:  Never emit ANSI color escapes
          
          [default: auto]

      --log-format <LOG_FORMAT>
          Diagnostic log format on stderr
          
          [default: human]
          [possible values: human, json]

      --no-keychain
          Bypass the OS keychain for this invocation; never read a cached unlock and never store a new one

  -y, --yes
          Skip every interactive confirmation prompt. Required for non-interactive automation against mainnet (where the wallet otherwise asks `[y/N]` before broadcasting). Also settable via the `MOONPROOF_ASSUME_YES=1` env var

  -h, --help
          Print help (see a summary with '-h')

  -V, --version
          Print version
```

##### `moonproof wallet register-dust`

```text
Register the wallet's NIGHT UTXOs for DUST generation

Usage: moonproof wallet register-dust [OPTIONS]

Options:
  -v, --verbose...
          Increase log verbosity (-v = debug, -vv = trace + circuit call traces in `moonproof test`, -vvv = full IR execution traces)

      --wallet <KEYSTORE>
          

      --no-wait
          Return as soon as the registration tx lands without polling the indexer for the first DUST accrual. Useful for scripted flows that drive the wait separately

  -q, --quiet...
          Decrease log verbosity (-q = warn, -qq = error)

      --output <output_mode>
          Output format for command results (`human` or `json`)

          Possible values:
          - human: Styled human-readable output (tables, status badges, hints)
          - json:  Machine-readable JSON on stdout; diagnostics strictly on stderr
          
          [env: MOONPROOF_OUTPUT=]
          [default: human]

      --json
          Shorthand for `--output json` (applies to every subcommand)

      --color <COLOR>
          When to use ANSI colors in human output (`auto`, `always`, `never`)

          Possible values:
          - auto:   Enable color when stdout/stderr is a TTY and `NO_COLOR` is unset
          - always: Always emit ANSI color escapes
          - never:  Never emit ANSI color escapes
          
          [default: auto]

      --log-format <LOG_FORMAT>
          Diagnostic log format on stderr
          
          [default: human]
          [possible values: human, json]

      --no-keychain
          Bypass the OS keychain for this invocation; never read a cached unlock and never store a new one

  -y, --yes
          Skip every interactive confirmation prompt. Required for non-interactive automation against mainnet (where the wallet otherwise asks `[y/N]` before broadcasting). Also settable via the `MOONPROOF_ASSUME_YES=1` env var

  -h, --help
          Print help (see a summary with '-h')

  -V, --version
          Print version
```

##### `moonproof wallet coins`

```text
List the wallet's shielded coins (nonce, color, value, `mt_index`)

Usage: moonproof wallet coins [OPTIONS]

Options:
  -v, --verbose...
          Increase log verbosity (-v = debug, -vv = trace + circuit call traces in `moonproof test`, -vvv = full IR execution traces)

      --wallet <KEYSTORE>
          Wallet name; defaults to `[wallet] default_wallet`

  -q, --quiet...
          Decrease log verbosity (-q = warn, -qq = error)

      --token <TOKEN>
          Restrict to one token color (`NIGHT` or hex `ShieldedTokenType`)
          
          [default: all]

      --network <NETWORK>
          Network preset name; defaults to `default_network`

      --output <output_mode>
          Output format for command results (`human` or `json`)

          Possible values:
          - human: Styled human-readable output (tables, status badges, hints)
          - json:  Machine-readable JSON on stdout; diagnostics strictly on stderr
          
          [env: MOONPROOF_OUTPUT=]
          [default: human]

      --include-spent
          Include locally-pending spent coins in the listing

      --json
          Shorthand for `--output json` (applies to every subcommand)

      --color <COLOR>
          When to use ANSI colors in human output (`auto`, `always`, `never`)

          Possible values:
          - auto:   Enable color when stdout/stderr is a TTY and `NO_COLOR` is unset
          - always: Always emit ANSI color escapes
          - never:  Never emit ANSI color escapes
          
          [default: auto]

      --log-format <LOG_FORMAT>
          Diagnostic log format on stderr
          
          [default: human]
          [possible values: human, json]

      --no-keychain
          Bypass the OS keychain for this invocation; never read a cached unlock and never store a new one

  -y, --yes
          Skip every interactive confirmation prompt. Required for non-interactive automation against mainnet (where the wallet otherwise asks `[y/N]` before broadcasting). Also settable via the `MOONPROOF_ASSUME_YES=1` env var

  -h, --help
          Print help (see a summary with '-h')

  -V, --version
          Print version
```

##### `moonproof wallet account`

```text
Manage the project-level [accounts] aliases

Usage: moonproof wallet account [OPTIONS] <COMMAND>

Commands:
  add     Add a named test account to [accounts]
  list    List configured test accounts (resolved across config layers)
  show    Show one account's source style + resolved address + layer
  remove  Remove a test account from the chosen scope

Options:
  -v, --verbose...
          Increase log verbosity (-v = debug, -vv = trace + circuit call traces in `moonproof test`, -vvv = full IR execution traces)

  -q, --quiet...
          Decrease log verbosity (-q = warn, -qq = error)

      --output <output_mode>
          Output format for command results (`human` or `json`)

          Possible values:
          - human: Styled human-readable output (tables, status badges, hints)
          - json:  Machine-readable JSON on stdout; diagnostics strictly on stderr
          
          [env: MOONPROOF_OUTPUT=]
          [default: human]

      --json
          Shorthand for `--output json` (applies to every subcommand)

      --color <COLOR>
          When to use ANSI colors in human output (`auto`, `always`, `never`)

          Possible values:
          - auto:   Enable color when stdout/stderr is a TTY and `NO_COLOR` is unset
          - always: Always emit ANSI color escapes
          - never:  Never emit ANSI color escapes
          
          [default: auto]

      --log-format <LOG_FORMAT>
          Diagnostic log format on stderr
          
          [default: human]
          [possible values: human, json]

      --no-keychain
          Bypass the OS keychain for this invocation; never read a cached unlock and never store a new one

  -y, --yes
          Skip every interactive confirmation prompt. Required for non-interactive automation against mainnet (where the wallet otherwise asks `[y/N]` before broadcasting). Also settable via the `MOONPROOF_ASSUME_YES=1` env var

  -h, --help
          Print help (see a summary with '-h')

  -V, --version
          Print version
```

##### `moonproof wallet sync`

```text
Sync the wallet against the indexer and persist a snapshot to the disk private-state store. Loads any prior snapshot, resumes sync, saves the updated snapshot. Other commands (balance/transfer/deploy/...) re-sync from scratch on every run; this is the explicit "fetch + persist" path for callers that want to warm the cache

Usage: moonproof wallet sync [OPTIONS]

Options:
  -v, --verbose...
          Increase log verbosity (-v = debug, -vv = trace + circuit call traces in `moonproof test`, -vvv = full IR execution traces)

      --wallet <KEYSTORE>
          Wallet name; defaults to `[wallet] default_wallet`

      --network <NETWORK>
          Network preset name from `[networks.<name>]`. Defaults to `default_network`

  -q, --quiet...
          Decrease log verbosity (-q = warn, -qq = error)

      --output <output_mode>
          Output format for command results (`human` or `json`)

          Possible values:
          - human: Styled human-readable output (tables, status badges, hints)
          - json:  Machine-readable JSON on stdout; diagnostics strictly on stderr
          
          [env: MOONPROOF_OUTPUT=]
          [default: human]

      --watch
          Continuously re-sync at `--interval` until interrupted (Ctrl-C). Without this flag the command runs one sync and exits

      --interval <INTERVAL>
          Polling interval used by `--watch` (default `30s`)
          
          [default: 30s]

      --json
          Shorthand for `--output json` (applies to every subcommand)

      --color <COLOR>
          When to use ANSI colors in human output (`auto`, `always`, `never`)

          Possible values:
          - auto:   Enable color when stdout/stderr is a TTY and `NO_COLOR` is unset
          - always: Always emit ANSI color escapes
          - never:  Never emit ANSI color escapes
          
          [default: auto]

      --log-format <LOG_FORMAT>
          Diagnostic log format on stderr
          
          [default: human]
          [possible values: human, json]

      --no-keychain
          Bypass the OS keychain for this invocation; never read a cached unlock and never store a new one

  -y, --yes
          Skip every interactive confirmation prompt. Required for non-interactive automation against mainnet (where the wallet otherwise asks `[y/N]` before broadcasting). Also settable via the `MOONPROOF_ASSUME_YES=1` env var

  -h, --help
          Print help (see a summary with '-h')

  -V, --version
          Print version
```

##### `moonproof wallet pending`

```text
List pending + finalized transactions recorded by prior submissions in the disk store

Usage: moonproof wallet pending [OPTIONS]

Options:
  -v, --verbose...
          Increase log verbosity (-v = debug, -vv = trace + circuit call traces in `moonproof test`, -vvv = full IR execution traces)

      --wallet <KEYSTORE>
          

      --network <NETWORK>
          

  -q, --quiet...
          Decrease log verbosity (-q = warn, -qq = error)

      --only-pending
          Filter to only entries still in flight (no chain result yet)

      --output <output_mode>
          Output format for command results (`human` or `json`)

          Possible values:
          - human: Styled human-readable output (tables, status badges, hints)
          - json:  Machine-readable JSON on stdout; diagnostics strictly on stderr
          
          [env: MOONPROOF_OUTPUT=]
          [default: human]

      --json
          Shorthand for `--output json` (applies to every subcommand)

      --color <COLOR>
          When to use ANSI colors in human output (`auto`, `always`, `never`)

          Possible values:
          - auto:   Enable color when stdout/stderr is a TTY and `NO_COLOR` is unset
          - always: Always emit ANSI color escapes
          - never:  Never emit ANSI color escapes
          
          [default: auto]

      --log-format <LOG_FORMAT>
          Diagnostic log format on stderr
          
          [default: human]
          [possible values: human, json]

      --no-keychain
          Bypass the OS keychain for this invocation; never read a cached unlock and never store a new one

  -y, --yes
          Skip every interactive confirmation prompt. Required for non-interactive automation against mainnet (where the wallet otherwise asks `[y/N]` before broadcasting). Also settable via the `MOONPROOF_ASSUME_YES=1` env var

  -h, --help
          Print help (see a summary with '-h')

  -V, --version
          Print version
```

##### `moonproof wallet history`

```text
List transaction-history entries recorded by prior submissions in the disk store

Usage: moonproof wallet history [OPTIONS]

Options:
  -v, --verbose...
          Increase log verbosity (-v = debug, -vv = trace + circuit call traces in `moonproof test`, -vvv = full IR execution traces)

      --wallet <KEYSTORE>
          

      --network <NETWORK>
          

  -q, --quiet...
          Decrease log verbosity (-q = warn, -qq = error)

      --output <output_mode>
          Output format for command results (`human` or `json`)

          Possible values:
          - human: Styled human-readable output (tables, status badges, hints)
          - json:  Machine-readable JSON on stdout; diagnostics strictly on stderr
          
          [env: MOONPROOF_OUTPUT=]
          [default: human]

      --json
          Shorthand for `--output json` (applies to every subcommand)

      --color <COLOR>
          When to use ANSI colors in human output (`auto`, `always`, `never`)

          Possible values:
          - auto:   Enable color when stdout/stderr is a TTY and `NO_COLOR` is unset
          - always: Always emit ANSI color escapes
          - never:  Never emit ANSI color escapes
          
          [default: auto]

      --log-format <LOG_FORMAT>
          Diagnostic log format on stderr
          
          [default: human]
          [possible values: human, json]

      --no-keychain
          Bypass the OS keychain for this invocation; never read a cached unlock and never store a new one

  -y, --yes
          Skip every interactive confirmation prompt. Required for non-interactive automation against mainnet (where the wallet otherwise asks `[y/N]` before broadcasting). Also settable via the `MOONPROOF_ASSUME_YES=1` env var

  -h, --help
          Print help (see a summary with '-h')

  -V, --version
          Print version
```

##### `moonproof wallet rotate-password`

```text
Re-encrypt a wallet under a new password

Usage: moonproof wallet rotate-password [OPTIONS] <NAME>

Arguments:
  <NAME>
          

Options:
  -v, --verbose...
          Increase log verbosity (-v = debug, -vv = trace + circuit call traces in `moonproof test`, -vvv = full IR execution traces)

  -q, --quiet...
          Decrease log verbosity (-q = warn, -qq = error)

      --output <output_mode>
          Output format for command results (`human` or `json`)

          Possible values:
          - human: Styled human-readable output (tables, status badges, hints)
          - json:  Machine-readable JSON on stdout; diagnostics strictly on stderr
          
          [env: MOONPROOF_OUTPUT=]
          [default: human]

      --json
          Shorthand for `--output json` (applies to every subcommand)

      --color <COLOR>
          When to use ANSI colors in human output (`auto`, `always`, `never`)

          Possible values:
          - auto:   Enable color when stdout/stderr is a TTY and `NO_COLOR` is unset
          - always: Always emit ANSI color escapes
          - never:  Never emit ANSI color escapes
          
          [default: auto]

      --log-format <LOG_FORMAT>
          Diagnostic log format on stderr
          
          [default: human]
          [possible values: human, json]

      --no-keychain
          Bypass the OS keychain for this invocation; never read a cached unlock and never store a new one

  -y, --yes
          Skip every interactive confirmation prompt. Required for non-interactive automation against mainnet (where the wallet otherwise asks `[y/N]` before broadcasting). Also settable via the `MOONPROOF_ASSUME_YES=1` env var

  -h, --help
          Print help (see a summary with '-h')

  -V, --version
          Print version
```

##### `moonproof wallet export-seed`

```text
Print the wallet's seed (hex). Requires explicit --confirm. The seed is unrecoverable secret material — handle with care

Usage: moonproof wallet export-seed [OPTIONS] <NAME>

Arguments:
  <NAME>
          

Options:
      --confirm
          Required acknowledgement that the operator understands the seed is sensitive material. Without this flag the command refuses

  -v, --verbose...
          Increase log verbosity (-v = debug, -vv = trace + circuit call traces in `moonproof test`, -vvv = full IR execution traces)

  -q, --quiet...
          Decrease log verbosity (-q = warn, -qq = error)

      --output <output_mode>
          Output format for command results (`human` or `json`)

          Possible values:
          - human: Styled human-readable output (tables, status badges, hints)
          - json:  Machine-readable JSON on stdout; diagnostics strictly on stderr
          
          [env: MOONPROOF_OUTPUT=]
          [default: human]

      --json
          Shorthand for `--output json` (applies to every subcommand)

      --color <COLOR>
          When to use ANSI colors in human output (`auto`, `always`, `never`)

          Possible values:
          - auto:   Enable color when stdout/stderr is a TTY and `NO_COLOR` is unset
          - always: Always emit ANSI color escapes
          - never:  Never emit ANSI color escapes
          
          [default: auto]

      --log-format <LOG_FORMAT>
          Diagnostic log format on stderr
          
          [default: human]
          [possible values: human, json]

      --no-keychain
          Bypass the OS keychain for this invocation; never read a cached unlock and never store a new one

  -y, --yes
          Skip every interactive confirmation prompt. Required for non-interactive automation against mainnet (where the wallet otherwise asks `[y/N]` before broadcasting). Also settable via the `MOONPROOF_ASSUME_YES=1` env var

  -h, --help
          Print help (see a summary with '-h')

  -V, --version
          Print version
```

##### `moonproof wallet sign`

```text
Sign an off-chain message with the wallet's signing key

Usage: moonproof wallet sign [OPTIONS] <MESSAGE>

Arguments:
  <MESSAGE>
          The message to sign. Interpretation depends on `--encoding`

Options:
      --encoding <ENCODING>
          `text` (default): sign the UTF-8 bytes verbatim. `hex` / `base64`: decode first. `file`: treat `<message>` as a path; sign its raw bytes
          
          [default: text]
          [possible values: text, hex, base64, file]

  -v, --verbose...
          Increase log verbosity (-v = debug, -vv = trace + circuit call traces in `moonproof test`, -vvv = full IR execution traces)

  -q, --quiet...
          Decrease log verbosity (-q = warn, -qq = error)

      --wallet <KEYSTORE>
          

      --output <output_mode>
          Output format for command results (`human` or `json`)

          Possible values:
          - human: Styled human-readable output (tables, status badges, hints)
          - json:  Machine-readable JSON on stdout; diagnostics strictly on stderr
          
          [env: MOONPROOF_OUTPUT=]
          [default: human]

      --json
          Shorthand for `--output json` (applies to every subcommand)

      --color <COLOR>
          When to use ANSI colors in human output (`auto`, `always`, `never`)

          Possible values:
          - auto:   Enable color when stdout/stderr is a TTY and `NO_COLOR` is unset
          - always: Always emit ANSI color escapes
          - never:  Never emit ANSI color escapes
          
          [default: auto]

      --log-format <LOG_FORMAT>
          Diagnostic log format on stderr
          
          [default: human]
          [possible values: human, json]

      --no-keychain
          Bypass the OS keychain for this invocation; never read a cached unlock and never store a new one

  -y, --yes
          Skip every interactive confirmation prompt. Required for non-interactive automation against mainnet (where the wallet otherwise asks `[y/N]` before broadcasting). Also settable via the `MOONPROOF_ASSUME_YES=1` env var

  -h, --help
          Print help (see a summary with '-h')

  -V, --version
          Print version
```

##### `moonproof wallet verify`

```text
Verify an off-chain message signature against a verifying key

Usage: moonproof wallet verify [OPTIONS] --signature <SIGNATURE> --verifying-key <VERIFYING_KEY> <MESSAGE>

Arguments:
  <MESSAGE>
          The signed message. Interpretation depends on `--encoding`

Options:
      --signature <SIGNATURE>
          Hex-encoded signature produced by `wallet sign`

  -v, --verbose...
          Increase log verbosity (-v = debug, -vv = trace + circuit call traces in `moonproof test`, -vvv = full IR execution traces)

  -q, --quiet...
          Decrease log verbosity (-q = warn, -qq = error)

      --verifying-key <VERIFYING_KEY>
          Hex-encoded verifying key

      --encoding <ENCODING>
          [default: text]
          [possible values: text, hex, base64, file]

      --output <output_mode>
          Output format for command results (`human` or `json`)

          Possible values:
          - human: Styled human-readable output (tables, status badges, hints)
          - json:  Machine-readable JSON on stdout; diagnostics strictly on stderr
          
          [env: MOONPROOF_OUTPUT=]
          [default: human]

      --json
          Shorthand for `--output json` (applies to every subcommand)

      --scheme <SCHEME>
          Signature scheme, as `wallet sign` reports it: `schnorr_bip340` (default) or `ecdsa_secp256k1_sha256`

      --color <COLOR>
          When to use ANSI colors in human output (`auto`, `always`, `never`)

          Possible values:
          - auto:   Enable color when stdout/stderr is a TTY and `NO_COLOR` is unset
          - always: Always emit ANSI color escapes
          - never:  Never emit ANSI color escapes
          
          [default: auto]

      --log-format <LOG_FORMAT>
          Diagnostic log format on stderr
          
          [default: human]
          [possible values: human, json]

      --no-keychain
          Bypass the OS keychain for this invocation; never read a cached unlock and never store a new one

  -y, --yes
          Skip every interactive confirmation prompt. Required for non-interactive automation against mainnet (where the wallet otherwise asks `[y/N]` before broadcasting). Also settable via the `MOONPROOF_ASSUME_YES=1` env var

  -h, --help
          Print help (see a summary with '-h')

  -V, --version
          Print version
```

##### `moonproof wallet deregister-dust`

```text
Inverse of `register-dust`: free the wallet's NIGHT UTXO registration so it stops generating DUST

Usage: moonproof wallet deregister-dust [OPTIONS]

Options:
  -v, --verbose...
          Increase log verbosity (-v = debug, -vv = trace + circuit call traces in `moonproof test`, -vvv = full IR execution traces)

      --wallet <KEYSTORE>
          

      --no-wait
          Return as soon as the deregistration tx lands without polling the indexer for the spent-flag to clear

  -q, --quiet...
          Decrease log verbosity (-q = warn, -qq = error)

      --output <output_mode>
          Output format for command results (`human` or `json`)

          Possible values:
          - human: Styled human-readable output (tables, status badges, hints)
          - json:  Machine-readable JSON on stdout; diagnostics strictly on stderr
          
          [env: MOONPROOF_OUTPUT=]
          [default: human]

      --json
          Shorthand for `--output json` (applies to every subcommand)

      --color <COLOR>
          When to use ANSI colors in human output (`auto`, `always`, `never`)

          Possible values:
          - auto:   Enable color when stdout/stderr is a TTY and `NO_COLOR` is unset
          - always: Always emit ANSI color escapes
          - never:  Never emit ANSI color escapes
          
          [default: auto]

      --log-format <LOG_FORMAT>
          Diagnostic log format on stderr
          
          [default: human]
          [possible values: human, json]

      --no-keychain
          Bypass the OS keychain for this invocation; never read a cached unlock and never store a new one

  -y, --yes
          Skip every interactive confirmation prompt. Required for non-interactive automation against mainnet (where the wallet otherwise asks `[y/N]` before broadcasting). Also settable via the `MOONPROOF_ASSUME_YES=1` env var

  -h, --help
          Print help (see a summary with '-h')

  -V, --version
          Print version
```

##### `moonproof wallet use`

```text
Set the active default wallet for subsequent commands. Writes `[wallet] default_wallet` to the user-scope config so every later `--wallet`-defaulting command picks the chosen wallet without re-typing it

Usage: moonproof wallet use [OPTIONS] <NAME>

Arguments:
  <NAME>
          Wallet name to mark as default. Must already exist on disk (created via `wallet new` / `wallet import`)

Options:
      --scope <SCOPE>
          Write to project-scope config instead of the user-scope config
          
          [default: user]
          [possible values: project, user]

  -v, --verbose...
          Increase log verbosity (-v = debug, -vv = trace + circuit call traces in `moonproof test`, -vvv = full IR execution traces)

  -q, --quiet...
          Decrease log verbosity (-q = warn, -qq = error)

      --output <output_mode>
          Output format for command results (`human` or `json`)

          Possible values:
          - human: Styled human-readable output (tables, status badges, hints)
          - json:  Machine-readable JSON on stdout; diagnostics strictly on stderr
          
          [env: MOONPROOF_OUTPUT=]
          [default: human]

      --json
          Shorthand for `--output json` (applies to every subcommand)

      --color <COLOR>
          When to use ANSI colors in human output (`auto`, `always`, `never`)

          Possible values:
          - auto:   Enable color when stdout/stderr is a TTY and `NO_COLOR` is unset
          - always: Always emit ANSI color escapes
          - never:  Never emit ANSI color escapes
          
          [default: auto]

      --log-format <LOG_FORMAT>
          Diagnostic log format on stderr
          
          [default: human]
          [possible values: human, json]

      --no-keychain
          Bypass the OS keychain for this invocation; never read a cached unlock and never store a new one

  -y, --yes
          Skip every interactive confirmation prompt. Required for non-interactive automation against mainnet (where the wallet otherwise asks `[y/N]` before broadcasting). Also settable via the `MOONPROOF_ASSUME_YES=1` env var

  -h, --help
          Print help (see a summary with '-h')

  -V, --version
          Print version
```

##### `moonproof wallet migrate`

```text
Re-encrypt a wallet under the current default KDF parameters

Usage: moonproof wallet migrate [OPTIONS] <NAME>

Arguments:
  <NAME>
          

Options:
  -v, --verbose...
          Increase log verbosity (-v = debug, -vv = trace + circuit call traces in `moonproof test`, -vvv = full IR execution traces)

  -q, --quiet...
          Decrease log verbosity (-q = warn, -qq = error)

      --output <output_mode>
          Output format for command results (`human` or `json`)

          Possible values:
          - human: Styled human-readable output (tables, status badges, hints)
          - json:  Machine-readable JSON on stdout; diagnostics strictly on stderr
          
          [env: MOONPROOF_OUTPUT=]
          [default: human]

      --json
          Shorthand for `--output json` (applies to every subcommand)

      --color <COLOR>
          When to use ANSI colors in human output (`auto`, `always`, `never`)

          Possible values:
          - auto:   Enable color when stdout/stderr is a TTY and `NO_COLOR` is unset
          - always: Always emit ANSI color escapes
          - never:  Never emit ANSI color escapes
          
          [default: auto]

      --log-format <LOG_FORMAT>
          Diagnostic log format on stderr
          
          [default: human]
          [possible values: human, json]

      --no-keychain
          Bypass the OS keychain for this invocation; never read a cached unlock and never store a new one

  -y, --yes
          Skip every interactive confirmation prompt. Required for non-interactive automation against mainnet (where the wallet otherwise asks `[y/N]` before broadcasting). Also settable via the `MOONPROOF_ASSUME_YES=1` env var

  -h, --help
          Print help (see a summary with '-h')

  -V, --version
          Print version
```

##### `moonproof wallet verify-file`

```text
Validate the wallet file's on-disk format integrity without decrypting it

Usage: moonproof wallet verify-file [OPTIONS] <NAME>

Arguments:
  <NAME>
          

Options:
  -v, --verbose...
          Increase log verbosity (-v = debug, -vv = trace + circuit call traces in `moonproof test`, -vvv = full IR execution traces)

  -q, --quiet...
          Decrease log verbosity (-q = warn, -qq = error)

      --output <output_mode>
          Output format for command results (`human` or `json`)

          Possible values:
          - human: Styled human-readable output (tables, status badges, hints)
          - json:  Machine-readable JSON on stdout; diagnostics strictly on stderr
          
          [env: MOONPROOF_OUTPUT=]
          [default: human]

      --json
          Shorthand for `--output json` (applies to every subcommand)

      --color <COLOR>
          When to use ANSI colors in human output (`auto`, `always`, `never`)

          Possible values:
          - auto:   Enable color when stdout/stderr is a TTY and `NO_COLOR` is unset
          - always: Always emit ANSI color escapes
          - never:  Never emit ANSI color escapes
          
          [default: auto]

      --log-format <LOG_FORMAT>
          Diagnostic log format on stderr
          
          [default: human]
          [possible values: human, json]

      --no-keychain
          Bypass the OS keychain for this invocation; never read a cached unlock and never store a new one

  -y, --yes
          Skip every interactive confirmation prompt. Required for non-interactive automation against mainnet (where the wallet otherwise asks `[y/N]` before broadcasting). Also settable via the `MOONPROOF_ASSUME_YES=1` env var

  -h, --help
          Print help (see a summary with '-h')

  -V, --version
          Print version
```

##### `moonproof wallet path`

```text
Print the wallet file path on disk

Usage: moonproof wallet path [OPTIONS] <NAME>

Arguments:
  <NAME>
          

Options:
  -v, --verbose...
          Increase log verbosity (-v = debug, -vv = trace + circuit call traces in `moonproof test`, -vvv = full IR execution traces)

  -q, --quiet...
          Decrease log verbosity (-q = warn, -qq = error)

      --output <output_mode>
          Output format for command results (`human` or `json`)

          Possible values:
          - human: Styled human-readable output (tables, status badges, hints)
          - json:  Machine-readable JSON on stdout; diagnostics strictly on stderr
          
          [env: MOONPROOF_OUTPUT=]
          [default: human]

      --json
          Shorthand for `--output json` (applies to every subcommand)

      --color <COLOR>
          When to use ANSI colors in human output (`auto`, `always`, `never`)

          Possible values:
          - auto:   Enable color when stdout/stderr is a TTY and `NO_COLOR` is unset
          - always: Always emit ANSI color escapes
          - never:  Never emit ANSI color escapes
          
          [default: auto]

      --log-format <LOG_FORMAT>
          Diagnostic log format on stderr
          
          [default: human]
          [possible values: human, json]

      --no-keychain
          Bypass the OS keychain for this invocation; never read a cached unlock and never store a new one

  -y, --yes
          Skip every interactive confirmation prompt. Required for non-interactive automation against mainnet (where the wallet otherwise asks `[y/N]` before broadcasting). Also settable via the `MOONPROOF_ASSUME_YES=1` env var

  -h, --help
          Print help (see a summary with '-h')

  -V, --version
          Print version
```

##### `moonproof wallet serve`

```text
Run the HTTP wallet host: keeps this wallet continuously synced and exposes balance / transfer / sign endpoints to local web services

Usage: moonproof wallet serve [OPTIONS]

Options:
  -v, --verbose...
          Increase log verbosity (-v = debug, -vv = trace + circuit call traces in `moonproof test`, -vvv = full IR execution traces)

      --wallet <KEYSTORE>
          Wallet name; defaults to `[wallet] default_wallet`

      --network <NETWORK>
          Network preset name from `[networks.<name>]`. Defaults to `default_network`

  -q, --quiet...
          Decrease log verbosity (-q = warn, -qq = error)

      --bind <BIND>
          Bind address (`host:port`)
          
          [default: 127.0.0.1:6310]

      --output <output_mode>
          Output format for command results (`human` or `json`)

          Possible values:
          - human: Styled human-readable output (tables, status badges, hints)
          - json:  Machine-readable JSON on stdout; diagnostics strictly on stderr
          
          [env: MOONPROOF_OUTPUT=]
          [default: human]

      --json
          Shorthand for `--output json` (applies to every subcommand)

      --token <TOKEN>
          Require `Authorization: Bearer <token>` on every route. Also settable via `MOONPROOF_WALLET_SERVER_TOKEN`

      --color <COLOR>
          When to use ANSI colors in human output (`auto`, `always`, `never`)

          Possible values:
          - auto:   Enable color when stdout/stderr is a TTY and `NO_COLOR` is unset
          - always: Always emit ANSI color escapes
          - never:  Never emit ANSI color escapes
          
          [default: auto]

      --sync-interval <SYNC_INTERVAL>
          Interval between background delta-sync rounds
          
          [default: 3s]

      --log-format <LOG_FORMAT>
          Diagnostic log format on stderr
          
          [default: human]
          [possible values: human, json]

      --no-keychain
          Bypass the OS keychain for this invocation; never read a cached unlock and never store a new one

  -y, --yes
          Skip every interactive confirmation prompt. Required for non-interactive automation against mainnet (where the wallet otherwise asks `[y/N]` before broadcasting). Also settable via the `MOONPROOF_ASSUME_YES=1` env var

  -h, --help
          Print help (see a summary with '-h')

  -V, --version
          Print version
```

## Toolchain & Setup

### `moonproof toolchain`

```text
Install and select pinned compactc toolchain versions

Usage: moonproof toolchain [OPTIONS] <COMMAND>

Commands:
  install  Install a pinned compactc version, verifying sha256 + signature
  list     List installed compactc versions; highlight the active one
  use      Switch the active compactc version
  verify   Re-verify every installed compactc against its pin

Options:
  -v, --verbose...
          Increase log verbosity (-v = debug, -vv = trace + circuit call traces in `moonproof test`, -vvv = full IR execution traces)

  -q, --quiet...
          Decrease log verbosity (-q = warn, -qq = error)

      --output <output_mode>
          Output format for command results (`human` or `json`)

          Possible values:
          - human: Styled human-readable output (tables, status badges, hints)
          - json:  Machine-readable JSON on stdout; diagnostics strictly on stderr
          
          [env: MOONPROOF_OUTPUT=]
          [default: human]

      --json
          Shorthand for `--output json` (applies to every subcommand)

      --color <COLOR>
          When to use ANSI colors in human output (`auto`, `always`, `never`)

          Possible values:
          - auto:   Enable color when stdout/stderr is a TTY and `NO_COLOR` is unset
          - always: Always emit ANSI color escapes
          - never:  Never emit ANSI color escapes
          
          [default: auto]

      --log-format <LOG_FORMAT>
          Diagnostic log format on stderr
          
          [default: human]
          [possible values: human, json]

      --no-keychain
          Bypass the OS keychain for this invocation; never read a cached unlock and never store a new one

  -y, --yes
          Skip every interactive confirmation prompt. Required for non-interactive automation against mainnet (where the wallet otherwise asks `[y/N]` before broadcasting). Also settable via the `MOONPROOF_ASSUME_YES=1` env var

  -h, --help
          Print help (see a summary with '-h')

  -V, --version
          Print version
```

#### Subcommands

##### `moonproof toolchain install`

```text
Install a pinned compactc version, verifying sha256 + signature

Usage: moonproof toolchain install [OPTIONS] [VERSION]

Arguments:
  [VERSION]
          compactc version to install, or `latest`. Plain semver (e.g. `0.31.0`) installs the official upstream compiler — moonproof lifts its output into runtime-ir.cbor; a `…-runtime-ir.N` tag installs the runtime-ir fork. Defaults to the latest upstream release (or the pinned fork version with `--source fork`)
          
          [default: ""]

Options:
      --source <SOURCE>
          Force the release source, overriding the version-based guess: `upstream` (midnightntwrk/compact) or `fork` (salamaashoush/compact, the runtime-ir build)

          Possible values:
          - upstream: Official Midnight compiler (`midnightntwrk/compact`)
          - fork:     runtime-ir fork (`salamaashoush/compact`)

  -v, --verbose...
          Increase log verbosity (-v = debug, -vv = trace + circuit call traces in `moonproof test`, -vvv = full IR execution traces)

      --from-url <FROM_URL>
          Override release discovery — point at any `.zip` or `.tar.gz` that unpacks to a `compactc` binary

  -q, --quiet...
          Decrease log verbosity (-q = warn, -qq = error)

      --force
          Reinstall even if the version is already present (wipes the existing install dir first)

      --output <output_mode>
          Output format for command results (`human` or `json`)

          Possible values:
          - human: Styled human-readable output (tables, status badges, hints)
          - json:  Machine-readable JSON on stdout; diagnostics strictly on stderr
          
          [env: MOONPROOF_OUTPUT=]
          [default: human]

      --json
          Shorthand for `--output json` (applies to every subcommand)

      --color <COLOR>
          When to use ANSI colors in human output (`auto`, `always`, `never`)

          Possible values:
          - auto:   Enable color when stdout/stderr is a TTY and `NO_COLOR` is unset
          - always: Always emit ANSI color escapes
          - never:  Never emit ANSI color escapes
          
          [default: auto]

      --log-format <LOG_FORMAT>
          Diagnostic log format on stderr
          
          [default: human]
          [possible values: human, json]

      --no-keychain
          Bypass the OS keychain for this invocation; never read a cached unlock and never store a new one

  -y, --yes
          Skip every interactive confirmation prompt. Required for non-interactive automation against mainnet (where the wallet otherwise asks `[y/N]` before broadcasting). Also settable via the `MOONPROOF_ASSUME_YES=1` env var

  -h, --help
          Print help (see a summary with '-h')
```

##### `moonproof toolchain list`

```text
List installed compactc versions; highlight the active one

Usage: moonproof toolchain list [OPTIONS]

Options:
  -v, --verbose...
          Increase log verbosity (-v = debug, -vv = trace + circuit call traces in `moonproof test`, -vvv = full IR execution traces)

  -q, --quiet...
          Decrease log verbosity (-q = warn, -qq = error)

      --output <output_mode>
          Output format for command results (`human` or `json`)

          Possible values:
          - human: Styled human-readable output (tables, status badges, hints)
          - json:  Machine-readable JSON on stdout; diagnostics strictly on stderr
          
          [env: MOONPROOF_OUTPUT=]
          [default: human]

      --json
          Shorthand for `--output json` (applies to every subcommand)

      --color <COLOR>
          When to use ANSI colors in human output (`auto`, `always`, `never`)

          Possible values:
          - auto:   Enable color when stdout/stderr is a TTY and `NO_COLOR` is unset
          - always: Always emit ANSI color escapes
          - never:  Never emit ANSI color escapes
          
          [default: auto]

      --log-format <LOG_FORMAT>
          Diagnostic log format on stderr
          
          [default: human]
          [possible values: human, json]

      --no-keychain
          Bypass the OS keychain for this invocation; never read a cached unlock and never store a new one

  -y, --yes
          Skip every interactive confirmation prompt. Required for non-interactive automation against mainnet (where the wallet otherwise asks `[y/N]` before broadcasting). Also settable via the `MOONPROOF_ASSUME_YES=1` env var

  -h, --help
          Print help (see a summary with '-h')

  -V, --version
          Print version
```

##### `moonproof toolchain use`

```text
Switch the active compactc version

Usage: moonproof toolchain use [OPTIONS] <VERSION>

Arguments:
  <VERSION>
          

Options:
  -v, --verbose...
          Increase log verbosity (-v = debug, -vv = trace + circuit call traces in `moonproof test`, -vvv = full IR execution traces)

  -q, --quiet...
          Decrease log verbosity (-q = warn, -qq = error)

      --output <output_mode>
          Output format for command results (`human` or `json`)

          Possible values:
          - human: Styled human-readable output (tables, status badges, hints)
          - json:  Machine-readable JSON on stdout; diagnostics strictly on stderr
          
          [env: MOONPROOF_OUTPUT=]
          [default: human]

      --json
          Shorthand for `--output json` (applies to every subcommand)

      --color <COLOR>
          When to use ANSI colors in human output (`auto`, `always`, `never`)

          Possible values:
          - auto:   Enable color when stdout/stderr is a TTY and `NO_COLOR` is unset
          - always: Always emit ANSI color escapes
          - never:  Never emit ANSI color escapes
          
          [default: auto]

      --log-format <LOG_FORMAT>
          Diagnostic log format on stderr
          
          [default: human]
          [possible values: human, json]

      --no-keychain
          Bypass the OS keychain for this invocation; never read a cached unlock and never store a new one

  -y, --yes
          Skip every interactive confirmation prompt. Required for non-interactive automation against mainnet (where the wallet otherwise asks `[y/N]` before broadcasting). Also settable via the `MOONPROOF_ASSUME_YES=1` env var

  -h, --help
          Print help (see a summary with '-h')
```

##### `moonproof toolchain verify`

```text
Re-verify every installed compactc against its pin

Usage: moonproof toolchain verify [OPTIONS]

Options:
  -v, --verbose...
          Increase log verbosity (-v = debug, -vv = trace + circuit call traces in `moonproof test`, -vvv = full IR execution traces)

  -q, --quiet...
          Decrease log verbosity (-q = warn, -qq = error)

      --output <output_mode>
          Output format for command results (`human` or `json`)

          Possible values:
          - human: Styled human-readable output (tables, status badges, hints)
          - json:  Machine-readable JSON on stdout; diagnostics strictly on stderr
          
          [env: MOONPROOF_OUTPUT=]
          [default: human]

      --json
          Shorthand for `--output json` (applies to every subcommand)

      --color <COLOR>
          When to use ANSI colors in human output (`auto`, `always`, `never`)

          Possible values:
          - auto:   Enable color when stdout/stderr is a TTY and `NO_COLOR` is unset
          - always: Always emit ANSI color escapes
          - never:  Never emit ANSI color escapes
          
          [default: auto]

      --log-format <LOG_FORMAT>
          Diagnostic log format on stderr
          
          [default: human]
          [possible values: human, json]

      --no-keychain
          Bypass the OS keychain for this invocation; never read a cached unlock and never store a new one

  -y, --yes
          Skip every interactive confirmation prompt. Required for non-interactive automation against mainnet (where the wallet otherwise asks `[y/N]` before broadcasting). Also settable via the `MOONPROOF_ASSUME_YES=1` env var

  -h, --help
          Print help (see a summary with '-h')

  -V, --version
          Print version
```

### `moonproof lsp`

```text
Start the compiler-backed Compact Language Server (LSP) over stdio

Usage: moonproof lsp [OPTIONS]

Options:
  -v, --verbose...
          Increase log verbosity (-v = debug, -vv = trace + circuit call traces in `moonproof test`, -vvv = full IR execution traces)

  -q, --quiet...
          Decrease log verbosity (-q = warn, -qq = error)

      --output <output_mode>
          Output format for command results (`human` or `json`)

          Possible values:
          - human: Styled human-readable output (tables, status badges, hints)
          - json:  Machine-readable JSON on stdout; diagnostics strictly on stderr
          
          [env: MOONPROOF_OUTPUT=]
          [default: human]

      --json
          Shorthand for `--output json` (applies to every subcommand)

      --color <COLOR>
          When to use ANSI colors in human output (`auto`, `always`, `never`)

          Possible values:
          - auto:   Enable color when stdout/stderr is a TTY and `NO_COLOR` is unset
          - always: Always emit ANSI color escapes
          - never:  Never emit ANSI color escapes
          
          [default: auto]

      --log-format <LOG_FORMAT>
          Diagnostic log format on stderr
          
          [default: human]
          [possible values: human, json]

      --no-keychain
          Bypass the OS keychain for this invocation; never read a cached unlock and never store a new one

  -y, --yes
          Skip every interactive confirmation prompt. Required for non-interactive automation against mainnet (where the wallet otherwise asks `[y/N]` before broadcasting). Also settable via the `MOONPROOF_ASSUME_YES=1` env var

  -h, --help
          Print help (see a summary with '-h')

  -V, --version
          Print version
```

### `moonproof doctor`

```text
Run diagnostic checks on the local environment

Usage: moonproof doctor [OPTIONS]

Options:
      --deep <DEEP>
          Run a focused deep-dive on a specific subsystem
          
          [possible values: harness, keychain, toolchain, languages, all]

  -v, --verbose...
          Increase log verbosity (-v = debug, -vv = trace + circuit call traces in `moonproof test`, -vvv = full IR execution traces)

      --fail-on-warn
          Exit non-zero if any check is yellow (warning)

  -q, --quiet...
          Decrease log verbosity (-q = warn, -qq = error)

      --output <output_mode>
          Output format for command results (`human` or `json`)

          Possible values:
          - human: Styled human-readable output (tables, status badges, hints)
          - json:  Machine-readable JSON on stdout; diagnostics strictly on stderr
          
          [env: MOONPROOF_OUTPUT=]
          [default: human]

      --json
          Shorthand for `--output json` (applies to every subcommand)

      --color <COLOR>
          When to use ANSI colors in human output (`auto`, `always`, `never`)

          Possible values:
          - auto:   Enable color when stdout/stderr is a TTY and `NO_COLOR` is unset
          - always: Always emit ANSI color escapes
          - never:  Never emit ANSI color escapes
          
          [default: auto]

      --log-format <LOG_FORMAT>
          Diagnostic log format on stderr
          
          [default: human]
          [possible values: human, json]

      --no-keychain
          Bypass the OS keychain for this invocation; never read a cached unlock and never store a new one

  -y, --yes
          Skip every interactive confirmation prompt. Required for non-interactive automation against mainnet (where the wallet otherwise asks `[y/N]` before broadcasting). Also settable via the `MOONPROOF_ASSUME_YES=1` env var

  -h, --help
          Print help (see a summary with '-h')

  -V, --version
          Print version
```

### `moonproof config`

```text
Read, write, and inspect layered moonproof configuration

Usage: moonproof config [OPTIONS] <COMMAND>

Commands:
  get    Print the resolved value + source layer for one key
  set    Write a value to the chosen scope
  unset  Remove a key from the chosen scope
  list   Print every resolved value with its source
  path   Print the path of one or every config layer
  edit   Open `$EDITOR` on the chosen scope's config file

Options:
  -v, --verbose...
          Increase log verbosity (-v = debug, -vv = trace + circuit call traces in `moonproof test`, -vvv = full IR execution traces)

  -q, --quiet...
          Decrease log verbosity (-q = warn, -qq = error)

      --output <output_mode>
          Output format for command results (`human` or `json`)

          Possible values:
          - human: Styled human-readable output (tables, status badges, hints)
          - json:  Machine-readable JSON on stdout; diagnostics strictly on stderr
          
          [env: MOONPROOF_OUTPUT=]
          [default: human]

      --json
          Shorthand for `--output json` (applies to every subcommand)

      --color <COLOR>
          When to use ANSI colors in human output (`auto`, `always`, `never`)

          Possible values:
          - auto:   Enable color when stdout/stderr is a TTY and `NO_COLOR` is unset
          - always: Always emit ANSI color escapes
          - never:  Never emit ANSI color escapes
          
          [default: auto]

      --log-format <LOG_FORMAT>
          Diagnostic log format on stderr
          
          [default: human]
          [possible values: human, json]

      --no-keychain
          Bypass the OS keychain for this invocation; never read a cached unlock and never store a new one

  -y, --yes
          Skip every interactive confirmation prompt. Required for non-interactive automation against mainnet (where the wallet otherwise asks `[y/N]` before broadcasting). Also settable via the `MOONPROOF_ASSUME_YES=1` env var

  -h, --help
          Print help (see a summary with '-h')

  -V, --version
          Print version
```

#### Subcommands

##### `moonproof config get`

```text
Print the resolved value + source layer for one key

Usage: moonproof config get [OPTIONS] <KEY>

Arguments:
  <KEY>
          

Options:
      --scope <SCOPE>
          [possible values: project, user]

  -v, --verbose...
          Increase log verbosity (-v = debug, -vv = trace + circuit call traces in `moonproof test`, -vvv = full IR execution traces)

  -q, --quiet...
          Decrease log verbosity (-q = warn, -qq = error)

      --output <output_mode>
          Output format for command results (`human` or `json`)

          Possible values:
          - human: Styled human-readable output (tables, status badges, hints)
          - json:  Machine-readable JSON on stdout; diagnostics strictly on stderr
          
          [env: MOONPROOF_OUTPUT=]
          [default: human]

      --json
          Shorthand for `--output json` (applies to every subcommand)

      --color <COLOR>
          When to use ANSI colors in human output (`auto`, `always`, `never`)

          Possible values:
          - auto:   Enable color when stdout/stderr is a TTY and `NO_COLOR` is unset
          - always: Always emit ANSI color escapes
          - never:  Never emit ANSI color escapes
          
          [default: auto]

      --log-format <LOG_FORMAT>
          Diagnostic log format on stderr
          
          [default: human]
          [possible values: human, json]

      --no-keychain
          Bypass the OS keychain for this invocation; never read a cached unlock and never store a new one

  -y, --yes
          Skip every interactive confirmation prompt. Required for non-interactive automation against mainnet (where the wallet otherwise asks `[y/N]` before broadcasting). Also settable via the `MOONPROOF_ASSUME_YES=1` env var

  -h, --help
          Print help (see a summary with '-h')

  -V, --version
          Print version
```

##### `moonproof config set`

```text
Write a value to the chosen scope

Usage: moonproof config set [OPTIONS] <KEY> <VALUE>

Arguments:
  <KEY>
          

  <VALUE>
          

Options:
      --scope <SCOPE>
          [default: project]
          [possible values: project, user]

  -v, --verbose...
          Increase log verbosity (-v = debug, -vv = trace + circuit call traces in `moonproof test`, -vvv = full IR execution traces)

  -q, --quiet...
          Decrease log verbosity (-q = warn, -qq = error)

      --output <output_mode>
          Output format for command results (`human` or `json`)

          Possible values:
          - human: Styled human-readable output (tables, status badges, hints)
          - json:  Machine-readable JSON on stdout; diagnostics strictly on stderr
          
          [env: MOONPROOF_OUTPUT=]
          [default: human]

      --json
          Shorthand for `--output json` (applies to every subcommand)

      --color <COLOR>
          When to use ANSI colors in human output (`auto`, `always`, `never`)

          Possible values:
          - auto:   Enable color when stdout/stderr is a TTY and `NO_COLOR` is unset
          - always: Always emit ANSI color escapes
          - never:  Never emit ANSI color escapes
          
          [default: auto]

      --log-format <LOG_FORMAT>
          Diagnostic log format on stderr
          
          [default: human]
          [possible values: human, json]

      --no-keychain
          Bypass the OS keychain for this invocation; never read a cached unlock and never store a new one

  -y, --yes
          Skip every interactive confirmation prompt. Required for non-interactive automation against mainnet (where the wallet otherwise asks `[y/N]` before broadcasting). Also settable via the `MOONPROOF_ASSUME_YES=1` env var

  -h, --help
          Print help (see a summary with '-h')

  -V, --version
          Print version
```

##### `moonproof config unset`

```text
Remove a key from the chosen scope

Usage: moonproof config unset [OPTIONS] <KEY>

Arguments:
  <KEY>
          

Options:
      --scope <SCOPE>
          [default: project]
          [possible values: project, user]

  -v, --verbose...
          Increase log verbosity (-v = debug, -vv = trace + circuit call traces in `moonproof test`, -vvv = full IR execution traces)

  -q, --quiet...
          Decrease log verbosity (-q = warn, -qq = error)

      --output <output_mode>
          Output format for command results (`human` or `json`)

          Possible values:
          - human: Styled human-readable output (tables, status badges, hints)
          - json:  Machine-readable JSON on stdout; diagnostics strictly on stderr
          
          [env: MOONPROOF_OUTPUT=]
          [default: human]

      --json
          Shorthand for `--output json` (applies to every subcommand)

      --color <COLOR>
          When to use ANSI colors in human output (`auto`, `always`, `never`)

          Possible values:
          - auto:   Enable color when stdout/stderr is a TTY and `NO_COLOR` is unset
          - always: Always emit ANSI color escapes
          - never:  Never emit ANSI color escapes
          
          [default: auto]

      --log-format <LOG_FORMAT>
          Diagnostic log format on stderr
          
          [default: human]
          [possible values: human, json]

      --no-keychain
          Bypass the OS keychain for this invocation; never read a cached unlock and never store a new one

  -y, --yes
          Skip every interactive confirmation prompt. Required for non-interactive automation against mainnet (where the wallet otherwise asks `[y/N]` before broadcasting). Also settable via the `MOONPROOF_ASSUME_YES=1` env var

  -h, --help
          Print help (see a summary with '-h')

  -V, --version
          Print version
```

##### `moonproof config list`

```text
Print every resolved value with its source

Usage: moonproof config list [OPTIONS]

Options:
      --format <FORMAT>
          [default: table]
          [possible values: table, json, toml]

  -v, --verbose...
          Increase log verbosity (-v = debug, -vv = trace + circuit call traces in `moonproof test`, -vvv = full IR execution traces)

  -q, --quiet...
          Decrease log verbosity (-q = warn, -qq = error)

      --output <output_mode>
          Output format for command results (`human` or `json`)

          Possible values:
          - human: Styled human-readable output (tables, status badges, hints)
          - json:  Machine-readable JSON on stdout; diagnostics strictly on stderr
          
          [env: MOONPROOF_OUTPUT=]
          [default: human]

      --json
          Shorthand for `--output json` (applies to every subcommand)

      --color <COLOR>
          When to use ANSI colors in human output (`auto`, `always`, `never`)

          Possible values:
          - auto:   Enable color when stdout/stderr is a TTY and `NO_COLOR` is unset
          - always: Always emit ANSI color escapes
          - never:  Never emit ANSI color escapes
          
          [default: auto]

      --log-format <LOG_FORMAT>
          Diagnostic log format on stderr
          
          [default: human]
          [possible values: human, json]

      --no-keychain
          Bypass the OS keychain for this invocation; never read a cached unlock and never store a new one

  -y, --yes
          Skip every interactive confirmation prompt. Required for non-interactive automation against mainnet (where the wallet otherwise asks `[y/N]` before broadcasting). Also settable via the `MOONPROOF_ASSUME_YES=1` env var

  -h, --help
          Print help (see a summary with '-h')

  -V, --version
          Print version
```

##### `moonproof config path`

```text
Print the path of one or every config layer

Usage: moonproof config path [OPTIONS]

Options:
      --scope <SCOPE>
          [default: effective]
          [possible values: project, user, effective]

  -v, --verbose...
          Increase log verbosity (-v = debug, -vv = trace + circuit call traces in `moonproof test`, -vvv = full IR execution traces)

  -q, --quiet...
          Decrease log verbosity (-q = warn, -qq = error)

      --output <output_mode>
          Output format for command results (`human` or `json`)

          Possible values:
          - human: Styled human-readable output (tables, status badges, hints)
          - json:  Machine-readable JSON on stdout; diagnostics strictly on stderr
          
          [env: MOONPROOF_OUTPUT=]
          [default: human]

      --json
          Shorthand for `--output json` (applies to every subcommand)

      --color <COLOR>
          When to use ANSI colors in human output (`auto`, `always`, `never`)

          Possible values:
          - auto:   Enable color when stdout/stderr is a TTY and `NO_COLOR` is unset
          - always: Always emit ANSI color escapes
          - never:  Never emit ANSI color escapes
          
          [default: auto]

      --log-format <LOG_FORMAT>
          Diagnostic log format on stderr
          
          [default: human]
          [possible values: human, json]

      --no-keychain
          Bypass the OS keychain for this invocation; never read a cached unlock and never store a new one

  -y, --yes
          Skip every interactive confirmation prompt. Required for non-interactive automation against mainnet (where the wallet otherwise asks `[y/N]` before broadcasting). Also settable via the `MOONPROOF_ASSUME_YES=1` env var

  -h, --help
          Print help (see a summary with '-h')

  -V, --version
          Print version
```

##### `moonproof config edit`

```text
Open `$EDITOR` on the chosen scope's config file

Usage: moonproof config edit [OPTIONS]

Options:
      --scope <SCOPE>
          [default: project]
          [possible values: project, user]

  -v, --verbose...
          Increase log verbosity (-v = debug, -vv = trace + circuit call traces in `moonproof test`, -vvv = full IR execution traces)

  -q, --quiet...
          Decrease log verbosity (-q = warn, -qq = error)

      --output <output_mode>
          Output format for command results (`human` or `json`)

          Possible values:
          - human: Styled human-readable output (tables, status badges, hints)
          - json:  Machine-readable JSON on stdout; diagnostics strictly on stderr
          
          [env: MOONPROOF_OUTPUT=]
          [default: human]

      --json
          Shorthand for `--output json` (applies to every subcommand)

      --color <COLOR>
          When to use ANSI colors in human output (`auto`, `always`, `never`)

          Possible values:
          - auto:   Enable color when stdout/stderr is a TTY and `NO_COLOR` is unset
          - always: Always emit ANSI color escapes
          - never:  Never emit ANSI color escapes
          
          [default: auto]

      --log-format <LOG_FORMAT>
          Diagnostic log format on stderr
          
          [default: human]
          [possible values: human, json]

      --no-keychain
          Bypass the OS keychain for this invocation; never read a cached unlock and never store a new one

  -y, --yes
          Skip every interactive confirmation prompt. Required for non-interactive automation against mainnet (where the wallet otherwise asks `[y/N]` before broadcasting). Also settable via the `MOONPROOF_ASSUME_YES=1` env var

  -h, --help
          Print help (see a summary with '-h')

  -V, --version
          Print version
```

### `moonproof prove`

```text
Generate proofs locally or serve the Midnight HTTP proof-server

Usage: moonproof prove [OPTIONS] <COMMAND>

Commands:
  preimage      Low-level: prove a `ProofPreimageVersioned` payload. Mirrors the server's `POST /prove` endpoint
  tx            Transaction-level: prove every input of an unproven tx. Mirrors the server's `POST /prove-tx` endpoint
  check         Validate a `ProofPreimageVersioned` shape against the optional IR. Mirrors `POST /check`
  k             Extract the circuit `k` (size exponent) from a ZKIR payload. Mirrors `POST /k`
  fetch-params  Pre-fetch the SRS file for a given circuit `k` from the Midnight S3 bucket. Mirrors `GET /fetch-params/:k`
  warm          Project-level prefetch: walk every `[contracts.*]` zkir, dedupe by circuit `k`, parallel-fetch SRS for each. Cuts time-to-first-proof on cold checkouts
  circuit-info  JSON analysis of a ZKIR. Mirrors `POST /api/circuit-info`
  version       Print the prover-engine version string. Mirrors `GET /version`
  versions      Print the supported proof-preimage versions. Mirrors `GET /proof-versions`
  health        Run a one-shot health check (always OK if the binary loads). Mirrors `GET /health`
  serve         Run the HTTP proof-server in this process. Identical surface to the standalone `moonproof-server` binary; lets you skip the docker image entirely

Options:
  -v, --verbose...
          Increase log verbosity (-v = debug, -vv = trace + circuit call traces in `moonproof test`, -vvv = full IR execution traces)

  -q, --quiet...
          Decrease log verbosity (-q = warn, -qq = error)

      --output <output_mode>
          Output format for command results (`human` or `json`)

          Possible values:
          - human: Styled human-readable output (tables, status badges, hints)
          - json:  Machine-readable JSON on stdout; diagnostics strictly on stderr
          
          [env: MOONPROOF_OUTPUT=]
          [default: human]

      --json
          Shorthand for `--output json` (applies to every subcommand)

      --color <COLOR>
          When to use ANSI colors in human output (`auto`, `always`, `never`)

          Possible values:
          - auto:   Enable color when stdout/stderr is a TTY and `NO_COLOR` is unset
          - always: Always emit ANSI color escapes
          - never:  Never emit ANSI color escapes
          
          [default: auto]

      --log-format <LOG_FORMAT>
          Diagnostic log format on stderr
          
          [default: human]
          [possible values: human, json]

      --no-keychain
          Bypass the OS keychain for this invocation; never read a cached unlock and never store a new one

  -y, --yes
          Skip every interactive confirmation prompt. Required for non-interactive automation against mainnet (where the wallet otherwise asks `[y/N]` before broadcasting). Also settable via the `MOONPROOF_ASSUME_YES=1` env var

  -h, --help
          Print help (see a summary with '-h')

  -V, --version
          Print version
```

#### Subcommands

##### `moonproof prove preimage`

```text
Low-level: prove a `ProofPreimageVersioned` payload. Mirrors the server's `POST /prove` endpoint

Usage: moonproof prove preimage [OPTIONS] <--in <INPUT>|--wire <WIRE>>

Options:
  -i, --in <INPUT>
          Path to a `ProofPreimageVersioned` (binary, midnight-tagged). Use `-` for stdin. Pair with `--keys` + `--binding-input` for the matching components

  -v, --verbose...
          Increase log verbosity (-v = debug, -vv = trace + circuit call traces in `moonproof test`, -vvv = full IR execution traces)

      --keys <KEYS>
          Optional `ProvingKeyMaterial` (binary, midnight-tagged) — if omitted, built-in ZSwap/Dust key resolution is used

  -q, --quiet...
          Decrease log verbosity (-q = warn, -qq = error)

      --binding-input <BINDING_INPUT>
          Optional binding-input `Fr` scalar, hex-encoded

      --output <output_mode>
          Output format for command results (`human` or `json`)

          Possible values:
          - human: Styled human-readable output (tables, status badges, hints)
          - json:  Machine-readable JSON on stdout; diagnostics strictly on stderr
          
          [env: MOONPROOF_OUTPUT=]
          [default: human]

      --json
          Shorthand for `--output json` (applies to every subcommand)

      --wire <WIRE>
          Path to a tagged 3-tuple `(ProofPreimageVersioned, Option<ProvingKeyMaterial>, Option<Fr>)` — byte-identical to the HTTP `POST /prove` request body the midnight-ledger SDK produces via `createProvingPayload`. Lets scripts and the TS `cliProvingProvider` pipe the same payload in unchanged. Use `-` for stdin

      --color <COLOR>
          When to use ANSI colors in human output (`auto`, `always`, `never`)

          Possible values:
          - auto:   Enable color when stdout/stderr is a TTY and `NO_COLOR` is unset
          - always: Always emit ANSI color escapes
          - never:  Never emit ANSI color escapes
          
          [default: auto]

  -o, --out <OUTPUT>
          Output path for the resulting `ProofVersioned` bytes. Use `-` for stdout (refused if stdout is a TTY)
          
          [default: -]

      --concurrency <CONCURRENCY>
          Override the prover engine's max concurrent slot count

      --log-format <LOG_FORMAT>
          Diagnostic log format on stderr
          
          [default: human]
          [possible values: human, json]

      --no-keychain
          Bypass the OS keychain for this invocation; never read a cached unlock and never store a new one

  -y, --yes
          Skip every interactive confirmation prompt. Required for non-interactive automation against mainnet (where the wallet otherwise asks `[y/N]` before broadcasting). Also settable via the `MOONPROOF_ASSUME_YES=1` env var

  -h, --help
          Print help (see a summary with '-h')

  -V, --version
          Print version
```

##### `moonproof prove tx`

```text
Transaction-level: prove every input of an unproven tx. Mirrors the server's `POST /prove-tx` endpoint

Usage: moonproof prove tx [OPTIONS] --in <INPUT>

Options:
  -i, --in <INPUT>
          Path to an unproven transaction payload (binary). Use `-` for stdin

  -v, --verbose...
          Increase log verbosity (-v = debug, -vv = trace + circuit call traces in `moonproof test`, -vvv = full IR execution traces)

  -o, --out <OUTPUT>
          Output path for the proven transaction. Use `-` for stdout (refused if stdout is a TTY)
          
          [default: -]

  -q, --quiet...
          Decrease log verbosity (-q = warn, -qq = error)

      --concurrency <CONCURRENCY>
          

      --output <output_mode>
          Output format for command results (`human` or `json`)

          Possible values:
          - human: Styled human-readable output (tables, status badges, hints)
          - json:  Machine-readable JSON on stdout; diagnostics strictly on stderr
          
          [env: MOONPROOF_OUTPUT=]
          [default: human]

      --json
          Shorthand for `--output json` (applies to every subcommand)

      --color <COLOR>
          When to use ANSI colors in human output (`auto`, `always`, `never`)

          Possible values:
          - auto:   Enable color when stdout/stderr is a TTY and `NO_COLOR` is unset
          - always: Always emit ANSI color escapes
          - never:  Never emit ANSI color escapes
          
          [default: auto]

      --log-format <LOG_FORMAT>
          Diagnostic log format on stderr
          
          [default: human]
          [possible values: human, json]

      --no-keychain
          Bypass the OS keychain for this invocation; never read a cached unlock and never store a new one

  -y, --yes
          Skip every interactive confirmation prompt. Required for non-interactive automation against mainnet (where the wallet otherwise asks `[y/N]` before broadcasting). Also settable via the `MOONPROOF_ASSUME_YES=1` env var

  -h, --help
          Print help (see a summary with '-h')

  -V, --version
          Print version
```

##### `moonproof prove check`

```text
Validate a `ProofPreimageVersioned` shape against the optional IR. Mirrors `POST /check`

Usage: moonproof prove check [OPTIONS] <--in <INPUT>|--wire <WIRE>>

Options:
  -i, --in <INPUT>
          Path to a `ProofPreimageVersioned` (binary). Use `-` for stdin

  -v, --verbose...
          Increase log verbosity (-v = debug, -vv = trace + circuit call traces in `moonproof test`, -vvv = full IR execution traces)

      --ir <IR>
          Optional ZKIR payload (binary, midnight-tagged) to cross-check the preimage against

  -q, --quiet...
          Decrease log verbosity (-q = warn, -qq = error)

      --output <output_mode>
          Output format for command results (`human` or `json`)

          Possible values:
          - human: Styled human-readable output (tables, status badges, hints)
          - json:  Machine-readable JSON on stdout; diagnostics strictly on stderr
          
          [env: MOONPROOF_OUTPUT=]
          [default: human]

      --wire <WIRE>
          Path to a tagged 2-tuple `(ProofPreimageVersioned, Option<WrappedIr>)` — byte-identical to the HTTP `POST /check` request body `createCheckPayload` produces. Use `-` for stdin

      --json
          Shorthand for `--output json` (applies to every subcommand)

  -o, --out <OUTPUT>
          Write the result as the HTTP `POST /check` response, a tagged `Vec<Option<u64>>`, to this path (`-` for stdout) instead of printing JSON

      --color <COLOR>
          When to use ANSI colors in human output (`auto`, `always`, `never`)

          Possible values:
          - auto:   Enable color when stdout/stderr is a TTY and `NO_COLOR` is unset
          - always: Always emit ANSI color escapes
          - never:  Never emit ANSI color escapes
          
          [default: auto]

      --concurrency <CONCURRENCY>
          Proving worker threads

      --log-format <LOG_FORMAT>
          Diagnostic log format on stderr
          
          [default: human]
          [possible values: human, json]

      --no-keychain
          Bypass the OS keychain for this invocation; never read a cached unlock and never store a new one

  -y, --yes
          Skip every interactive confirmation prompt. Required for non-interactive automation against mainnet (where the wallet otherwise asks `[y/N]` before broadcasting). Also settable via the `MOONPROOF_ASSUME_YES=1` env var

  -h, --help
          Print help (see a summary with '-h')

  -V, --version
          Print version
```

##### `moonproof prove k`

```text
Extract the circuit `k` (size exponent) from a ZKIR payload. Mirrors `POST /k`

Usage: moonproof prove k [OPTIONS] --in <INPUT>

Options:
  -i, --in <INPUT>
          Path to a `ProofPreimageVersioned` (binary). Use `-` for stdin

  -v, --verbose...
          Increase log verbosity (-v = debug, -vv = trace + circuit call traces in `moonproof test`, -vvv = full IR execution traces)

  -q, --quiet...
          Decrease log verbosity (-q = warn, -qq = error)

      --output <output_mode>
          Output format for command results (`human` or `json`)

          Possible values:
          - human: Styled human-readable output (tables, status badges, hints)
          - json:  Machine-readable JSON on stdout; diagnostics strictly on stderr
          
          [env: MOONPROOF_OUTPUT=]
          [default: human]

      --json
          Shorthand for `--output json` (applies to every subcommand)

      --color <COLOR>
          When to use ANSI colors in human output (`auto`, `always`, `never`)

          Possible values:
          - auto:   Enable color when stdout/stderr is a TTY and `NO_COLOR` is unset
          - always: Always emit ANSI color escapes
          - never:  Never emit ANSI color escapes
          
          [default: auto]

      --log-format <LOG_FORMAT>
          Diagnostic log format on stderr
          
          [default: human]
          [possible values: human, json]

      --no-keychain
          Bypass the OS keychain for this invocation; never read a cached unlock and never store a new one

  -y, --yes
          Skip every interactive confirmation prompt. Required for non-interactive automation against mainnet (where the wallet otherwise asks `[y/N]` before broadcasting). Also settable via the `MOONPROOF_ASSUME_YES=1` env var

  -h, --help
          Print help (see a summary with '-h')

  -V, --version
          Print version
```

##### `moonproof prove fetch-params`

```text
Pre-fetch the SRS file for a given circuit `k` from the Midnight S3 bucket. Mirrors `GET /fetch-params/:k`

Usage: moonproof prove fetch-params [OPTIONS] <K>

Arguments:
  <K>
          Circuit size exponent (typically 10..=24)

Options:
  -v, --verbose...
          Increase log verbosity (-v = debug, -vv = trace + circuit call traces in `moonproof test`, -vvv = full IR execution traces)

  -q, --quiet...
          Decrease log verbosity (-q = warn, -qq = error)

      --output <output_mode>
          Output format for command results (`human` or `json`)

          Possible values:
          - human: Styled human-readable output (tables, status badges, hints)
          - json:  Machine-readable JSON on stdout; diagnostics strictly on stderr
          
          [env: MOONPROOF_OUTPUT=]
          [default: human]

      --json
          Shorthand for `--output json` (applies to every subcommand)

      --color <COLOR>
          When to use ANSI colors in human output (`auto`, `always`, `never`)

          Possible values:
          - auto:   Enable color when stdout/stderr is a TTY and `NO_COLOR` is unset
          - always: Always emit ANSI color escapes
          - never:  Never emit ANSI color escapes
          
          [default: auto]

      --log-format <LOG_FORMAT>
          Diagnostic log format on stderr
          
          [default: human]
          [possible values: human, json]

      --no-keychain
          Bypass the OS keychain for this invocation; never read a cached unlock and never store a new one

  -y, --yes
          Skip every interactive confirmation prompt. Required for non-interactive automation against mainnet (where the wallet otherwise asks `[y/N]` before broadcasting). Also settable via the `MOONPROOF_ASSUME_YES=1` env var

  -h, --help
          Print help (see a summary with '-h')

  -V, --version
          Print version
```

##### `moonproof prove warm`

```text
Project-level prefetch: walk every `[contracts.*]` zkir, dedupe by circuit `k`, parallel-fetch SRS for each. Cuts time-to-first-proof on cold checkouts

Usage: moonproof prove warm [OPTIONS] [CONTRACTS]...

Arguments:
  [CONTRACTS]...
          Names of contracts to warm. Empty → every contract in `[contracts.*]`

Options:
  -v, --verbose...
          Increase log verbosity (-v = debug, -vv = trace + circuit call traces in `moonproof test`, -vvv = full IR execution traces)

  -q, --quiet...
          Decrease log verbosity (-q = warn, -qq = error)

      --output <output_mode>
          Output format for command results (`human` or `json`)

          Possible values:
          - human: Styled human-readable output (tables, status badges, hints)
          - json:  Machine-readable JSON on stdout; diagnostics strictly on stderr
          
          [env: MOONPROOF_OUTPUT=]
          [default: human]

      --json
          Shorthand for `--output json` (applies to every subcommand)

      --color <COLOR>
          When to use ANSI colors in human output (`auto`, `always`, `never`)

          Possible values:
          - auto:   Enable color when stdout/stderr is a TTY and `NO_COLOR` is unset
          - always: Always emit ANSI color escapes
          - never:  Never emit ANSI color escapes
          
          [default: auto]

      --log-format <LOG_FORMAT>
          Diagnostic log format on stderr
          
          [default: human]
          [possible values: human, json]

      --no-keychain
          Bypass the OS keychain for this invocation; never read a cached unlock and never store a new one

  -y, --yes
          Skip every interactive confirmation prompt. Required for non-interactive automation against mainnet (where the wallet otherwise asks `[y/N]` before broadcasting). Also settable via the `MOONPROOF_ASSUME_YES=1` env var

  -h, --help
          Print help (see a summary with '-h')

  -V, --version
          Print version
```

##### `moonproof prove circuit-info`

```text
JSON analysis of a ZKIR. Mirrors `POST /api/circuit-info`

Usage: moonproof prove circuit-info [OPTIONS] --ir <IR>

Options:
      --ir <IR>
          Path to a ZKIR JSON payload (compactc `circuit-info` input)

  -v, --verbose...
          Increase log verbosity (-v = debug, -vv = trace + circuit call traces in `moonproof test`, -vvv = full IR execution traces)

  -q, --quiet...
          Decrease log verbosity (-q = warn, -qq = error)

      --output <output_mode>
          Output format for command results (`human` or `json`)

          Possible values:
          - human: Styled human-readable output (tables, status badges, hints)
          - json:  Machine-readable JSON on stdout; diagnostics strictly on stderr
          
          [env: MOONPROOF_OUTPUT=]
          [default: human]

      --json
          Shorthand for `--output json` (applies to every subcommand)

      --color <COLOR>
          When to use ANSI colors in human output (`auto`, `always`, `never`)

          Possible values:
          - auto:   Enable color when stdout/stderr is a TTY and `NO_COLOR` is unset
          - always: Always emit ANSI color escapes
          - never:  Never emit ANSI color escapes
          
          [default: auto]

      --log-format <LOG_FORMAT>
          Diagnostic log format on stderr
          
          [default: human]
          [possible values: human, json]

      --no-keychain
          Bypass the OS keychain for this invocation; never read a cached unlock and never store a new one

  -y, --yes
          Skip every interactive confirmation prompt. Required for non-interactive automation against mainnet (where the wallet otherwise asks `[y/N]` before broadcasting). Also settable via the `MOONPROOF_ASSUME_YES=1` env var

  -h, --help
          Print help (see a summary with '-h')

  -V, --version
          Print version
```

##### `moonproof prove version`

```text
Print the prover-engine version string. Mirrors `GET /version`

Usage: moonproof prove version [OPTIONS]

Options:
  -v, --verbose...
          Increase log verbosity (-v = debug, -vv = trace + circuit call traces in `moonproof test`, -vvv = full IR execution traces)

  -q, --quiet...
          Decrease log verbosity (-q = warn, -qq = error)

      --output <output_mode>
          Output format for command results (`human` or `json`)

          Possible values:
          - human: Styled human-readable output (tables, status badges, hints)
          - json:  Machine-readable JSON on stdout; diagnostics strictly on stderr
          
          [env: MOONPROOF_OUTPUT=]
          [default: human]

      --json
          Shorthand for `--output json` (applies to every subcommand)

      --color <COLOR>
          When to use ANSI colors in human output (`auto`, `always`, `never`)

          Possible values:
          - auto:   Enable color when stdout/stderr is a TTY and `NO_COLOR` is unset
          - always: Always emit ANSI color escapes
          - never:  Never emit ANSI color escapes
          
          [default: auto]

      --log-format <LOG_FORMAT>
          Diagnostic log format on stderr
          
          [default: human]
          [possible values: human, json]

      --no-keychain
          Bypass the OS keychain for this invocation; never read a cached unlock and never store a new one

  -y, --yes
          Skip every interactive confirmation prompt. Required for non-interactive automation against mainnet (where the wallet otherwise asks `[y/N]` before broadcasting). Also settable via the `MOONPROOF_ASSUME_YES=1` env var

  -h, --help
          Print help (see a summary with '-h')

  -V, --version
          Print version
```

##### `moonproof prove versions`

```text
Print the supported proof-preimage versions. Mirrors `GET /proof-versions`

Usage: moonproof prove versions [OPTIONS]

Options:
  -v, --verbose...
          Increase log verbosity (-v = debug, -vv = trace + circuit call traces in `moonproof test`, -vvv = full IR execution traces)

  -q, --quiet...
          Decrease log verbosity (-q = warn, -qq = error)

      --output <output_mode>
          Output format for command results (`human` or `json`)

          Possible values:
          - human: Styled human-readable output (tables, status badges, hints)
          - json:  Machine-readable JSON on stdout; diagnostics strictly on stderr
          
          [env: MOONPROOF_OUTPUT=]
          [default: human]

      --json
          Shorthand for `--output json` (applies to every subcommand)

      --color <COLOR>
          When to use ANSI colors in human output (`auto`, `always`, `never`)

          Possible values:
          - auto:   Enable color when stdout/stderr is a TTY and `NO_COLOR` is unset
          - always: Always emit ANSI color escapes
          - never:  Never emit ANSI color escapes
          
          [default: auto]

      --log-format <LOG_FORMAT>
          Diagnostic log format on stderr
          
          [default: human]
          [possible values: human, json]

      --no-keychain
          Bypass the OS keychain for this invocation; never read a cached unlock and never store a new one

  -y, --yes
          Skip every interactive confirmation prompt. Required for non-interactive automation against mainnet (where the wallet otherwise asks `[y/N]` before broadcasting). Also settable via the `MOONPROOF_ASSUME_YES=1` env var

  -h, --help
          Print help (see a summary with '-h')

  -V, --version
          Print version
```

##### `moonproof prove health`

```text
Run a one-shot health check (always OK if the binary loads). Mirrors `GET /health`

Usage: moonproof prove health [OPTIONS]

Options:
  -v, --verbose...
          Increase log verbosity (-v = debug, -vv = trace + circuit call traces in `moonproof test`, -vvv = full IR execution traces)

  -q, --quiet...
          Decrease log verbosity (-q = warn, -qq = error)

      --output <output_mode>
          Output format for command results (`human` or `json`)

          Possible values:
          - human: Styled human-readable output (tables, status badges, hints)
          - json:  Machine-readable JSON on stdout; diagnostics strictly on stderr
          
          [env: MOONPROOF_OUTPUT=]
          [default: human]

      --json
          Shorthand for `--output json` (applies to every subcommand)

      --color <COLOR>
          When to use ANSI colors in human output (`auto`, `always`, `never`)

          Possible values:
          - auto:   Enable color when stdout/stderr is a TTY and `NO_COLOR` is unset
          - always: Always emit ANSI color escapes
          - never:  Never emit ANSI color escapes
          
          [default: auto]

      --log-format <LOG_FORMAT>
          Diagnostic log format on stderr
          
          [default: human]
          [possible values: human, json]

      --no-keychain
          Bypass the OS keychain for this invocation; never read a cached unlock and never store a new one

  -y, --yes
          Skip every interactive confirmation prompt. Required for non-interactive automation against mainnet (where the wallet otherwise asks `[y/N]` before broadcasting). Also settable via the `MOONPROOF_ASSUME_YES=1` env var

  -h, --help
          Print help (see a summary with '-h')

  -V, --version
          Print version
```

##### `moonproof prove serve`

```text
Run the HTTP proof-server in this process. Identical surface to the standalone `moonproof-server` binary; lets you skip the docker image entirely

Usage: moonproof prove serve [OPTIONS]

Options:
      --bind <BIND>
          Bind address (`host:port`). Defaults to `0.0.0.0:6300` — matches the upstream proof-server image so JS SDK callers and docker-compose stacks need no port-mapping changes
          
          [default: 0.0.0.0:6300]

  -v, --verbose...
          Increase log verbosity (-v = debug, -vv = trace + circuit call traces in `moonproof test`, -vvv = full IR execution traces)

      --max-concurrent <MAX_CONCURRENT>
          Override the prover engine's max concurrent slot count

  -q, --quiet...
          Decrease log verbosity (-q = warn, -qq = error)

      --body-limit-bytes <BODY_LIMIT_BYTES>
          Override the request body size limit (bytes). Default 256 MiB — fits every Midnight-published `ProvingKeyMaterial` blob
          
          [default: 268435456]

      --output <output_mode>
          Output format for command results (`human` or `json`)

          Possible values:
          - human: Styled human-readable output (tables, status badges, hints)
          - json:  Machine-readable JSON on stdout; diagnostics strictly on stderr
          
          [env: MOONPROOF_OUTPUT=]
          [default: human]

      --json
          Shorthand for `--output json` (applies to every subcommand)

      --color <COLOR>
          When to use ANSI colors in human output (`auto`, `always`, `never`)

          Possible values:
          - auto:   Enable color when stdout/stderr is a TTY and `NO_COLOR` is unset
          - always: Always emit ANSI color escapes
          - never:  Never emit ANSI color escapes
          
          [default: auto]

      --log-format <LOG_FORMAT>
          Diagnostic log format on stderr
          
          [default: human]
          [possible values: human, json]

      --no-keychain
          Bypass the OS keychain for this invocation; never read a cached unlock and never store a new one

  -y, --yes
          Skip every interactive confirmation prompt. Required for non-interactive automation against mainnet (where the wallet otherwise asks `[y/N]` before broadcasting). Also settable via the `MOONPROOF_ASSUME_YES=1` env var

  -h, --help
          Print help (see a summary with '-h')

  -V, --version
          Print version
```

### `moonproof completions`

```text
Generate shell completion scripts

Usage: moonproof completions [OPTIONS] <SHELL>

Arguments:
  <SHELL>
          Target shell
          
          [possible values: bash, elvish, fish, powershell, zsh]

Options:
  -v, --verbose...
          Increase log verbosity (-v = debug, -vv = trace + circuit call traces in `moonproof test`, -vvv = full IR execution traces)

  -q, --quiet...
          Decrease log verbosity (-q = warn, -qq = error)

      --output <output_mode>
          Output format for command results (`human` or `json`)

          Possible values:
          - human: Styled human-readable output (tables, status badges, hints)
          - json:  Machine-readable JSON on stdout; diagnostics strictly on stderr
          
          [env: MOONPROOF_OUTPUT=]
          [default: human]

      --json
          Shorthand for `--output json` (applies to every subcommand)

      --color <COLOR>
          When to use ANSI colors in human output (`auto`, `always`, `never`)

          Possible values:
          - auto:   Enable color when stdout/stderr is a TTY and `NO_COLOR` is unset
          - always: Always emit ANSI color escapes
          - never:  Never emit ANSI color escapes
          
          [default: auto]

      --log-format <LOG_FORMAT>
          Diagnostic log format on stderr
          
          [default: human]
          [possible values: human, json]

      --no-keychain
          Bypass the OS keychain for this invocation; never read a cached unlock and never store a new one

  -y, --yes
          Skip every interactive confirmation prompt. Required for non-interactive automation against mainnet (where the wallet otherwise asks `[y/N]` before broadcasting). Also settable via the `MOONPROOF_ASSUME_YES=1` env var

  -h, --help
          Print help (see a summary with '-h')

  -V, --version
          Print version
```

### `moonproof version`

```text
Print version, build, and toolchain identity

Usage: moonproof version [OPTIONS]

Options:
  -v, --verbose...
          Increase log verbosity (-v = debug, -vv = trace + circuit call traces in `moonproof test`, -vvv = full IR execution traces)

  -q, --quiet...
          Decrease log verbosity (-q = warn, -qq = error)

      --output <output_mode>
          Output format for command results (`human` or `json`)

          Possible values:
          - human: Styled human-readable output (tables, status badges, hints)
          - json:  Machine-readable JSON on stdout; diagnostics strictly on stderr
          
          [env: MOONPROOF_OUTPUT=]
          [default: human]

      --json
          Shorthand for `--output json` (applies to every subcommand)

      --color <COLOR>
          When to use ANSI colors in human output (`auto`, `always`, `never`)

          Possible values:
          - auto:   Enable color when stdout/stderr is a TTY and `NO_COLOR` is unset
          - always: Always emit ANSI color escapes
          - never:  Never emit ANSI color escapes
          
          [default: auto]

      --log-format <LOG_FORMAT>
          Diagnostic log format on stderr
          
          [default: human]
          [possible values: human, json]

      --no-keychain
          Bypass the OS keychain for this invocation; never read a cached unlock and never store a new one

  -y, --yes
          Skip every interactive confirmation prompt. Required for non-interactive automation against mainnet (where the wallet otherwise asks `[y/N]` before broadcasting). Also settable via the `MOONPROOF_ASSUME_YES=1` env var

  -h, --help
          Print help (see a summary with '-h')

  -V, --version
          Print version
```

## Other Commands

### `moonproof mcp`

```text
Start the native Compact Model Context Protocol (MCP) server over stdio

Usage: moonproof mcp [OPTIONS]

Options:
  -v, --verbose...
          Increase log verbosity (-v = debug, -vv = trace + circuit call traces in `moonproof test`, -vvv = full IR execution traces)

      --workspace <WORKSPACE>
          Workspace root directory (defaults to current working directory)

  -q, --quiet...
          Decrease log verbosity (-q = warn, -qq = error)

      --output <output_mode>
          Output format for command results (`human` or `json`)

          Possible values:
          - human: Styled human-readable output (tables, status badges, hints)
          - json:  Machine-readable JSON on stdout; diagnostics strictly on stderr
          
          [env: MOONPROOF_OUTPUT=]
          [default: human]

      --json
          Shorthand for `--output json` (applies to every subcommand)

      --color <COLOR>
          When to use ANSI colors in human output (`auto`, `always`, `never`)

          Possible values:
          - auto:   Enable color when stdout/stderr is a TTY and `NO_COLOR` is unset
          - always: Always emit ANSI color escapes
          - never:  Never emit ANSI color escapes
          
          [default: auto]

      --log-format <LOG_FORMAT>
          Diagnostic log format on stderr
          
          [default: human]
          [possible values: human, json]

      --no-keychain
          Bypass the OS keychain for this invocation; never read a cached unlock and never store a new one

  -y, --yes
          Skip every interactive confirmation prompt. Required for non-interactive automation against mainnet (where the wallet otherwise asks `[y/N]` before broadcasting). Also settable via the `MOONPROOF_ASSUME_YES=1` env var

  -h, --help
          Print help (see a summary with '-h')

  -V, --version
          Print version
```

### `moonproof agent`

```text
Scaffold AGENTS.md, .mcp.json, and Compact Agent Skills for AI coding agents

Usage: moonproof agent [OPTIONS] <COMMAND>

Commands:
  init  Generate AGENTS.md, .mcp.json, and progressive-disclosure Compact Agent Skills

Options:
  -v, --verbose...
          Increase log verbosity (-v = debug, -vv = trace + circuit call traces in `moonproof test`, -vvv = full IR execution traces)

  -q, --quiet...
          Decrease log verbosity (-q = warn, -qq = error)

      --output <output_mode>
          Output format for command results (`human` or `json`)

          Possible values:
          - human: Styled human-readable output (tables, status badges, hints)
          - json:  Machine-readable JSON on stdout; diagnostics strictly on stderr
          
          [env: MOONPROOF_OUTPUT=]
          [default: human]

      --json
          Shorthand for `--output json` (applies to every subcommand)

      --color <COLOR>
          When to use ANSI colors in human output (`auto`, `always`, `never`)

          Possible values:
          - auto:   Enable color when stdout/stderr is a TTY and `NO_COLOR` is unset
          - always: Always emit ANSI color escapes
          - never:  Never emit ANSI color escapes
          
          [default: auto]

      --log-format <LOG_FORMAT>
          Diagnostic log format on stderr
          
          [default: human]
          [possible values: human, json]

      --no-keychain
          Bypass the OS keychain for this invocation; never read a cached unlock and never store a new one

  -y, --yes
          Skip every interactive confirmation prompt. Required for non-interactive automation against mainnet (where the wallet otherwise asks `[y/N]` before broadcasting). Also settable via the `MOONPROOF_ASSUME_YES=1` env var

  -h, --help
          Print help (see a summary with '-h')

  -V, --version
          Print version
```

#### Subcommands

##### `moonproof agent init`

```text
Generate AGENTS.md, .mcp.json, and progressive-disclosure Compact Agent Skills

Usage: moonproof agent init [OPTIONS]

Options:
      --dir <DIR>
          Target project directory (defaults to current working directory)

  -v, --verbose...
          Increase log verbosity (-v = debug, -vv = trace + circuit call traces in `moonproof test`, -vvv = full IR execution traces)

      --force
          Overwrite existing files (`AGENTS.md`, skills, rules) instead of skipping

  -q, --quiet...
          Decrease log verbosity (-q = warn, -qq = error)

      --no-mcp
          Skip creating/updating `.mcp.json`

      --output <output_mode>
          Output format for command results (`human` or `json`)

          Possible values:
          - human: Styled human-readable output (tables, status badges, hints)
          - json:  Machine-readable JSON on stdout; diagnostics strictly on stderr
          
          [env: MOONPROOF_OUTPUT=]
          [default: human]

      --json
          Shorthand for `--output json` (applies to every subcommand)

      --no-skills
          Skip generating `.agents/skills/*/SKILL.md`

      --claude
          Also generate `CLAUDE.md` alongside `AGENTS.md`

      --color <COLOR>
          When to use ANSI colors in human output (`auto`, `always`, `never`)

          Possible values:
          - auto:   Enable color when stdout/stderr is a TTY and `NO_COLOR` is unset
          - always: Always emit ANSI color escapes
          - never:  Never emit ANSI color escapes
          
          [default: auto]

      --cursor
          Also generate `.cursor/rules/compact.mdc` for Cursor

      --log-format <LOG_FORMAT>
          Diagnostic log format on stderr
          
          [default: human]
          [possible values: human, json]

      --no-keychain
          Bypass the OS keychain for this invocation; never read a cached unlock and never store a new one

  -y, --yes
          Skip every interactive confirmation prompt. Required for non-interactive automation against mainnet (where the wallet otherwise asks `[y/N]` before broadcasting). Also settable via the `MOONPROOF_ASSUME_YES=1` env var

  -h, --help
          Print help (see a summary with '-h')

  -V, --version
          Print version
```
