//! Format-preserving in-place edits for `moonproof config set` /
//! `unset`. Wraps [`toml_edit::DocumentMut`] so user comments and
//! whitespace survive a round-trip.

use std::path::Path;

use anyhow::{Context, Result};
use toml_edit::{value, DocumentMut, Item, Table};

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
/// created on demand.
pub fn set(path: &Path, key: &str, string_value: &str) -> Result<()> {
    let mut doc = load(path)?;
    let parts: Vec<&str> = key.split('.').collect();
    let (leaf, parents) = parts
        .split_last()
        .ok_or_else(|| anyhow::anyhow!("empty config key"))?;
    let table = ensure_table(&mut doc, parents)?;
    let parsed_value = parse_scalar(string_value);
    table[*leaf] = parsed_value;
    write_atomic(path, &doc)
}

/// Remove `key` from the TOML file at `path`, then write back. No-op
/// when the key isn't present.
pub fn unset(path: &Path, key: &str) -> Result<()> {
    if !path.exists() {
        return Ok(());
    }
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
        set(&path, "wallet.default_keystore", "dev").unwrap();
        let raw = std::fs::read_to_string(&path).unwrap();
        assert!(raw.contains("[wallet]"));
        assert!(raw.contains("default_keystore = \"dev\""));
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
        set(&path, "wallet.default_keystore", "dev").unwrap();
        let raw = std::fs::read_to_string(&path).unwrap();
        assert!(raw.contains("# hand-written comment about networks"));
        assert!(raw.contains("# default node socket"));
        assert!(raw.contains("default_keystore = \"dev\""));
    }

    #[test]
    fn set_overwrites_existing_value() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("moonproof.toml");
        set(&path, "wallet.default_keystore", "dev").unwrap();
        set(&path, "wallet.default_keystore", "alice").unwrap();
        let raw = std::fs::read_to_string(&path).unwrap();
        assert!(raw.contains("default_keystore = \"alice\""));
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
    fn unset_removes_known_key() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("moonproof.toml");
        set(&path, "wallet.default_keystore", "dev").unwrap();
        unset(&path, "wallet.default_keystore").unwrap();
        let raw = std::fs::read_to_string(&path).unwrap();
        assert!(!raw.contains("default_keystore"));
    }

    #[test]
    fn unset_is_idempotent_on_missing_key() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("moonproof.toml");
        unset(&path, "wallet.default_keystore").unwrap();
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
            set(&path, "wallet.default_keystore", "dev").unwrap();
            let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            // tempfile::NamedTempFile defaults to 0600 on Unix; the
            // persist preserves that.
            assert_eq!(mode, 0o600);
        }
    }
}
