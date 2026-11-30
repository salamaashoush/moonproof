//! Layered loader. Walks the four sources (project file, user file,
//! defaults; CLI flag and env var are layered per-command above this)
//! and merges them into a [`ResolvedConfig`].

use std::path::PathBuf;

use anyhow::{Context, Result};

use super::paths::{user_path, walk_project_root};
use super::schema::{
    defaults, AccountSection, CodegenSection, Config, ContractSection, DevSection,
    HarnessOverrideSection, NetworkSection, PrivateStateSection, ProjectSection, ToolchainSection,
    WalletSection,
};

/// Identifies which layer a value resolved against.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LayerSource {
    Project(PathBuf),
    User(PathBuf),
    Defaults,
}

#[derive(Debug, Clone)]
pub struct ResolvedConfig {
    pub merged: Config,
    pub project_path: Option<PathBuf>,
    pub user_path: PathBuf,
    pub project_layer: Option<Config>,
    pub user_layer: Option<Config>,
}

impl ResolvedConfig {
    /// Resolve the project root directory (the parent directory of
    /// `moonproof.toml`), falling back to the current working directory when
    /// invoked outside a project.
    ///
    /// # Errors
    ///
    /// Returns an error if no project config was found and the current working
    /// directory cannot be determined.
    pub fn project_root(&self) -> Result<PathBuf> {
        if let Some(root) = self.project_path.as_ref().and_then(|p| p.parent()) {
            return Ok(root.to_path_buf());
        }
        std::env::current_dir().context("getting current working directory")
    }

    /// Walk every layer in priority order and report the source of
    /// the first non-`None` value for `key` (a dotted path like
    /// `wallet.default_wallet` or `networks.localdev.node_ws`).
    pub fn lookup(&self, key: &str) -> Option<(String, LayerSource)> {
        let pjt = self
            .project_layer
            .as_ref()
            .and_then(|c| read_dotted(c, key));
        if let Some(v) = pjt {
            return Some((
                v,
                LayerSource::Project(
                    self.project_path
                        .clone()
                        .unwrap_or_else(|| PathBuf::from("(project)")),
                ),
            ));
        }
        let usr = self.user_layer.as_ref().and_then(|c| read_dotted(c, key));
        if let Some(v) = usr {
            return Some((v, LayerSource::User(self.user_path.clone())));
        }
        let dft = read_dotted(&defaults(), key);
        dft.map(|v| (v, LayerSource::Defaults))
    }
}

pub fn resolve() -> Result<ResolvedConfig> {
    let cwd = std::env::current_dir().context("getting current working directory")?;
    resolve_from(&cwd)
}

pub fn resolve_from(start: &std::path::Path) -> Result<ResolvedConfig> {
    let project = walk_project_root(start);
    let user = user_path()?;

    let project_layer = match &project {
        Some(p) => Some(load_layer(p)?),
        None => None,
    };
    let user_layer = if user.is_file() {
        Some(load_layer(&user)?)
    } else {
        None
    };

    let mut merged = defaults();
    if let Some(u) = &user_layer {
        merge_into(&mut merged, u);
    }
    if let Some(p) = &project_layer {
        merge_into(&mut merged, p);
    }

    Ok(ResolvedConfig {
        merged,
        project_path: project,
        user_path: user,
        project_layer,
        user_layer,
    })
}

fn load_layer(path: &std::path::Path) -> Result<Config> {
    let raw = std::fs::read_to_string(path)
        .with_context(|| format!("reading config layer {}", path.display()))?;
    toml::from_str(&raw).with_context(|| format!("parsing config layer {}", path.display()))
}

