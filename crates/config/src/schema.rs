//! Strongly-typed mirror of the on-disk `moonproof.toml` schema.
//!
//! Every field is optional at the layer level so each layer can
//! contribute partial values that the resolver merges. After
//! resolution the layered [`Config`] is collapsed against
//! [`Defaults`] to produce a fully-evaluated runtime view.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub project: Option<ProjectSection>,
    /// Compat spelling of `[dev] default_network`. Earlier `config set`
    /// builds wrote the key at the top level, so both layers keep
    /// accepting it; [`Config::normalize`] folds it into the canonical
    /// home and the canonical spelling wins when a file carries both.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_network: Option<String>,
    #[serde(default)]
    pub networks: BTreeMap<String, NetworkSection>,
    pub wallet: Option<WalletSection>,
    pub dev: Option<DevSection>,
    #[serde(default)]
    pub contracts: BTreeMap<String, ContractSection>,
    /// Compact contract library dependencies (`[dependencies]`), materialized
    /// under `.moonproof/deps/<name>/` and forwarded to `compactc --compact-path`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub dependencies: BTreeMap<String, DependencySpec>,
    pub codegen: Option<CodegenSection>,
    pub private_state: Option<PrivateStateSection>,
    pub toolchain: Option<ToolchainSection>,
    /// Static and dynamic privacy auditing configuration (`[audit]`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audit: Option<AuditSection>,
    /// Anchor-style script table. `moonproof test` /
    /// `moonproof build` / etc. consult `[scripts.<verb>]` first; if
    /// present, the value runs as a shell command. When absent, the
    /// command falls back to the language-default runner picked from
    /// `[project] language`.
    #[serde(default)]
    pub scripts: BTreeMap<String, String>,
    /// The built-in test runner's configuration (Playwright's: `testMatch`,
    /// `timeout`, `workers`, `retries`, `reporter`, `use`, `projects`, ...),
    /// read by `moonproof test` for TypeScript and JavaScript projects.
    #[serde(default, skip_serializing_if = "toml::Table::is_empty")]
    pub test: toml::Table,
}

impl Config {
    /// Fold the top-level `default_network` compat spelling into
    /// `[dev] default_network`. The dev-section spelling wins when a
    /// file carries both. Layers are normalized at load so the rest of
    /// the resolver only ever sees the canonical location.
    pub fn normalize(&mut self) {
        if let Some(net) = self.default_network.take() {
            let dev = self.dev.get_or_insert_with(DevSection::default);
            if dev.default_network.is_none() {
                dev.default_network = Some(net);
            }
        }
    }
}

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProjectSection {
    pub name: Option<String>,
    pub language: Option<String>,
}

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NetworkSection {
    pub node_ws: Option<String>,
    pub indexer_http: Option<String>,
    pub proof_server_url: Option<String>,
    pub chain_kind: Option<String>,
}

/// Configuration of the redb-backed disk store that persists contract
/// private state + signing keys across runs. Absent / `disabled = true`
/// keeps the CLI on the legacy in-memory provider — useful for one-shot
/// scripts and CI runs that don't need persistence.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct PrivateStateSection {
    /// Path to the redb file. When relative, resolved against the
    /// project root. Defaults to `<project>/.moonproof/private-state.redb`.
    pub path: Option<String>,
    /// Set true to bypass the disk store and use in-memory only.
    pub disabled: Option<bool>,
    /// Override the per-wallet account id used to namespace keys
    /// inside the redb file. Defaults to a hex of the wallet owner
    /// bytes — leave unset unless you know you need a custom value.
    pub account_id: Option<String>,
}

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WalletSection {
    pub default_wallet: Option<String>,
    pub cache_unlock_in_keychain: Option<bool>,
    pub default_unlock_ttl: Option<String>,
}

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct DevSection {
    pub docker_socket: Option<String>,
    pub log_level: Option<String>,
    pub log_format: Option<String>,
    pub default_network: Option<String>,
    #[serde(default)]
    pub harness: BTreeMap<String, HarnessOverrideSection>,
    #[serde(default)]
    pub accounts: BTreeMap<String, AccountSection>,
}

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HarnessOverrideSection {
    pub container_name: Option<String>,
    pub image: Option<String>,
    pub tag: Option<String>,
    pub digest: Option<String>,
}

