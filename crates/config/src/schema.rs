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
    /// Active default network preset (e.g. `"localdev"`, `"preview"`, `"preprod"`, `"mainnet"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_network: Option<String>,
    #[serde(default)]
    pub networks: BTreeMap<String, NetworkSection>,
    pub wallet: Option<WalletSection>,
    pub dev: Option<DevSection>,
    /// Named accounts used by the simulator, tests, scripts, and faucet.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub accounts: BTreeMap<String, AccountSection>,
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
    /// Declarative test runner configuration (`[test]`), read by
    /// `moonproof test` across all languages (with pass-through keys
    /// preserved in `extra` for JS/TS runners).
    #[serde(default, skip_serializing_if = "TestSection::is_empty")]
    pub test: TestSection,
}

impl Config {
    /// Resolve a declared account from `[accounts.<name>]`.
    #[must_use]
    pub fn account(&self, name: &str) -> Option<&AccountSection> {
        self.accounts.get(name)
    }

    /// All declared accounts from `[accounts.*]`.
    #[must_use]
    pub fn all_accounts(&self) -> BTreeMap<&str, &AccountSection> {
        self.accounts
            .iter()
            .map(|(k, v)| (k.as_str(), v))
            .collect()
    }

    /// Effective default network.
    #[must_use]
    pub fn effective_default_network(&self) -> Option<&str> {
        self.default_network.as_deref()
    }

    /// Semantic validation of typed config fields beyond TOML syntax.
    ///
    /// Returns `Ok(())` when every configured value is valid, or a list of
    /// human-readable diagnostic messages describing every violation.
    ///
    /// # Errors
    ///
    /// Returns `Err(Vec<String>)` containing one entry per validation error.
    pub fn validate(&self) -> Result<(), Vec<String>> {
        let mut errs = Vec::new();
        if let Some(tc) = &self.toolchain {
            if let Some(src) = &tc.ir_source {
                if !matches!(src.as_str(), "auto" | "fork" | "lift") {
                    errs.push(format!(
                        "[toolchain] ir_source = {src:?} is invalid (expected `auto`, `fork`, or `lift`)"
                    ));
                }
            }
        }
        if let Some(audit) = &self.audit {
            if let Some(fail_on) = &audit.fail_on {
                if !matches!(
                    fail_on.trim().to_ascii_lowercase().as_str(),
                    "high" | "medium" | "med" | "low" | "none" | "off"
                ) {
                    errs.push(format!(
                        "[audit] fail_on = {fail_on:?} is invalid (expected `high`, `medium`, `low`, or `none`)"
                    ));
                }
            }
        }
        if let Some(mode) = &self.test.privacy_audit {
            if !matches!(
                mode.trim().to_ascii_lowercase().as_str(),
                "off" | "report" | "fail"
            ) {
                errs.push(format!(
                    "[test] privacy_audit = {mode:?} is invalid (expected `off`, `report`, or `fail`)"
                ));
            }
        }
        if let Some(min) = self.test.coverage_min {
            if !(0.0..=100.0).contains(&min) {
                errs.push(format!(
                    "[test] coverage_min = {min} must be between 0 and 100"
                ));
            }
        }
        if let Some(dev) = &self.dev {
            if let Some(fmt) = &dev.log_format {
                if !matches!(fmt.as_str(), "human" | "json") {
                    errs.push(format!(
                        "[dev] log_format = {fmt:?} is invalid (expected `human` or `json`)"
                    ));
                }
            }
            if let Some(lvl) = &dev.log_level {
                if !matches!(lvl.as_str(), "error" | "warn" | "info" | "debug" | "trace") {
                    errs.push(format!(
                        "[dev] log_level = {lvl:?} is invalid (expected `error`, `warn`, `info`, `debug`, or `trace`)"
                    ));
                }
            }
        }
        for (name, acct) in self.all_accounts() {
            let sources = usize::from(acct.mnemonic.is_some())
                + usize::from(acct.mnemonic_env.is_some())
                + usize::from(acct.wallet.is_some());
            if sources > 1 {
                errs.push(format!(
                    "[accounts.{name}] must set at most one of `mnemonic`, `mnemonic_env`, or `wallet`"
                ));
            }
        }
        if errs.is_empty() {
            Ok(())
        } else {
            Err(errs)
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

/// Local devnet container harness and logging settings (`[dev]`).
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct DevSection {
    pub docker_socket: Option<String>,
    pub log_level: Option<String>,
    pub log_format: Option<String>,
    #[serde(default)]
    pub harness: BTreeMap<String, HarnessOverrideSection>,
}

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HarnessOverrideSection {
    pub container_name: Option<String>,
    pub image: Option<String>,
    pub tag: Option<String>,
    pub digest: Option<String>,
}

/// One entry in `[accounts.<name>]`. Mutually-exclusive sources: inline
/// mnemonic, env-sourced mnemonic, or moonproof wallet reference.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AccountSection {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mnemonic: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mnemonic_env: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wallet: Option<String>,
}

#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ContractSection {
    /// Path to the `.compact` source.  Used by `moonproof build` to
    /// drive `compactc`.
    pub source: Option<String>,
    /// Directory holding compactc output for this contract. Defaults
    /// to `managed/<name>/` when absent.
    #[serde(alias = "out_dir", default, skip_serializing_if = "Option::is_none")]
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

/// `[toolchain]` — Compact compiler version pin and IR acquisition mode.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ToolchainSection {
    /// Optional declarative `compactc` compiler version pin (e.g. `"0.28.0"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compactc: Option<String>,
    /// `auto` (default) | `fork` | `lift`. Selects whether `build` /
    /// `deploy` fork-compile the `.compact` source with the patched
    /// compactc, lift the stock compactc output, or pick automatically.
    /// Parsed into `moonproof_compactc_runner::IrSource` at the use site.
    #[serde(default, skip_serializing_if = "Option::is_none")]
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
    #[serde(alias = "out_dir", default, skip_serializing_if = "Option::is_none")]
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
        default_network: Some("localdev".to_owned()),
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
            harness: BTreeMap::new(),
        }),
        accounts: BTreeMap::new(),
        contracts: BTreeMap::new(),
        dependencies: BTreeMap::new(),
        codegen: None,
        private_state: None,
        toolchain: None,
        audit: None,
        scripts: BTreeMap::new(),
        test: TestSection::default(),
    }
}