/// Merge `incoming` over `base` in place. Higher-priority layers
/// supply incoming; their values overwrite base's. `None` fields and
/// missing map entries are skipped (i.e. don't wipe lower-priority
/// values).
fn merge_into(base: &mut Config, incoming: &Config) {
    if let Some(p) = &incoming.project {
        let dst = base.project.get_or_insert_with(ProjectSection::default);
        merge_project(dst, p);
    }
    if incoming.default_network.is_some() {
        base.default_network.clone_from(&incoming.default_network);
    }
    for (key, val) in &incoming.networks {
        let dst = base.networks.entry(key.clone()).or_default();
        merge_network(dst, val);
    }
    if let Some(w) = &incoming.wallet {
        let dst = base.wallet.get_or_insert_with(WalletSection::default);
        merge_wallet(dst, w);
    }
    if let Some(d) = &incoming.dev {
        let dst = base.dev.get_or_insert_with(DevSection::default);
        merge_dev(dst, d);
    }
    for (key, val) in &incoming.accounts {
        let dst = base.accounts.entry(key.clone()).or_default();
        merge_account(dst, val);
    }
    for (key, val) in &incoming.contracts {
        let dst = base.contracts.entry(key.clone()).or_default();
        merge_contract(dst, val);
    }
    for (key, val) in &incoming.dependencies {
        base.dependencies.insert(key.clone(), val.clone());
    }
    if let Some(c) = &incoming.codegen {
        let dst = base.codegen.get_or_insert_with(CodegenSection::default);
        merge_codegen(dst, c);
    }
    if let Some(ps) = &incoming.private_state {
        let dst = base
            .private_state
            .get_or_insert_with(PrivateStateSection::default);
        merge_private_state(dst, ps);
    }
    if let Some(t) = &incoming.toolchain {
        let dst = base.toolchain.get_or_insert_with(ToolchainSection::default);
        if t.compactc.is_some() {
            dst.compactc.clone_from(&t.compactc);
        }
        if t.ir_source.is_some() {
            dst.ir_source.clone_from(&t.ir_source);
        }
    }
    if let Some(a) = &incoming.audit {
        let dst = base
            .audit
            .get_or_insert_with(crate::schema::AuditSection::default);
        for pat in &a.allow {
            if !dst.allow.contains(pat) {
                dst.allow.push(pat.clone());
            }
        }
        if a.fail_on.is_some() {
            dst.fail_on.clone_from(&a.fail_on);
        }
        if a.taint_args.is_some() {
            dst.taint_args = a.taint_args;
        }
    }
    for (key, val) in &incoming.scripts {
        base.scripts.insert(key.clone(), val.clone());
    }
    merge_test(&mut base.test, &incoming.test);
}

fn merge_test(dst: &mut crate::schema::TestSection, src: &crate::schema::TestSection) {
    if src.dir.is_some() {
        dst.dir.clone_from(&src.dir);
    }
    if src.output_dir.is_some() {
        dst.output_dir.clone_from(&src.output_dir);
    }
    if src.chain.is_some() {
        dst.chain.clone_from(&src.chain);
    }
    if src.workers.is_some() {
        dst.workers = src.workers;
    }
    if src.retries.is_some() {
        dst.retries = src.retries;
    }
    if src.timeout.is_some() {
        dst.timeout = src.timeout;
    }
    if src.coverage_min.is_some() {
        dst.coverage_min = src.coverage_min;
    }
    if src.privacy_audit.is_some() {
        dst.privacy_audit.clone_from(&src.privacy_audit);
    }
    for (key, val) in &src.extra {
        dst.extra.insert(key.clone(), val.clone());
    }
}

fn merge_project(dst: &mut ProjectSection, src: &ProjectSection) {
    if src.name.is_some() {
        dst.name.clone_from(&src.name);
    }
    if src.language.is_some() {
        dst.language.clone_from(&src.language);
    }
}

fn merge_network(dst: &mut NetworkSection, src: &NetworkSection) {
    if src.node_ws.is_some() {
        dst.node_ws.clone_from(&src.node_ws);
    }
    if src.indexer_http.is_some() {
        dst.indexer_http.clone_from(&src.indexer_http);
    }
    if src.proof_server_url.is_some() {
        dst.proof_server_url.clone_from(&src.proof_server_url);
    }
    if src.chain_kind.is_some() {
        dst.chain_kind.clone_from(&src.chain_kind);
    }
}

fn merge_wallet(dst: &mut WalletSection, src: &WalletSection) {
    if src.default_wallet.is_some() {
        dst.default_wallet.clone_from(&src.default_wallet);
    }
    if src.cache_unlock_in_keychain.is_some() {
        dst.cache_unlock_in_keychain
            .clone_from(&src.cache_unlock_in_keychain);
    }
    if src.default_unlock_ttl.is_some() {
        dst.default_unlock_ttl.clone_from(&src.default_unlock_ttl);
    }
}

fn merge_dev(dst: &mut DevSection, src: &DevSection) {
    if src.docker_socket.is_some() {
        dst.docker_socket.clone_from(&src.docker_socket);
    }
    if src.log_level.is_some() {
        dst.log_level.clone_from(&src.log_level);
    }
    if src.log_format.is_some() {
        dst.log_format.clone_from(&src.log_format);
    }
    for (k, v) in &src.harness {
        let entry = dst.harness.entry(k.clone()).or_default();
        merge_harness(entry, v);
    }
}

