---
title: Configuration (moonproof.toml)
description: Schema-validated moonproof.toml manifest reference covering layered resolution, built-in network presets, environment variables, contract dependency graphs, codegen targets, testing, and privacy auditing.
---

# Configuration (`moonproof.toml`)

Moonproof reads project settings from a single schema-validated `moonproof.toml` manifest at the repository root. Unknown keys are rejected (`deny_unknown_fields`), and semantic rules are verified by `Config::validate()` during `moonproof config set` and `moonproof check`.

## Layered resolution order

Configuration merges deterministically from lowest to highest precedence:

1. **Built-in defaults & network presets:** Embedded endpoints for `localdev` (plus its `undeployed` alias), `localdev-emulator`, `preview`, `preprod`, and `mainnet`.
2. **User config:** Resolved via `dirs::config_dir()`:
   - **macOS:** `~/Library/Application Support/moonproof/config.toml`
   - **Linux:** `$XDG_CONFIG_HOME/moonproof/config.toml` (defaults to `~/.config/moonproof/config.toml`)
   - **Windows:** `%APPDATA%\moonproof\config.toml`
3. **Project manifest:** `moonproof.toml`, discovered by walking upward from the current working directory.
4. **Environment variables:** `MOONPROOF_*`, `BLOCKFROST_PROJECT_ID*`, `MIDNIGHT_PP`, `COMPACT_DIR`, and `COMPACT_PATH` overrides.
5. **CLI flags:** `--network`, `--wallet`, `--json`, and subcommand-specific overrides.

Inspect, edit, or reset configuration across layers:

```bash title="Shell"
# List merged keys and the layer each value came from (table | json | toml)
moonproof config list
moonproof config list --format json
moonproof config list --format toml

# Inspect a single key or locate active config files on disk
moonproof config get default_network
moonproof config path
moonproof config path --scope user

# Write, remove, or open a config layer in $EDITOR
moonproof config set default_network preprod --scope user
moonproof config unset default_network --scope user
moonproof config edit --scope project
```

## Complete `moonproof.toml` reference

```toml title="moonproof.toml"
# Active default network preset (`localdev`, `localdev-emulator`, `preview`, `preprod`, `mainnet`, or custom).
default_network = "localdev"

[project]
name = "my-dapp"
language = "rust" # rust | typescript | python | go | kotlin | swift | csharp | ruby

[toolchain]
compactc = "0.36.1-runtime-ir.1" # upstream release tag suffix for the contract.mpir-emitting compactc fork
ir_source = "auto" # auto | fork | lift

[wallet]
default_wallet = "dev"
cache_unlock_in_keychain = true # default: true
default_unlock_ttl = "1h"       # default: "1h"

# Named accounts shared across the simulator, tests, scripts, and faucet.
# Provide at most ONE of: `mnemonic`, `mnemonic_env`, or `wallet`.
[accounts.alice]
mnemonic_env = "ALICE_MNEMONIC"

[accounts.deployer]
wallet = "dev"

# Compact library dependencies materialized under .moonproof/deps/<name>/
# and passed to `compactc --compact-path`.
[dependencies]
openzeppelin = { git = "https://github.com/OpenZeppelin/compact-contracts", rev = "d6c2e0f00783845eb9ca07d1ae9cebc4bf9623f6", subdir = "contracts/src" }
# npm example with optional custom registry:
# my_lib = { npm = "@acme/compact-utils", version = "1.2.0", registry = "https://npm.pkg.github.com", subdir = "contracts" }

# Contract graph, constructor arguments, integrity pins, and incremental deployment settings.
[contracts.trust_registry]
source = "contracts/trust_registry.compact"
output_dir = "managed/trust_registry" # alias: out_dir (defaults to managed/<name>/)
# runtime_ir_sha256 = "<64-hex-sha256-of-contract.mpir>"
env_var = "MIDNIGHT_TRUST_REGISTRY_ADDRESS"
incremental = true
[contracts.trust_registry.constructor_args]
initialOwner = "@wallet"

[contracts.identity_registry]
source = "contracts/identity_registry.compact"
depends_on = ["trust_registry"]
env_var = "MIDNIGHT_IDENTITY_REGISTRY_ADDRESS"
incremental = true
[contracts.identity_registry.constructor_args]
initialOwner = "@wallet"
initialTrustRegistry = "@contract:trust_registry"

# Typed contract code generation (Rust commit settings + multi-language targets).
[codegen]
commit = false             # when true, commit generated Rust bindings into `out_dir` instead of Cargo OUT_DIR
out_dir = "src/contracts"  # default output directory for committed Rust bindings

[[codegen.targets]]
lang = "rust"
out = "src/contracts"

[[codegen.targets]]
lang = "typescript"
out = "web/src/contracts"

# Declarative test defaults (runner-specific extra keys pass through for JS/TS).
[test]
dir = "tests"
output_dir = "test-results"
chain = "simulator"        # simulator | <configured-network-preset> (sandbox uses `--integration` or `#[moonproof_test::test(layer = "sandbox")]`)
workers = 4
retries = 0
timeout = 30000            # milliseconds
coverage_min = 75.0        # 0..=100
privacy_audit = "fail"     # off | report | fail

