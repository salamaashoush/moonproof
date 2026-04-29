//! Pin manifest loaded from `tools/upstream-pins.toml` (project root)
//! or — when running outside the repo — from a vendored copy
//! committed at `tools/upstream-pins.toml` next to the binary's
//! workspace manifest.

use std::collections::BTreeMap;

use anyhow::{Context, Result};
use serde::Deserialize;

#[derive(Debug, Clone, Deserialize)]
pub struct PinsFile {
    #[serde(default)]
    pub compactc: CompactcPins,
    #[serde(default, rename = "indexer-schema")]
    pub indexer_schema: BTreeMap<String, ArtefactPin>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct CompactcPins {
    #[serde(default)]
    pub versions: BTreeMap<String, ArtefactPin>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ArtefactPin {
    pub url: String,
    #[serde(default)]
    pub sha256: String,
    #[serde(default)]
    pub minisign: String,
}

impl ArtefactPin {
    pub fn has_signature(&self) -> bool {
        !self.minisign.trim().is_empty()
    }

    pub fn has_sha256(&self) -> bool {
        !self.sha256.trim().is_empty()
    }
}

/// Locate `tools/upstream-pins.toml` by walking up from the cli
/// crate's `CARGO_MANIFEST_DIR` at compile time. The file is
/// `include_str!`-ed so the binary stays self-contained when run
/// outside the workspace.
pub fn embedded_raw() -> &'static str {
    include_str!("../../../../tools/upstream-pins.toml")
}

pub fn load_embedded() -> Result<PinsFile> {
    parse(embedded_raw())
}

pub fn parse(raw: &str) -> Result<PinsFile> {
    toml::from_str::<PinsFile>(raw).context("parsing tools/upstream-pins.toml")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_pins_parse_round_trip() {
        let pins = load_embedded().expect("embedded pins must parse");
        assert!(pins.compactc.versions.contains_key("0.30.0"));
    }

    #[test]
    fn artefact_pin_signature_predicate_matches_field_state() {
        let signed = ArtefactPin {
            url: "https://example/x.tar.gz".to_owned(),
            sha256: "deadbeef".to_owned(),
            minisign: "RWQ...sig...".to_owned(),
        };
        assert!(signed.has_signature());
        assert!(signed.has_sha256());

        let unsigned = ArtefactPin {
            url: "https://example/y.tar.gz".to_owned(),
            sha256: String::new(),
            minisign: String::new(),
        };
        assert!(!unsigned.has_signature());
        assert!(!unsigned.has_sha256());
    }
}