fn merge_harness(dst: &mut HarnessOverrideSection, src: &HarnessOverrideSection) {
    if src.container_name.is_some() {
        dst.container_name.clone_from(&src.container_name);
    }
    if src.image.is_some() {
        dst.image.clone_from(&src.image);
    }
    if src.tag.is_some() {
        dst.tag.clone_from(&src.tag);
    }
    if src.digest.is_some() {
        dst.digest.clone_from(&src.digest);
    }
}

fn merge_account(dst: &mut AccountSection, src: &AccountSection) {
    if src.mnemonic.is_some() {
        dst.mnemonic.clone_from(&src.mnemonic);
    }
    if src.mnemonic_env.is_some() {
        dst.mnemonic_env.clone_from(&src.mnemonic_env);
    }
    if src.wallet.is_some() {
        dst.wallet.clone_from(&src.wallet);
    }
}

fn merge_contract(dst: &mut ContractSection, src: &ContractSection) {
    if src.source.is_some() {
        dst.source.clone_from(&src.source);
    }
    if src.output_dir.is_some() {
        dst.output_dir.clone_from(&src.output_dir);
    }
    for (k, v) in &src.constructor_args {
        dst.constructor_args.insert(k.clone(), v.clone());
    }
    if !src.depends_on.is_empty() {
        dst.depends_on.clone_from(&src.depends_on);
    }
    if src.runtime_ir_sha256.is_some() {
        dst.runtime_ir_sha256.clone_from(&src.runtime_ir_sha256);
    }
    if src.env_var.is_some() {
        dst.env_var.clone_from(&src.env_var);
    }
    if src.incremental.is_some() {
        dst.incremental = src.incremental;
    }
}

fn merge_codegen(dst: &mut CodegenSection, src: &CodegenSection) {
    if src.commit.is_some() {
        dst.commit = src.commit;
    }
    if src.out_dir.is_some() {
        dst.out_dir.clone_from(&src.out_dir);
    }
    if !src.targets.is_empty() {
        dst.targets.clone_from(&src.targets);
    }
}

fn merge_private_state(dst: &mut PrivateStateSection, src: &PrivateStateSection) {
    if src.path.is_some() {
        dst.path.clone_from(&src.path);
    }
    if src.disabled.is_some() {
        dst.disabled = src.disabled;
    }
    if src.account_id.is_some() {
        dst.account_id.clone_from(&src.account_id);
    }
}