# Static and dynamic privacy auditing.
[audit]
fail_on = "high"           # high | medium | med | low | none | off
taint_args = false         # when true, treat exported circuit arguments as taint sources (`arg:<name>`)
allow = [
  # Namespace-strict match: "<RULE>::<contract>.<circuit>::<witness>"
  # "MP005::identity_registry.registerIdentity::ownerSecretKey",
]

# Private state storage for contract witnesses.
[private_state]
path = ".moonproof/private-state.redb"
disabled = false
# account_id = "<hex-namespace-override>"

# Custom network overrides (only needed for private or staging endpoints).
[networks.staging]
node_ws = "wss://rpc.staging.example.com"
indexer_http = "https://indexer.staging.example.com/api/v4/graphql"
proof_server_url = "https://prover.staging.example.com"
chain_kind = "preprod"     # localdev | preview | preprod | mainnet

# Local devnet harness and structured logging settings (`moonproof dev`).
[dev]
docker_socket = "auto"     # built-in default: "auto" (or explicit unix:///... / tcp://... socket)
log_level = "info"         # error | warn | info | debug | trace
log_format = "human"       # human | json

# Optional per-service container overrides (`node`, `indexer`, `proof-server`).
[dev.harness.indexer]
# container_name = "moonproof-indexer"
# image = "midnightntwrk/indexer-standalone"
tag = "4.3.0-pre.1"
# digest = "sha256:..."

# Named shell commands:
# - `[scripts.test]` overrides the default runner for `moonproof test`.
# - Any `[scripts.<name>]` entry can be invoked with `moonproof run <name>`.
# - `moonproof build` does NOT read `[scripts.build]`.
[scripts]
# test = "cargo nextest run"
# seed = "bun run scripts/seed.ts"
```

## Top-level sections

| Section / Key | Purpose |
| --- | --- |
| `default_network` | Active network preset (`localdev`, `localdev-emulator`, `preview`, `preprod`, `mainnet`, or custom `[networks.<name>]`). |
| `[project]` | Project `name` and host `language` (selects the default build and test runner). |
| `[toolchain]` | Pinned `compactc` version and `ir_source` (`auto`, `fork` for `contract.mpir`, or `lift` for stock `contract/index.js`). |
| `[networks.<name>]` | Custom or overridden network endpoints (`node_ws`, `indexer_http`, `proof_server_url`, `chain_kind`). Built-in presets need no entry. |
| `[wallet]` | Active keystore `default_wallet`, OS keychain unlock caching (`cache_unlock_in_keychain`, default `true`), and session TTL (`default_unlock_ttl`, default `"1h"`). |
| `[accounts.<name>]` | Named simulator and CLI accounts declaring at most one of `mnemonic`, `mnemonic_env`, or `wallet`. |
| `[contracts.<name>]` | Compact `source` path, optional `output_dir` (alias `out_dir`), optional `runtime_ir_sha256` integrity pin, `depends_on` DAG edges, `constructor_args` sentinels, `env_var`, and `incremental = true`. |
| `[dependencies]` | Compact library packages (`path`, `git` with `tag`/`branch`/`rev`, or `npm` with `version` and optional `registry`, plus optional `subdir`). |
| `[codegen]` / `[[codegen.targets]]` | Rust committed-source flags (`commit`, `out_dir`) plus one or more multi-language targets (`rust`, `typescript`, `python`, `go`, `kotlin`, `swift`, `csharp`, `ruby`, `dart`). |
| `[private_state]` | Redb private witness state `path`, `disabled` toggle, and optional `account_id` namespace override. |
| `[test]` | Typed defaults for `moonproof test` (`dir`, `output_dir`, `chain`, `workers`, `retries`, `timeout`, `coverage_min`, `privacy_audit`), plus pass-through extras for JS/TS runners. `chain` accepts `"simulator"` or a configured network preset; sandbox integration mode is enabled via `--integration` or Rust `#[moonproof_test::test(layer = "sandbox")]`. |
| `[audit]` | Static and dynamic privacy audit threshold (`fail_on`), `taint_args` toggle, and namespace-strict allowlist (`allow`). |
| `[dev]` / `[dev.harness.<svc>]` | Local Docker harness configuration (`docker_socket` defaulting to `"auto"`, `log_level`, `log_format`, and per-service `container_name`, `image`, `tag`, `digest` overrides for `node`, `indexer`, and `proof-server`). |
| `[scripts]` | Named shell scripts: `[scripts.test]` overrides `moonproof test`, and any `[scripts.<name>]` entry is invoked via `moonproof run <name>`. (`moonproof build` never reads `[scripts.build]`.) |

