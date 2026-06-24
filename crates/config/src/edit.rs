//! Format-preserving in-place edits for `moonproof config set` /
//! `unset`. Wraps [`toml_edit::DocumentMut`] so user comments and
//! whitespace survive a round-trip.

use std::path::Path;

use anyhow::{Context, Result};
use toml_edit::{value, DocumentMut, Item, Table};

use crate::schema::Config;

/// Map accepted key spellings onto their canonical dotted path so
/// writes always land in the section the schema expects.
/// `default_network` is the one key users reach for without a section
/// prefix; its home is `[dev]`.
fn canonical_key(key: &str) -> &str {
    match key {
        "default_network" => "dev.default_network",
        other => other,
    }
}

/// Read a TOML document from `path`, returning a fresh empty
/// document if the file doesn't exist yet.
fn load(path: &Path) -> Result<DocumentMut> {
    if !path.exists() {
        return Ok(DocumentMut::new());
    }
    let raw =
        std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    let doc: DocumentMut = raw
        .parse()
        .with_context(|| format!("parsing TOML at {}", path.display()))?;
    Ok(doc)
}

/// Persist `doc` back to `path` via tempfile + atomic rename so a
/// crashed write never leaves the config half-written.
fn write_atomic(path: &Path, doc: &DocumentMut) -> Result<()> {
    let dir = path
        .parent()
        .ok_or_else(|| anyhow::anyhow!("path {} has no parent dir", path.display()))?;
    std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    let mut tmp = tempfile::NamedTempFile::new_in(dir)
        .with_context(|| format!("opening tempfile in {}", dir.display()))?;
    use std::io::Write;
    tmp.write_all(doc.to_string().as_bytes())?;
    tmp.flush()?;
    tmp.persist(path).map_err(|e| anyhow::anyhow!(e.error))?;
    Ok(())
}

/// Set `key` (a dotted path) to `string_value` inside the TOML file
/// at `path`, then write the file back. Existing structure +
/// surrounding comments are preserved. Intermediate tables are
/// created on demand. The updated document must parse against the
/// config schema; on failure the file is left untouched.
pub fn set(path: &Path, key: &str, string_value: &str) -> Result<()> {
    let key = canonical_key(key);
    let mut doc = load(path)?;
    let parts: Vec<&str> = key.split('.').collect();
    let (leaf, parents) = parts
        .split_last()
        .ok_or_else(|| anyhow::anyhow!("empty config key"))?;
    let table = ensure_table(&mut doc, parents)?;
    let parsed_value = parse_scalar(string_value);
    table[*leaf] = parsed_value;
    toml::from_str::<Config>(&doc.to_string()).with_context(|| {
        format!(
            "refusing to write {}: setting {key:?} = {string_value:?} produces a config \
             the schema rejects; the file was left unchanged",
            path.display()
        )
    })?;
    write_atomic(path, &doc)
}

/// Remove `key` from the TOML file at `path`, then write back. No-op
/// when the key isn't present.
pub fn unset(path: &Path, key: &str) -> Result<()> {
    if !path.exists() {
        return Ok(());
    }
    let key = canonical_key(key);
    let mut doc = load(path)?;
    let parts: Vec<&str> = key.split('.').collect();
    let (leaf, parents) = parts
        .split_last()
        .ok_or_else(|| anyhow::anyhow!("empty config key"))?;
    let table = match find_table(&mut doc, parents) {
        Some(t) => t,
        None => return Ok(()),
    };
    table.remove(leaf);
    write_atomic(path, &doc)
}

fn ensure_table<'a>(doc: &'a mut DocumentMut, parents: &[&str]) -> Result<&'a mut Table> {
    let mut current: &mut Item = doc.as_item_mut();
    for segment in parents {
        if !current.is_table_like() {
            anyhow::bail!(
                "config path traverses a non-table value at segment {segment:?}; \
                 unset the conflicting key before setting this one"
            );
        }
        let table = current
            .as_table_like_mut()
            .ok_or_else(|| anyhow::anyhow!("table-like coercion failed at {segment:?}"))?;
        if table.get(segment).is_none() {
            table.insert(segment, Item::Table(Table::new()));
        }
        current = table
            .get_mut(segment)
            .ok_or_else(|| anyhow::anyhow!("entry {segment:?} disappeared after insert"))?;
    }
    current.as_table_mut().ok_or_else(|| {
        anyhow::anyhow!(
            "expected the parent path to resolve to a table; got non-table value instead"
        )
    })
}

fn find_table<'a>(doc: &'a mut DocumentMut, parents: &[&str]) -> Option<&'a mut Table> {
    let mut current: &mut Item = doc.as_item_mut();
    for segment in parents {
        let table = current.as_table_like_mut()?;
        current = table.get_mut(segment)?;
    }
    current.as_table_mut()
}