/// Declarative test runner configuration (`[test]` in `moonproof.toml`).
///
/// Shared across every supported host language (`moonproof test`).
/// Runner-specific keys pass through in [`Self::extra`].
#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TestSection {
    /// Directory containing test files (e.g. `"tests"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dir: Option<String>,
    /// Output directory for coverage, privacy audit, and runner reports (default `"test-results"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_dir: Option<String>,
    /// Default chain for tests (`"simulator"` or a configured network preset).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chain: Option<String>,
    /// Parallel worker count (TypeScript / JS runner).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workers: Option<u32>,
    /// Retries for failing tests (TypeScript / JS runner).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retries: Option<u32>,
    /// Per-test timeout in milliseconds (TypeScript / JS runner).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout: Option<u64>,
    /// Minimum exported-circuit coverage percentage (`0..=100`) enforced under `--coverage`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub coverage_min: Option<f64>,
    /// Default runtime privacy audit mode (`"off"`, `"report"`, `"fail"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub privacy_audit: Option<String>,
    /// Runner-specific pass-through options (`reporter`, `projects`, ...).
    #[serde(flatten)]
    pub extra: toml::Table,
}

impl TestSection {
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.dir.is_none()
            && self.output_dir.is_none()
            && self.chain.is_none()
            && self.workers.is_none()
            && self.retries.is_none()
            && self.timeout.is_none()
            && self.coverage_min.is_none()
            && self.privacy_audit.is_none()
            && self.extra.is_empty()
    }

    /// Resolve the configured chain.
    #[must_use]
    pub fn effective_chain(&self) -> Option<&str> {
        self.chain.as_deref()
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

[accounts.alice]
mnemonic = "abandon abandon ... art"

[accounts.charlie]
mnemonic_env = "MOONPROOF_CHARLIE_MNEMONIC"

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
                .account("charlie")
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
    fn default_network_is_top_level() {
        let c: Config = toml::from_str("default_network = \"preview\"\n").unwrap();
        assert_eq!(c.effective_default_network(), Some("preview"));
        assert_eq!(defaults().effective_default_network(), Some("localdev"));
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
            assert!(
                c.validate().is_ok(),
                "{} failed validation: {:?}",
                manifest.display(),
                c.validate()
            );
            assert!(
                c.contracts.contains_key("counter"),
                "{} must declare [contracts.counter]",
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
    fn typed_test_section_accounts_and_validation() {
        let raw = r#"
default_network = "localdev"

[project]
name = "demo"
language = "rust"

[toolchain]
compactc = "0.28.0"
ir_source = "lift"

[accounts.alice]
mnemonic_env = "ALICE_MNEMONIC"

[accounts.bob]
wallet = "dev"

[test]
dir = "tests"
output_dir = "out"
chain = "simulator"
coverage_min = 80.0
privacy_audit = "fail"
"#;
        let cfg: Config = toml::from_str(raw).unwrap();
        assert!(cfg.validate().is_ok());
        assert_eq!(cfg.effective_default_network(), Some("localdev"));
        assert_eq!(cfg.toolchain.as_ref().unwrap().compactc.as_deref(), Some("0.28.0"));
        assert_eq!(cfg.account("alice").unwrap().mnemonic_env.as_deref(), Some("ALICE_MNEMONIC"));
        assert_eq!(cfg.account("bob").unwrap().wallet.as_deref(), Some("dev"));
        assert_eq!(cfg.all_accounts().len(), 2);
        assert_eq!(cfg.test.dir.as_deref(), Some("tests"));
        assert_eq!(cfg.test.output_dir.as_deref(), Some("out"));
        assert_eq!(cfg.test.effective_chain(), Some("simulator"));
        assert_eq!(cfg.test.coverage_min, Some(80.0));
        assert_eq!(cfg.test.privacy_audit.as_deref(), Some("fail"));

        // Validation catches bad enum values and out-of-range coverage_min.
        let bad: Config = toml::from_str(
            "[toolchain]\nir_source = \"bogus\"\n[audit]\nfail_on = \"critical\"\n[test]\ncoverage_min = 120.0\nprivacy_audit = \"loud\"\n",
        )
        .unwrap();
        let errs = bad.validate().unwrap_err();
        assert_eq!(errs.len(), 4);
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
