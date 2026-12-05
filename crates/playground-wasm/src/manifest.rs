//! The project's `moonproof.toml` as the playground's audit reads it and
//! its "allow this disclosure" writes it: the `[audit] allow` list, edited
//! in place so the rest of the file keeps its layout and comments.

use toml_edit::{Array, DocumentMut, Item, Table, Value};

fn parse(manifest: &str) -> Result<DocumentMut, String> {
    manifest
        .parse::<DocumentMut>()
        .map_err(|e| format!("moonproof.toml does not parse: {e}"))
}

/// The `[audit] allow` entries, in the order written.
pub fn audit_allow(manifest: &str) -> Result<Vec<String>, String> {
    let doc = parse(manifest)?;
    let Some(audit) = doc.get("audit") else {
        return Ok(Vec::new());
    };
    let audit = audit
        .as_table_like()
        .ok_or("`audit` in moonproof.toml is not a table")?;
    let Some(allow) = audit.get("allow") else {
        return Ok(Vec::new());
    };
    let allow = allow
        .as_array()
        .ok_or("`audit.allow` in moonproof.toml is not an array")?;
    allow
        .iter()
        .map(|entry| {
            entry
                .as_str()
                .map(str::to_owned)
                .ok_or_else(|| format!("`audit.allow` holds {entry}, which is not a string"))
        })
        .collect()
}

/// One entry per line, as a person writes a list that grows.
fn one_per_line(array: &mut Array) {
    for entry in array.iter_mut() {
        entry.decor_mut().set_prefix("\n  ");
        entry.decor_mut().set_suffix("");
    }
    array.set_trailing_comma(true);
    array.set_trailing("\n");
}

fn allow_list(doc: &mut DocumentMut) -> Result<&mut Array, String> {
    let audit = doc
        .entry("audit")
        .or_insert(Item::Table(Table::new()))
        .as_table_like_mut()
        .ok_or("`audit` in moonproof.toml is not a table")?;
    if audit.get("allow").is_none() {
        audit.insert("allow", Item::Value(Value::Array(Array::new())));
    }
    audit
        .get_mut("allow")
        .and_then(Item::as_array_mut)
        .ok_or_else(|| "`audit.allow` in moonproof.toml is not an array".to_owned())
}

/// The manifest with `key` in `[audit] allow`; an empty manifest gets the table.
pub fn allow(manifest: &str, key: &str) -> Result<String, String> {
    let mut doc = parse(manifest)?;
    let list = allow_list(&mut doc)?;
    if !list.iter().any(|entry| entry.as_str() == Some(key)) {
        list.push(key);
        one_per_line(list);
    }
    Ok(doc.to_string())
}

/// The manifest without `key` in `[audit] allow`.
pub fn disallow(manifest: &str, key: &str) -> Result<String, String> {
    let mut doc = parse(manifest)?;
    if doc.get("audit").and_then(|a| a.get("allow")).is_none() {
        return Ok(doc.to_string());
    }
    let list = allow_list(&mut doc)?;
    list.retain(|entry| entry.as_str() != Some(key));
    one_per_line(list);
    Ok(doc.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: &str = "MP001::registry.incrementBy::witness:localCount";

    #[test]
    fn reads_the_allow_list() {
        let manifest = "[project]\nname = \"lab\"\n\n[audit]\nallow = [\"a\", \"b\"]\n";
        assert_eq!(audit_allow(manifest).unwrap(), ["a", "b"]);
        assert_eq!(
            audit_allow(
                "[project]
name = \"lab\"
"
            )
            .unwrap(),
            [] as [String; 0]
        );
        assert_eq!(audit_allow("").unwrap(), [] as [String; 0]);
    }

    #[test]
    fn refuses_an_allow_list_it_cannot_read() {
        assert!(audit_allow("[audit]\nallow = \"a\"\n").is_err());
        assert!(audit_allow("[audit]\nallow = [1]\n").is_err());
        assert!(audit_allow("[audit\n").is_err());
    }

    #[test]
    fn adds_a_key_keeping_the_rest_of_the_file() {
        let manifest = "# the lab\n[project]\nname = \"lab\" # its name\n";
        let written = allow(manifest, KEY).unwrap();
        assert!(written.starts_with("# the lab\n[project]\nname = \"lab\" # its name\n"));
        assert!(written.contains(&format!("[audit]\nallow = [\n  \"{KEY}\",\n]\n")));
        assert_eq!(audit_allow(&written).unwrap(), [KEY]);
    }

    #[test]
    fn adds_to_an_existing_list_once() {
        let manifest = "[audit]\nfail_on = \"high\"\nallow = [\"other\"]\n";
        let written = allow(&allow(manifest, KEY).unwrap(), KEY).unwrap();
        assert_eq!(audit_allow(&written).unwrap(), ["other", KEY]);
        assert!(written.contains("fail_on = \"high\""));
    }

    #[test]
    fn writes_an_empty_manifest() {
        let written = allow("", KEY).unwrap();
        assert_eq!(audit_allow(&written).unwrap(), [KEY]);
    }

    #[test]
    fn removes_a_key() {
        let written = allow(&allow("", "other").unwrap(), KEY).unwrap();
        let removed = disallow(&written, KEY).unwrap();
        assert_eq!(audit_allow(&removed).unwrap(), ["other"]);
        assert_eq!(disallow("[project]\n", KEY).unwrap(), "[project]\n");
    }
}