## Built-in network presets

Moonproof embeds 5 built-in network presets natively, so you do not need to declare them in `moonproof.toml`:

| Preset | Target |
| --- | --- |
| `localdev` (alias: `undeployed`) | Local Docker devnet (`127.0.0.1`). |
| `localdev-emulator` | Android emulator loopback (`10.0.2.2`) pointing at your host machine's local devnet. |
| `preview` | Public Midnight Preview testnet. |
| `preprod` | Midnight Preprod network. |
| `mainnet` | Midnight Mainnet. |

```bash title="Shell"
moonproof network list
moonproof network use preprod           # updates user config default_network
moonproof network use localdev --scope project
```

## Environment variables

| Variable | Purpose |
| --- | --- |
| `MOONPROOF_NETWORK` | Overrides `default_network` for CLI commands. |
| `MOONPROOF_WALLET` | Overrides `[wallet] default_wallet`. |
| `MOONPROOF_WALLET_PASSWORD` | Supplies the keystore password non-interactively (CI / scripts). |
| `MOONPROOF_OUTPUT` | Sets output mode (for example `json`, equivalent to `--json`). |
| `MOONPROOF_ASSUME_YES` | Skips interactive confirmation prompts (equivalent to `--yes`). |
| `MOONPROOF_LOG` | Controls CLI / daemon log verbosity filter. |
| `MOONPROOF_DOCKER_HOST` | Overrides `[dev] docker_socket` for Bollard Docker connections. |
| `MOONPROOF_JS_RUNTIME` | Selects JavaScript runtime (`bun` or `node`) for `moonproof test`, `console`, and `run`. |
| `MOONPROOF_PROVER_KEY_CACHE_SIZE` | Overrides the `ProverEngine` `ParsedCircuitCache` LRU capacity (default `32`). |
| `MOONPROOF_WALLET_SERVER_TOKEN` | Bearer auth token required by `moonproof wallet serve` / `moonproof-wallet-server`. |
| `MOONPROOF_CHAIN` | Selects the active test/script chain (`simulator` or a network preset). |
| `MOONPROOF_TRACE` | Enables simulator execution traces (`calls` or `full` / `1`). |
| `MOONPROOF_FUZZ_RUNS` | Scales property and invariant fuzzing iterations (set automatically by `moonproof test --fuzz`). |
| `MOONPROOF_PRIVACY_AUDIT` | Sets dynamic runtime privacy audit mode (`off`, `report`, or `fail`). |
| `MOONPROOF_AUDIT_ALLOW` | Comma-separated allowlist patterns merged into static and dynamic privacy audits. |
| `MOONPROOF_COVERAGE_OUT` | Per-process JSON fragment output path used by Rust, UniFFI, and Dart test binaries. |
| `MOONPROOF_COVERAGE_DIR` | Directory where TypeScript/JS test workers emit per-PID coverage fragments. |
| `MIDNIGHT_PP` | Overrides the Halo2 SRS and built-in key cache directory (default `~/.cache/midnight/zk-params`). |
| `BLOCKFROST_PROJECT_ID` | Default Blockfrost API project ID for Midnight networks that query Cardano/Blockfrost metadata. |
| `BLOCKFROST_PROJECT_ID_PREPROD` | Preprod-specific Blockfrost API project ID (takes precedence over `BLOCKFROST_PROJECT_ID`). |
| `BLOCKFROST_PROJECT_ID_MAINNET` | Mainnet-specific Blockfrost API project ID (takes precedence over `BLOCKFROST_PROJECT_ID`). |
| `COMPACT_DIR` | Root directory for locally installed `compactc` toolchains (default `~/.compact`). |
| `COMPACT_PATH` | Extra module search paths forwarded to `compactc` (automatically populated with `.moonproof/deps` by `moonproof`). |

## Semantic validation (`Config::validate`)

`moonproof check` and `moonproof config set` reject invalid configurations before compilation or network calls:

| Field | Rule |
| --- | --- |
| `[toolchain] ir_source` | Must be `auto`, `fork`, or `lift`. |
| `[audit] fail_on` | Must be `high`, `medium`, `med`, `low`, `none`, or `off`. |
| `[test] privacy_audit` | Must be `off`, `report`, or `fail`. |
| `[test] coverage_min` | Must lie in `0.0..=100.0`. |
| `[dev] log_format` | Must be `human` or `json`. |
| `[dev] log_level` | Must be `error`, `warn`, `info`, `debug`, or `trace`. |
| `[accounts.<name>]` | May set at most one of `mnemonic`, `mnemonic_env`, or `wallet`. |
| `[contracts.*]` | Every `depends_on` edge must reference a declared contract with no dependency cycles. |