/// One entry in `[dev.accounts]`. Mutually-exclusive sources: inline
/// mnemonic, env-sourced mnemonic, or moonproof wallet reference.
/// Validated at use-site, not at parse-site, so the file can carry a
/// mistaken combination as long as no command actually consumes it.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AccountSection {
    pub mnemonic: Option<String>,
    #[serde(rename = "mnemonic-env")]
    pub mnemonic_env: Option<String>,
    pub wallet: Option<String>,
}

#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ContractSection {
    /// Path to the `.compact` source.  Used by `moonproof build` to
    /// drive `compactc`.
    pub source: Option<String>,
    /// Directory holding compactc output for this contract.  Defaults
    /// to `zk/<name>/` when absent (the layout `compactc <src>
    /// --output zk/<name>` produces).  Codegen reads
    /// `runtime-ir.cbor` + `manifest.toml` + the keys/zkir
    /// subdirectories from here.
    pub output_dir: Option<String>,
    /// Optional inline TOML map of constructor argument values.  Read
    /// at deploy time and decoded against the IR's
    /// `constructor.arguments` shape.  Empty for contracts with no
    /// constructor args.
    #[serde(default)]
    pub constructor_args: BTreeMap<String, toml::Value>,
    /// Other contracts (must exist in this `[contracts]` table) that
    /// this contract calls into. Drives codegen's cross-contract
    /// handle emission and the topological order in which contracts
    /// are deployed by `moonproof deploy --all`. Empty for standalone
    /// contracts.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub depends_on: Vec<String>,
    /// Optional sha256 hex digest of the contract's
    /// `runtime-ir.cbor`. When set, build/codegen rehash the file and
    /// error on mismatch — guards against a silent recompile shifting
    /// bytes out from under callers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runtime_ir_sha256: Option<String>,
    /// Optional environment variable name emitted by `moonproof contract env`
    /// for this contract's deployed address (defaults to
    /// `MIDNIGHT_<UPPER_SNAKE_NAME>_ADDRESS`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub env_var: Option<String>,
    /// When `true`, `moonproof deploy` deploys this contract incrementally
    /// across a deploy transaction plus maintenance transactions (equivalent to
    /// passing `--incremental` on the command line).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub incremental: Option<bool>,
}

/// One entry in `[dependencies]` declaring an external Compact contract
/// library (local path, Git repository, or npm registry tarball).
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct DependencySpec {
    /// Local filesystem directory path (resolved relative to the project root).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// Git repository URL (`https://...`, `ssh://...`, `file://...`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub git: Option<String>,
    /// Optional git tag to check out (mutually exclusive with `branch` / `rev`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tag: Option<String>,
    /// Optional git branch to track (mutually exclusive with `tag` / `rev`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    /// Optional exact git commit SHA (mutually exclusive with `tag` / `branch`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rev: Option<String>,
    /// npm package name (e.g. `"@openzeppelin/compact-contracts"`), fetched
    /// natively as a `.tgz` tarball without requiring Node.js.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub npm: Option<String>,
    /// Exact version for an `npm` dependency (e.g. `"0.0.1-alpha.1"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// Optional npm registry base URL (defaults to `"https://registry.npmjs.org"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub registry: Option<String>,
    /// Optional relative subdirectory inside the fetched source containing the
    /// `.compact` module root (e.g. `"contracts/src"` for `OpenZeppelin`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subdir: Option<String>,
}

/// `[toolchain]` — how the compact dev loop produces `runtime-ir.cbor`.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ToolchainSection {
    /// `auto` (default) | `fork` | `lift`. Selects whether `build` /
    /// `deploy` fork-compile the `.compact` source with the patched
    /// compactc, lift the stock compactc output, or pick automatically.
    /// Parsed into `moonproof_compactc_runner::IrSource` at the use site.
    pub ir_source: Option<String>,
}

/// One entry in `[[codegen.targets]]` for polyglot projects that emit bindings
/// for multiple host languages (e.g. Rust backend + Swift/TypeScript wallet) in
/// a single `moonproof build` or `moonproof codegen` run.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CodegenTargetSection {
    /// Target language (`rust`, `ts`, `swift`, `kotlin`, `python`, `go`, `csharp`, `ruby`, `dart`).
    pub lang: String,
    /// Output directory relative to project root (defaults to `managed/<contract>/contract/`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub out: Option<String>,
}

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct CodegenSection {
    /// When `true`, `moonproof codegen` writes generated Rust source
    /// directly into the project (`out_dir`, default
    /// `src/contracts/`).  When `false` (the default), only the
    /// build.rs path emits — into Cargo's `OUT_DIR` so generated
    /// source stays out of git.
    pub commit: Option<bool>,
    /// Where to write committed output when `commit = true`.  Default
    /// `src/contracts/`.
    pub out_dir: Option<String>,
    /// Optional list of multi-language codegen targets (`[[codegen.targets]]`).
    /// When non-empty, `moonproof build` and `moonproof codegen` (without
    /// `--lang`) emit every target in order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub targets: Vec<CodegenTargetSection>,
}

