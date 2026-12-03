---
title: Configuration (moonproof.toml)
description: Schema-validated moonproof.toml manifest reference covering layered resolution, built-in network presets, contract dependency graphs, codegen targets, testing, and privacy auditing.
---

# Configuration (`moonproof.toml`)

Moonproof reads project settings from a single schema-validated `moonproof.toml` manifest at the repository root. Unknown keys are rejected (`deny_unknown_fields`), and semantic rules are verified by `Config::validate()` during `moonproof config set` and `moonproof check`.

## Layered resolution order

Configuration merges deterministically from lowest to highest precedence:

1. **Built-in defaults & network presets:** Embedded endpoints for `localdev`, `preview`, `preprod`, and `mainnet`.
2. **User config:** `$XDG_CONFIG_HOME/moonproof/config.toml` (or `~/.config/moonproof/config.toml`).
3. **Project manifest:** `moonproof.toml`, discovered by walking upward from the current working directory.
4. **Environment variables:** `MOONPROOF_NETWORK`, `MOONPROOF_WALLET`, `MOONPROOF_OUTPUT`, `MOONPROOF_ASSUME_YES`, `MOONPROOF_WALLET_PASSWORD`.
5. **CLI flags:** `--network`, `--wallet`, `--json`, and subcommand-specific overrides.

Inspect the merged configuration and the layer each value came from:

```bash title="Shell"
moonproof config list
moonproof config list --json
moonproof config get default_network
moonproof config set default_network preprod --scope user
```

## Complete `moonproof.toml` reference

```toml title="moonproof.toml"
# Active default network preset (`localdev`, `preview`, `preprod`, `mainnet`, or custom).
default_network = "localdev"

[project]
name = "my-dapp"
language = "rust" # rust | typescript | python | go | kotlin | swift | csharp | ruby

[toolchain]
compactc = "0.36.1-runtime-ir.1" # upstream release tag suffix for the contract.mpir-emitting compactc fork
ir_source = "auto" # auto | fork | lift

[wallet]
default_wallet = "dev"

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

# Contract graph, constructor arguments, and incremental deployment settings.
[contracts.trust_registry]
source = "contracts/trust_registry.compact"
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

# Multi-target typed contract code generation.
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
chain = "simulator"        # simulator | sandbox | <network-name>
workers = 4
retries = 0
timeout = 30000            # milliseconds
coverage_min = 75.0        # 0..=100
privacy_audit = "fail"     # off | report | fail

# Static and dynamic privacy auditing.
[audit]
fail_on = "high"           # high | medium | low | none
allow = [
  # Format: "<RULE>::<contract>.<circuit>::<witness>" (or prefix match)
  # "MP005::identity_registry.registerIdentity::ownerSecretKey",
]

# Private state storage for contract witnesses.
[private_state]
path = ".moonproof/private-state.redb"
disabled = false

# Custom network overrides (only needed for private or staging endpoints).
[networks.staging]
node_ws = "wss://rpc.staging.example.com"
indexer_http = "https://indexer.staging.example.com/api/v4/graphql"
proof_server_url = "https://prover.staging.example.com"
chain_kind = "preprod"     # localdev | preview | preprod | mainnet

# Local devnet harness and structured logging settings (`moonproof dev`).
[dev]
docker_socket = "unix:///var/run/docker.sock"
log_level = "info"
log_format = "human"       # human | json

# Optional shell command overrides for `moonproof test` or `moonproof build`.
[scripts]
# test = "cargo nextest run"
```

## Top-level sections

| Section / Key | Purpose |
| --- | --- |
| `default_network` | Active network preset (`localdev`, `preview`, `preprod`, `mainnet`, or custom `[networks.<name>]`). |
| `[project]` | Project `name` and host `language` (selects the default build and test runner). |
| `[toolchain]` | Pinned `compactc` version and `ir_source` (`auto`, `fork` for `contract.mpir`, or `lift` for stock `contract/index.js`). |
| `[networks.<name>]` | Custom or overridden network endpoints (`node_ws`, `indexer_http`, `proof_server_url`, `chain_kind`). Built-in presets need no entry. |
| `[wallet]` | Active keystore `default_wallet` and keystore storage path. |
| `[accounts.<name>]` | Named simulator and CLI accounts declaring at most one of `mnemonic`, `mnemonic_env`, or `wallet`. |
| `[contracts.<name>]` | Compact source path, `depends_on` DAG edges, `constructor_args` (`@wallet`, `@contract:<name>`, `@now`, `@nonce`, `@domain:<label>`), `env_var`, and `incremental = true`. |
| `[dependencies]` | Compact library packages (`path`, `git` with `tag`/`branch`/`rev`, or `npm` with `version`, plus optional `subdir`). |
| `[codegen]` / `[[codegen.targets]]` | One or more target languages (`rust`, `typescript`, `python`, `go`, `kotlin`, `swift`, `csharp`, `ruby`, `dart`) and output directories. |
| `[private_state]` | Private witness state storage path and toggle (`disabled`). |
| `[test]` | Typed defaults for `moonproof test` (`dir`, `output_dir`, `chain`, `workers`, `retries`, `timeout`, `coverage_min`, `privacy_audit`), plus pass-through extras for JS/TS runners. |
| `[audit]` | Static and dynamic privacy audit threshold (`fail_on`) and allowlist (`allow`). |
| `[dev]` | Local Docker harness configuration (`docker_socket`, `log_level`, `log_format`, `[dev.harness]`). |
| `[scripts]` | Optional shell overrides (`scripts.test`, `scripts.build` inside `[scripts]`) when replacing the language default runner. |

## Built-in network presets

You do not need to declare `[networks.localdev]`, `[networks.preview]`, `[networks.preprod]`, or `[networks.mainnet]` in `moonproof.toml`. Moonproof embeds them natively and resolves endpoints automatically:

```bash title="Shell"
moonproof network list
moonproof network use preprod           # updates user config default_network
moonproof network use localdev --scope project
```

## Semantic validation (`Config::validate`)

`moonproof check` and `moonproof config set` reject invalid configurations before compilation or network calls:

- **`[toolchain] ir_source`:** Must be `auto`, `fork`, or `lift`.
- **`[audit] fail_on`:** Must be `high`, `medium`, `low`, or `none`.
- **`[test] privacy_audit`:** Must be `off`, `report`, or `fail`.
- **`[test] coverage_min`:** Must lie in `0.0..=100.0`.
- **`[accounts.<name>]`:** May set at most one of `mnemonic`, `mnemonic_env`, or `wallet`.
- **`[contracts.*]`:** Every `depends_on` edge must reference a declared contract with no dependency cycles.
