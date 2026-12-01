# Configuration (`moonproof.toml`)

Moonproof is configured through a single, strictly typed, schema-validated `moonproof.toml` manifest at the root of your project. Unknown fields are rejected (`deny_unknown_fields`), and semantic constraints are enforced by `Config::validate()` during `moonproof config set` and `moonproof check`.

## Layered resolution order

Configuration merges deterministically from lowest to highest precedence:

1. **Built-in defaults & network presets** (`localdev`, `preview`, `preprod`, `mainnet`)
2. **User config** (`$XDG_CONFIG_HOME/moonproof/config.toml` or `~/.config/moonproof/config.toml`)
3. **Project manifest** (`moonproof.toml`, discovered by walking upward from the current directory)
4. **Environment variables** (`MOONPROOF_NETWORK`, `MOONPROOF_WALLET`, `MOONPROOF_OUTPUT`, `MOONPROOF_ASSUME_YES`, `MOONPROOF_WALLET_PASSWORD`, etc.)
5. **CLI flags** (`--network`, `--wallet`, `--json`, etc.)

Inspect the effective merged configuration and where every value came from:

```bash
moonproof config list
moonproof config list --json
moonproof config get default_network
moonproof config set default_network preprod --scope user
```

## Complete `moonproof.toml` reference

```toml
# Top-level active default network preset.
# Built-in presets (`localdev`, `preview`, `preprod`, `mainnet`) work out of the box.
default_network = "localdev"

[project]
name = "my-dapp"
language = "rust" # rust | typescript | python | go | kotlin | swift | csharp | ruby

[toolchain]
compactc = "0.36.1-runtime-ir.1"
ir_source = "auto" # auto | fork | lift

[wallet]
default_wallet = "dev"

# Named accounts shared by the simulator, tests, scripts, and faucet.
# Provide exactly ONE of: `mnemonic`, `mnemonic_env`, or `wallet`.
[accounts.alice]
mnemonic_env = "ALICE_MNEMONIC"

[accounts.deployer]
wallet = "dev"

# Compact library dependencies materialized under .moonproof/deps/<name>/
# and forwarded to `compactc --compact-path`.
[dependencies]
openzeppelin = { git = "https://github.com/OpenZeppelin/compact-contracts", rev = "d6c2e0f00783845eb9ca07d1ae9cebc4bf9623f6", subdir = "contracts/src" }

# Contract graph, constructor arguments, and deployment behavior.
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

# Multi-target code generation.
[[codegen.targets]]
lang = "rust"
out = "src/contracts"

[[codegen.targets]]
lang = "typescript"
out = "web/src/contracts"

# Declarative test defaults (runner-specific extra keys pass through).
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
  # Format: "<RULE>::<contract>.<circuit>::<witness>" (or prefix)
  # "MP005::identity_registry.registerIdentity::ownerSecretKey",
]

# Private state storage configuration for contract witnesses.
[private_state]
path = ".moonproof/private-state.redb"
disabled = false

# Custom network overrides (only needed for private/custom endpoints).
[networks.staging]
node_ws = "wss://rpc.staging.example.com"
indexer_http = "https://indexer.staging.example.com/api/v4/graphql"
proof_server_url = "https://prover.staging.example.com"
chain_kind = "preprod"     # localdev | preview | preprod | mainnet

# Local devnet harness & logging settings (`moonproof dev`).
[dev]
docker_socket = "unix:///var/run/docker.sock"
log_level = "info"
log_format = "human"       # human | json

# Optional Anchor-style script overrides for `moonproof test` / `moonproof build`.
[scripts]
# test = "cargo nextest run"
```

## Top-level sections

| Section / Key | Purpose |
| --- | --- |
| `default_network` | Active network preset (`localdev`, `preview`, `preprod`, `mainnet`, or custom `[networks.<name>]`). |
| `[project]` | Project `name` and host `language` (selects default test runner and build stage). |
| `[toolchain]` | Pinned `compactc` version and `ir_source` (`auto`, `fork`, or `lift`). |
| `[networks.<name>]` | Custom or overridden network endpoints (`node_ws`, `indexer_http`, `proof_server_url`, `chain_kind`). Built-in presets need no entry. |
| `[wallet]` | Active keystore `default_wallet` and keystore directory settings. |
| `[accounts.<name>]` | Named simulator/CLI accounts using mutually exclusive `mnemonic`, `mnemonic_env`, or `wallet`. |
| `[contracts.<name>]` | Compact source path, `depends_on` DAG edges, `constructor_args` (supporting `@wallet`, `@contract:<name>`, `@now`, `@nonce`), `env_var`, and `incremental = true`. |
| `[dependencies]` | Compact library packages (`path`, `git` + `tag`/`branch`/`rev`, or `npm` + `version`, with optional `subdir`). |
| `[codegen]` / `[[codegen.targets]]` | One or more target languages (`rust`, `typescript`, `python`, `go`, `kotlin`, `swift`, `csharp`, `ruby`, `dart`) and output paths. |
| `[private_state]` | Private witness state persistence backend and directory. |
| `[test]` | Strictly typed defaults for `moonproof test` (`dir`, `output_dir`, `chain`, `workers`, `retries`, `timeout`, `coverage_min`, `privacy_audit`), plus pass-through extras for JS/TS runners. |
| `[audit]` | Static & dynamic privacy audit threshold (`fail_on`) and structured suppression list (`allow`). |
| `[dev]` | Local Docker harness configuration (`docker_socket`, `log_level`, `log_format`, `[dev.harness]`). |
| `[scripts]` | Optional shell overrides (`[scripts.test]`, `[scripts.build]`) when bypassing the language default runner. |

## Built-in network presets

You do **not** need to copy-paste `[networks.localdev]`, `[networks.preview]`, `[networks.preprod]`, or `[networks.mainnet]` into `moonproof.toml`. Moonproof embeds them natively and resolves endpoints automatically:

```bash
moonproof network list
moonproof network use preprod           # updates user config default_network
moonproof network use localdev --scope project
```

## Semantic validation (`Config::validate`)

`moonproof check` and `moonproof config set` validate every semantic constraint:
- `[toolchain] ir_source` must be `auto`, `fork`, or `lift`
- `[audit] fail_on` must be `high`, `medium`, `low`, or `none`
- `[test] privacy_audit` must be `off`, `report`, or `fail`
- `[test] coverage_min` must be in `0.0..=100.0`
- Every `[accounts.<name>]` entry must declare **at most one** of `mnemonic`, `mnemonic_env`, or `wallet`
- Every `depends_on` edge in `[contracts.*]` must reference a declared contract with no cycles