/// Built-in defaults used when neither the project nor user layer
/// supplies a value. These are also what `moonproof config list`
/// reports as the bottom layer.
///
/// Network entries come from `moonproof_wallet::session::presets` so
/// CLI, SDK, and the Flutter wallet share one URL table — touching a
/// network endpoint requires editing exactly one file (`crates/wallet/
/// src/session/presets.rs`).
pub fn defaults() -> Config {
    let mut networks = BTreeMap::new();
    for preset in moonproof_wallet::session::all_presets() {
        networks.insert(
            preset.name.clone(),
            NetworkSection {
                node_ws: Some(preset.node_ws.clone()),
                indexer_http: Some(preset.indexer_http.clone()),
                proof_server_url: preset.proof_server_url.clone(),
                chain_kind: Some(preset.chain_kind.clone()),
            },
        );
    }
    Config {
        project: None,
        default_network: None,
        networks,
        wallet: Some(WalletSection {
            default_wallet: None,
            cache_unlock_in_keychain: Some(true),
            default_unlock_ttl: Some("1h".to_owned()),
        }),
        dev: Some(DevSection {
            docker_socket: Some("auto".to_owned()),
            log_level: Some("info".to_owned()),
            log_format: Some("human".to_owned()),
            default_network: Some("localdev".to_owned()),
            harness: BTreeMap::new(),
            accounts: BTreeMap::new(),
        }),
        contracts: BTreeMap::new(),
        dependencies: BTreeMap::new(),
        codegen: None,
        private_state: None,
        toolchain: None,
        audit: None,
        scripts: BTreeMap::new(),
        test: toml::Table::new(),
    }
}