/// Read a dotted-path key out of a `Config`. Returns `None` for
/// missing intermediate sections or unknown keys. Stringifies leaf
/// values via `Display`/`format!` for uniform reporting.
fn read_dotted(cfg: &Config, key: &str) -> Option<String> {
    let parts: Vec<&str> = key.split('.').collect();
    match parts.as_slice() {
        ["project", "name"] => cfg.project.as_ref().and_then(|p| p.name.clone()),
        ["project", "language"] => cfg.project.as_ref().and_then(|p| p.language.clone()),

        ["networks", net, "node_ws"] => cfg.networks.get(*net).and_then(|n| n.node_ws.clone()),
        ["networks", net, "indexer_http"] => {
            cfg.networks.get(*net).and_then(|n| n.indexer_http.clone())
        }
        ["networks", net, "proof_server_url"] => cfg
            .networks
            .get(*net)
            .and_then(|n| n.proof_server_url.clone()),
        ["networks", net, "chain_kind"] => {
            cfg.networks.get(*net).and_then(|n| n.chain_kind.clone())
        }

        ["wallet", "default_wallet"] => cfg.wallet.as_ref().and_then(|w| w.default_wallet.clone()),
        ["wallet", "cache_unlock_in_keychain"] => cfg
            .wallet
            .as_ref()
            .and_then(|w| w.cache_unlock_in_keychain.map(|b| b.to_string())),
        ["wallet", "default_unlock_ttl"] => cfg
            .wallet
            .as_ref()
            .and_then(|w| w.default_unlock_ttl.clone()),

        ["default_network"] => cfg.default_network.clone(),
        ["dev", "docker_socket"] => cfg.dev.as_ref().and_then(|d| d.docker_socket.clone()),
        ["dev", "log_level"] => cfg.dev.as_ref().and_then(|d| d.log_level.clone()),
        ["dev", "log_format"] => cfg.dev.as_ref().and_then(|d| d.log_format.clone()),

        ["dev", "harness", svc, "image"] => cfg
            .dev
            .as_ref()
            .and_then(|d| d.harness.get(*svc).and_then(|h| h.image.clone())),
        ["dev", "harness", svc, "tag"] => cfg
            .dev
            .as_ref()
            .and_then(|d| d.harness.get(*svc).and_then(|h| h.tag.clone())),
        ["dev", "harness", svc, "digest"] => cfg
            .dev
            .as_ref()
            .and_then(|d| d.harness.get(*svc).and_then(|h| h.digest.clone())),
        ["dev", "harness", svc, "container_name"] => cfg
            .dev
            .as_ref()
            .and_then(|d| d.harness.get(*svc).and_then(|h| h.container_name.clone())),

        ["accounts", acct, "mnemonic"] => cfg.account(acct).and_then(|a| a.mnemonic.clone()),
        ["accounts", acct, "mnemonic_env"] => {
            cfg.account(acct).and_then(|a| a.mnemonic_env.clone())
        }
        ["accounts", acct, "wallet"] => cfg.account(acct).and_then(|a| a.wallet.clone()),

        ["contracts", name, "source"] => cfg.contracts.get(*name).and_then(|c| c.source.clone()),
        ["contracts", name, "output_dir"] => {
            cfg.contracts.get(*name).and_then(|c| c.output_dir.clone())
        }

        ["codegen", "commit"] => cfg
            .codegen
            .as_ref()
            .and_then(|c| c.commit.map(|b| b.to_string())),
        ["codegen", "out_dir"] => cfg.codegen.as_ref().and_then(|c| c.out_dir.clone()),

        ["private_state", "path"] => cfg.private_state.as_ref().and_then(|p| p.path.clone()),
        ["private_state", "disabled"] => cfg
            .private_state
            .as_ref()
            .and_then(|p| p.disabled.map(|b| b.to_string())),
        ["private_state", "account_id"] => cfg
            .private_state
            .as_ref()
            .and_then(|p| p.account_id.clone()),

        ["toolchain", "compactc"] => cfg.toolchain.as_ref().and_then(|t| t.compactc.clone()),
        ["toolchain", "ir_source"] => cfg.toolchain.as_ref().and_then(|t| t.ir_source.clone()),

        ["audit", "fail_on"] => cfg.audit.as_ref().and_then(|a| a.fail_on.clone()),
        ["audit", "taint_args"] => cfg
            .audit
            .as_ref()
            .and_then(|a| a.taint_args.map(|b| b.to_string())),

        ["test", "dir"] => cfg.test.dir.clone(),
        ["test", "output_dir"] => cfg.test.output_dir.clone(),
        ["test", "chain"] => cfg.test.effective_chain().map(str::to_owned),
        ["test", "coverage_min"] => cfg.test.coverage_min.map(|v| v.to_string()),
        ["test", "privacy_audit"] => cfg.test.privacy_audit.clone(),

        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    fn cfg_with_default_wallet(name: &str) -> Config {
        Config {
            project: None,
            default_network: None,
            networks: BTreeMap::new(),
            wallet: Some(WalletSection {
                default_wallet: Some(name.to_owned()),
                cache_unlock_in_keychain: None,
                default_unlock_ttl: None,
            }),
            dev: None,
            accounts: BTreeMap::new(),
            contracts: BTreeMap::new(),
            dependencies: BTreeMap::new(),
            codegen: None,
            private_state: None,
            toolchain: None,
            audit: None,
            scripts: BTreeMap::new(),
            test: crate::schema::TestSection::default(),
        }
    }

    #[test]
    fn merge_overrides_lower_priority_value() {
        let mut base = cfg_with_default_wallet("user-default");
        let project = cfg_with_default_wallet("project-override");
        merge_into(&mut base, &project);
        assert_eq!(
            base.wallet.unwrap().default_wallet.as_deref(),
            Some("project-override")
        );
    }

    #[test]
    fn merge_does_not_clobber_with_none() {
        let mut base = cfg_with_default_wallet("user-default");
        let empty = Config::default();
        merge_into(&mut base, &empty);
        assert_eq!(
            base.wallet.unwrap().default_wallet.as_deref(),
            Some("user-default")
        );
    }

    #[test]
    fn merge_unions_account_maps() {
        let base = Config {
            accounts: BTreeMap::from([(
                "alice".to_owned(),
                AccountSection {
                    mnemonic: Some("a".to_owned()),
                    ..Default::default()
                },
            )]),
            ..Config::default()
        };
        let incoming = Config {
            accounts: BTreeMap::from([(
                "bob".to_owned(),
                AccountSection {
                    mnemonic: Some("b".to_owned()),
                    ..Default::default()
                },
            )]),
            ..Config::default()
        };
        let mut merged = base;
        merge_into(&mut merged, &incoming);
        assert!(merged.accounts.contains_key("alice"));
        assert!(merged.accounts.contains_key("bob"));
    }

    #[test]
    fn read_dotted_handles_known_keys() {
        let cfg = cfg_with_default_wallet("dev");
        assert_eq!(
            read_dotted(&cfg, "wallet.default_wallet"),
            Some("dev".to_owned())
        );
        assert!(read_dotted(&cfg, "wallet.unknown").is_none());
        assert!(read_dotted(&cfg, "nope.key").is_none());
    }

    #[test]
    fn read_dotted_reads_top_level_default_network() {
        let cfg = Config {
            default_network: Some("localdev".to_owned()),
            ..Config::default()
        };
        assert_eq!(
            read_dotted(&cfg, "default_network"),
            Some("localdev".to_owned())
        );
    }

    #[test]
    fn lookup_walks_layers_in_priority_order() {
        let resolved = ResolvedConfig {
            merged: Config::default(),
            project_path: Some(PathBuf::from("/p/moonproof.toml")),
            user_path: PathBuf::from("/u/config.toml"),
            project_layer: Some(cfg_with_default_wallet("project")),
            user_layer: Some(cfg_with_default_wallet("user")),
        };
        let (val, src) = resolved.lookup("wallet.default_wallet").unwrap();
        assert_eq!(val, "project");
        assert!(matches!(src, LayerSource::Project(_)));

        let resolved = ResolvedConfig {
            project_layer: None,
            ..resolved
        };
        let (val, src) = resolved.lookup("wallet.default_wallet").unwrap();
        assert_eq!(val, "user");
        assert!(matches!(src, LayerSource::User(_)));

        let resolved = ResolvedConfig {
            user_layer: None,
            ..resolved
        };
        // Falls through to defaults; defaults() doesn't set
        // default_wallet, so this returns None.
        assert!(resolved.lookup("wallet.default_wallet").is_none());
    }

    #[test]
    fn defaults_layer_is_visible_via_lookup() {
        let resolved = ResolvedConfig {
            merged: defaults(),
            project_path: None,
            user_path: PathBuf::from("/u/config.toml"),
            project_layer: None,
            user_layer: None,
        };
        let (val, src) = resolved.lookup("dev.log_level").unwrap();
        assert_eq!(val, "info");
        assert!(matches!(src, LayerSource::Defaults));
    }

    #[test]
    fn merge_preserves_codegen_private_state_and_contract_fields() {
        let mut base = Config {
            codegen: Some(CodegenSection {
                commit: Some(true),
                out_dir: Some("src/old".to_owned()),
                targets: vec![],
            }),
            private_state: Some(PrivateStateSection {
                path: Some("old.redb".to_owned()),
                disabled: Some(false),
                account_id: Some("acct-1".to_owned()),
            }),
            ..Config::default()
        };
        let incoming = Config {
            codegen: Some(CodegenSection {
                commit: None,
                out_dir: Some("crates/owl-midnight/src/contracts".to_owned()),
                targets: vec![],
            }),
            private_state: Some(PrivateStateSection {
                path: None,
                disabled: Some(true),
                account_id: None,
            }),
            contracts: BTreeMap::from([(
                "registry".to_owned(),
                ContractSection {
                    source: Some("contracts/registry.compact".to_owned()),
                    depends_on: vec!["issuer".to_owned()],
                    runtime_ir_sha256: Some("deadbeef".to_owned()),
                    ..Default::default()
                },
            )]),
            ..Config::default()
        };
        merge_into(&mut base, &incoming);
        let codegen = base.codegen.as_ref().unwrap();
        assert_eq!(codegen.commit, Some(true));
        assert_eq!(
            codegen.out_dir.as_deref(),
            Some("crates/owl-midnight/src/contracts")
        );
        let ps = base.private_state.as_ref().unwrap();
        assert_eq!(ps.path.as_deref(), Some("old.redb"));
        assert_eq!(ps.disabled, Some(true));
        assert_eq!(ps.account_id.as_deref(), Some("acct-1"));
        let contract = base.contracts.get("registry").unwrap();
        assert_eq!(contract.depends_on, vec!["issuer"]);
        assert_eq!(contract.runtime_ir_sha256.as_deref(), Some("deadbeef"));
        assert_eq!(
            read_dotted(&base, "codegen.out_dir").as_deref(),
            Some("crates/owl-midnight/src/contracts")
        );
        assert_eq!(
            read_dotted(&base, "private_state.disabled").as_deref(),
            Some("true")
        );
    }
}