/// Coerce a CLI string into the most-natural TOML value: `true`/`false`
/// → bool, integer-shaped string → integer, everything else → string.
fn parse_scalar(s: &str) -> Item {
    if s == "true" {
        return value(true);
    }
    if s == "false" {
        return value(false);
    }
    if let Ok(n) = s.parse::<i64>() {
        return value(n);
    }
    value(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn set_creates_intermediate_tables_when_missing() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("moonproof.toml");
        set(&path, "wallet.default_wallet", "dev").unwrap();
        let raw = std::fs::read_to_string(&path).unwrap();
        assert!(raw.contains("[wallet]"));
        assert!(raw.contains("default_wallet = \"dev\""));
    }

    #[test]
    fn set_preserves_existing_comments_around_keys() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("moonproof.toml");
        std::fs::write(
            &path,
            "# hand-written comment about networks\n\
             [networks.localdev]\n\
             # default node socket\n\
             node_ws = \"ws://127.0.0.1:9944\"\n",
        )
        .unwrap();
        set(&path, "wallet.default_wallet", "dev").unwrap();
        let raw = std::fs::read_to_string(&path).unwrap();
        assert!(raw.contains("# hand-written comment about networks"));
        assert!(raw.contains("# default node socket"));
        assert!(raw.contains("default_wallet = \"dev\""));
    }

    #[test]
    fn set_overwrites_existing_value() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("moonproof.toml");
        set(&path, "wallet.default_wallet", "dev").unwrap();
        set(&path, "wallet.default_wallet", "alice").unwrap();
        let raw = std::fs::read_to_string(&path).unwrap();
        assert!(raw.contains("default_wallet = \"alice\""));
        assert!(!raw.contains("\"dev\""));
    }

    #[test]
    fn set_parses_scalar_types() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("moonproof.toml");
        set(&path, "wallet.cache_unlock_in_keychain", "true").unwrap();
        set(&path, "dev.harness.indexer.tag", "4.3.0").unwrap();
        let raw = std::fs::read_to_string(&path).unwrap();
        assert!(raw.contains("cache_unlock_in_keychain = true"));
        assert!(raw.contains("tag = \"4.3.0\""));
    }

    #[test]
    fn set_bare_default_network_lands_in_dev_section() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("moonproof.toml");
        set(&path, "default_network", "localdev").unwrap();
        let raw = std::fs::read_to_string(&path).unwrap();
        assert!(raw.contains("[dev]"));
        let cfg: Config = toml::from_str(&raw).unwrap();
        assert_eq!(
            cfg.dev.unwrap().default_network.as_deref(),
            Some("localdev")
        );
    }

    #[test]
    fn set_default_network_round_trips_at_both_scopes() {
        let dir = tempfile::tempdir().unwrap();

        // Project scope: template-shaped moonproof.toml.
        let project = dir.path().join("moonproof.toml");
        std::fs::write(
            &project,
            "[project]\nname = \"demo\"\nlanguage = \"rust\"\n\n\
             [networks.localdev]\nnode_ws = \"ws://127.0.0.1:9944\"\n",
        )
        .unwrap();
        set(&project, "default_network", "localdev").unwrap();
        let cfg: Config =
            toml::from_str(&std::fs::read_to_string(&project).unwrap()).unwrap();
        assert_eq!(
            cfg.dev.unwrap().default_network.as_deref(),
            Some("localdev")
        );

        // User scope: ~/.config/moonproof/config.toml shape.
        let user = dir.path().join("config.toml");
        std::fs::write(&user, "[dev]\ndefault_network = \"preview\"\n").unwrap();
        set(&user, "dev.default_network", "undeployed").unwrap();
        let cfg: Config = toml::from_str(&std::fs::read_to_string(&user).unwrap()).unwrap();
        assert_eq!(
            cfg.dev.unwrap().default_network.as_deref(),
            Some("undeployed")
        );
    }

    #[test]
    fn set_rejecting_schema_violation_leaves_file_untouched() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("moonproof.toml");
        let original = "[wallet]\ndefault_wallet = \"dev\"\n";
        std::fs::write(&path, original).unwrap();
        assert!(set(&path, "wallet.no_such_field", "x").is_err());
        assert!(set(&path, "totally_bogus", "x").is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
    }

    #[test]
    fn set_rejecting_schema_violation_creates_no_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("moonproof.toml");
        assert!(set(&path, "totally_bogus", "x").is_err());
        assert!(!path.exists());
    }

    #[test]
    fn unset_accepts_bare_default_network_spelling() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("moonproof.toml");
        set(&path, "default_network", "localdev").unwrap();
        unset(&path, "default_network").unwrap();
        let raw = std::fs::read_to_string(&path).unwrap();
        assert!(!raw.contains("default_network"));
    }

    #[test]
    fn unset_removes_known_key() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("moonproof.toml");
        set(&path, "wallet.default_wallet", "dev").unwrap();
        unset(&path, "wallet.default_wallet").unwrap();
        let raw = std::fs::read_to_string(&path).unwrap();
        assert!(!raw.contains("default_wallet"));
    }

    #[test]
    fn unset_is_idempotent_on_missing_key() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("moonproof.toml");
        unset(&path, "wallet.default_wallet").unwrap();
        // No file created and no error.
        assert!(!path.exists());
    }

    #[test]
    fn set_writes_0600_on_unix() {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("moonproof.toml");
            set(&path, "wallet.default_wallet", "dev").unwrap();
            let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            // tempfile::NamedTempFile defaults to 0600 on Unix; the
            // persist preserves that.
            assert_eq!(mode, 0o600);
        }
    }
}