/// Privacy auditing configuration (`[audit]` in `moonproof.toml`).
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AuditSection {
    /// Allowlist patterns suppressing intentional disclosures in static
    /// (`moonproof audit`) and dynamic (`moonproof test --privacy-audit`)
    /// audits.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub allow: Vec<String>,
    /// Default failure severity threshold for `moonproof audit`
    /// (`high`, `medium`, `low`, or `none`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fail_on: Option<String>,
    /// When `true`, also treat exported circuit arguments as taint sources.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub taint_args: Option<bool>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_carry_localdev_network() {
        let d = defaults();
        let net = d.networks.get("localdev").unwrap();
        assert_eq!(net.node_ws.as_deref(), Some("ws://127.0.0.1:9944"));
        assert_eq!(
            net.indexer_http.as_deref(),
            Some("http://127.0.0.1:8088/api/v4/graphql")
        );
        assert_eq!(net.chain_kind.as_deref(), Some("localdev"));
    }

    #[test]
    fn defaults_set_dev_log_level_to_info() {
        let d = defaults();
        let dev = d.dev.unwrap();
        assert_eq!(dev.log_level.as_deref(), Some("info"));
        assert_eq!(dev.log_format.as_deref(), Some("human"));
    }

    #[test]
    fn empty_toml_parses_to_default_config() {
        let c: Config = toml::from_str("").unwrap();
        assert!(c.project.is_none());
        assert!(c.networks.is_empty());
    }

    #[test]
    fn full_schema_round_trips_through_toml() {
        let raw = r#"
[project]
name = "demo"
language = "rust"

[networks.localdev]
node_ws = "ws://127.0.0.1:9944"
indexer_http = "http://127.0.0.1:8088/api/v4/graphql"
chain_kind = "localdev"

[wallet]
default_wallet = "dev"
cache_unlock_in_keychain = true
default_unlock_ttl = "8h"

[dev]
docker_socket = "auto"
log_format = "json"

[dev.harness.indexer]
tag = "4.3.0-pre.1"
digest = "sha256:cafebabe"

[dev.accounts.alice]
mnemonic = "abandon abandon ... art"

[dev.accounts.charlie]
mnemonic-env = "MOONPROOF_CHARLIE_MNEMONIC"

[contracts.counter]
source = "contracts/counter.compact"
"#;
        let parsed: Config = toml::from_str(raw).unwrap();
        assert_eq!(
            parsed.project.as_ref().unwrap().name.as_deref(),
            Some("demo")
        );
        assert_eq!(
            parsed
                .dev
                .as_ref()
                .unwrap()
                .harness
                .get("indexer")
                .unwrap()
                .tag
                .as_deref(),
            Some("4.3.0-pre.1")
        );
        assert_eq!(
            parsed
                .dev
                .as_ref()
                .unwrap()
                .accounts
                .get("charlie")
                .unwrap()
                .mnemonic_env
                .as_deref(),
            Some("MOONPROOF_CHARLIE_MNEMONIC")
        );

        // Round-trip via toml::to_string + re-parse must preserve.
        let written = toml::to_string(&parsed).unwrap();
        let reparsed: Config = toml::from_str(&written).unwrap();
        assert_eq!(parsed, reparsed);
    }

    #[test]
    fn top_level_default_network_parses_and_normalizes_into_dev() {
        let mut c: Config = toml::from_str("default_network = \"preview\"\n").unwrap();
        assert_eq!(c.default_network.as_deref(), Some("preview"));
        c.normalize();
        assert!(c.default_network.is_none());
        assert_eq!(c.dev.unwrap().default_network.as_deref(), Some("preview"));
    }

    #[test]
    fn dev_section_spelling_wins_over_top_level_compat() {
        let raw = r#"
default_network = "preview"

[dev]
default_network = "localdev"
"#;
        let mut c: Config = toml::from_str(raw).unwrap();
        c.normalize();
        assert_eq!(c.dev.unwrap().default_network.as_deref(), Some("localdev"));
    }

    #[test]
    fn every_scaffold_template_manifest_parses_against_schema() {
        let templates_root =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../templates");
        let mut checked = 0;
        for lang in std::fs::read_dir(&templates_root).unwrap() {
            let manifest = lang.unwrap().path().join("counter/moonproof.toml.tmpl");
            if !manifest.is_file() {
                continue;
            }
            let raw = std::fs::read_to_string(&manifest)
                .unwrap()
                .replace("{{name}}", "demo")
                .replace("{{language}}", "rust");
            let c: Config = toml::from_str(&raw)
                .unwrap_or_else(|e| panic!("{} does not parse: {e}", manifest.display()));
            assert_eq!(
                c.wallet.as_ref().and_then(|w| w.default_wallet.as_deref()),
                Some("dev"),
                "{} must set [wallet] default_wallet",
                manifest.display()
            );
            assert_eq!(
                c.dev.as_ref().and_then(|d| d.default_network.as_deref()),
                Some("localdev"),
                "{} must set [dev] default_network",
                manifest.display()
            );
            checked += 1;
        }
        assert!(checked >= 8, "expected >= 8 templates, found {checked}");
    }

    #[test]
    fn toolchain_ir_source_parses() {
        let c: Config = toml::from_str("[toolchain]\nir_source = \"lift\"\n").unwrap();
        assert_eq!(
            c.toolchain.as_ref().unwrap().ir_source.as_deref(),
            Some("lift")
        );
        // Round-trips through toml.
        let written = toml::to_string(&c).unwrap();
        let reparsed: Config = toml::from_str(&written).unwrap();
        assert_eq!(c, reparsed);
    }

    #[test]
    fn audit_section_parses_and_round_trips() {
        let raw = r#"
[audit]
allow = ["vault.withdraw::witness:secret", "MP005::registry.inc::localCount"]
fail_on = "medium"
taint_args = true
"#;
        let c: Config = toml::from_str(raw).unwrap();
        let audit = c.audit.as_ref().unwrap();
        assert_eq!(audit.allow.len(), 2);
        assert_eq!(audit.fail_on.as_deref(), Some("medium"));
        assert_eq!(audit.taint_args, Some(true));
        let written = toml::to_string(&c).unwrap();
        let reparsed: Config = toml::from_str(&written).unwrap();
        assert_eq!(c, reparsed);
    }

    #[test]
    fn unknown_fields_are_rejected() {
        let raw = r#"
[wallet]
default_wallet = "dev"
unknown_field = "x"
"#;
        let r: Result<Config, _> = toml::from_str(raw);
        assert!(r.is_err());
    }
}
