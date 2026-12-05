//! Content-addressed manifest of the binary key material a contract
//! ships alongside its `contract.mpir`.
//!
//! Two paths into a [`ContentAddressedManifest`]:
//!
//! 1. **`load_or_compute`** — read `manifest.toml` if it exists in the
//!    contract directory, verify each declared digest against the
//!    actual file bytes; otherwise compute fresh digests by hashing
//!    `keys/<id>.{prover,verifier}` and `zkir/<id>.bzkir` for every
//!    provable circuit.
//! 2. **`compute_from_dir`** — always rehash on disk, ignoring any
//!    pre-existing `manifest.toml`.  Used by `moonproof build` to
//!    regenerate the manifest after a `compactc` run.
//!
//! The manifest is small, diffable, and committable; the codegen
//! emitter bakes the per-circuit digests as constants so the generated
//! Rust verifies the loaded VK bytes before submitting any tx.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::error::{CodegenError, Result};

/// Per-circuit manifest entry.  Paths are stored relative to the
/// contract directory (the dir containing `manifest.toml` /
/// `contract.mpir`) so the manifest is portable across machines.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ManifestEntry {
    pub path: PathBuf,
    /// Lowercase hex sha256 of the file at `path`.
    pub sha256: String,
}

/// The full manifest — `[verifier_keys] / [prover_keys] / [zkir]`
/// tables, each keyed by circuit name.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ContentAddressedManifest {
    /// Directory the manifest was loaded from.  Not serialized — set
    /// at load time so callers can re-resolve relative paths without
    /// caring whether the manifest came off disk or was computed.
    #[serde(skip)]
    pub root: PathBuf,
    pub verifier_keys: BTreeMap<String, ManifestEntry>,
    pub prover_keys: BTreeMap<String, ManifestEntry>,
    pub zkir: BTreeMap<String, ManifestEntry>,
}

impl ContentAddressedManifest {
    /// Load `manifest.toml` from `root` if present (verifying each
    /// declared digest against on-disk bytes), or compute the manifest
    /// from the directory layout if absent.
    ///
    /// `provable_circuits` is the IR's `register-operations` list —
    /// the per-circuit names whose proving + verifier keys must exist
    /// for the contract to deploy.
    pub fn load_or_compute(root: &Path, provable_circuits: &[String]) -> Result<Self> {
        let manifest_path = root.join("manifest.toml");
        if manifest_path.exists() {
            Self::load_and_verify(&manifest_path, root)
        } else {
            Self::compute_from_dir(root, provable_circuits)
        }
    }

    /// Read and parse a `manifest.toml`, verifying every declared
    /// digest against the actual file contents.
    pub fn load_and_verify(path: &Path, root: &Path) -> Result<Self> {
        let bytes = std::fs::read(path).map_err(|source| CodegenError::Io {
            path: path.to_path_buf(),
            source,
        })?;
        let s = std::str::from_utf8(&bytes).map_err(|e| CodegenError::Io {
            path: path.to_path_buf(),
            source: std::io::Error::new(std::io::ErrorKind::InvalidData, e),
        })?;
        let mut m: ContentAddressedManifest =
            toml::from_str(s).map_err(|source| CodegenError::Manifest {
                path: path.to_path_buf(),
                source,
            })?;
        m.root = root.to_path_buf();
        m.verify_all()?;
        Ok(m)
    }

    /// Recompute every digest by hashing the on-disk files referenced
    /// in the manifest.  Returns an error on the first mismatch.
    pub fn verify_all(&self) -> Result<()> {
        for (circuit, e) in &self.verifier_keys {
            verify_one(&self.root, circuit, "verifier", e)?;
        }
        for (circuit, e) in &self.prover_keys {
            verify_one(&self.root, circuit, "prover", e)?;
        }
        for (circuit, e) in &self.zkir {
            verify_one(&self.root, circuit, "zkir", e)?;
        }
        Ok(())
    }

    /// Compute a manifest by hashing the on-disk files at the
    /// canonical layout: `keys/<id>.{prover,verifier}` and
    /// `zkir/<id>.bzkir`.  Hard-errors if any expected file is
    /// missing for a circuit in `provable_circuits`, except for a build
    /// without proving keys (`--skip-zk`): when `zkir/` exists and `keys/`
    /// holds no key at all, no circuit has keys to record.
    pub fn compute_from_dir(root: &Path, provable_circuits: &[String]) -> Result<Self> {
        let mut m = ContentAddressedManifest {
            root: root.to_path_buf(),
            ..Default::default()
        };
        let keyless = std::fs::read_dir(root.join("keys")).map_or(true, |mut entries| {
            !entries.any(|e| {
                e.is_ok_and(|e| {
                    e.path()
                        .extension()
                        .is_some_and(|x| x == "prover" || x == "verifier")
                })
            })
        });
        if keyless && root.join("zkir").is_dir() {
            return Ok(m);
        }
        for circuit in provable_circuits {
            let prover = relative(root, "keys", &format!("{circuit}.prover"));
            let verifier = relative(root, "keys", &format!("{circuit}.verifier"));
            let bzkir = relative(root, "zkir", &format!("{circuit}.bzkir"));

            let prover_abs = root.join(&prover);
            let verifier_abs = root.join(&verifier);
            let bzkir_abs = root.join(&bzkir);

            for abs in [&prover_abs, &verifier_abs, &bzkir_abs] {
                if !abs.exists() {
                    return Err(CodegenError::ManifestMissingCircuit {
                        circuit: circuit.clone(),
                        expected: &["prover", "verifier", "bzkir"],
                    });
                }
            }

            m.prover_keys.insert(
                circuit.clone(),
                ManifestEntry {
                    path: prover,
                    sha256: hash_file(&prover_abs)?,
                },
            );
            m.verifier_keys.insert(
                circuit.clone(),
                ManifestEntry {
                    path: verifier,
                    sha256: hash_file(&verifier_abs)?,
                },
            );
            m.zkir.insert(
                circuit.clone(),
                ManifestEntry {
                    path: bzkir,
                    sha256: hash_file(&bzkir_abs)?,
                },
            );
        }
        Ok(m)
    }

    /// The manifest of verifier keys held in memory, keyed by circuit;
    /// a contract fetched by a browser carries no prover keys or ZKIR
    /// until it proves.
    pub fn from_verifier_keys<'a>(keys: impl IntoIterator<Item = (&'a str, &'a [u8])>) -> Self {
        let verifier_keys = keys
            .into_iter()
            .map(|(circuit, bytes)| {
                (
                    circuit.to_owned(),
                    ManifestEntry {
                        path: relative(Path::new(""), "keys", &format!("{circuit}.verifier")),
                        sha256: hex::encode(Sha256::digest(bytes)),
                    },
                )
            })
            .collect();
        ContentAddressedManifest {
            verifier_keys,
            ..Default::default()
        }
    }

    /// Render the manifest as TOML.  Path separators are unified to
    /// forward slash so the file is portable across platforms.
    pub fn to_toml_string(&self) -> Result<String> {
        let normalised = ContentAddressedManifest {
            root: PathBuf::new(),
            verifier_keys: normalise_paths(&self.verifier_keys),
            prover_keys: normalise_paths(&self.prover_keys),
            zkir: normalise_paths(&self.zkir),
        };
        Ok(toml::to_string_pretty(&normalised).expect("manifest serialises"))
    }

    /// Iterate every `(kind, circuit, entry)` triple for tooling that
    /// renders the whole manifest as a flat list.
    pub fn iter_all(&self) -> impl Iterator<Item = (&'static str, &str, &ManifestEntry)> + '_ {
        let verifier = self
            .verifier_keys
            .iter()
            .map(|(c, e)| ("verifier", c.as_str(), e));
        let prover = self
            .prover_keys
            .iter()
            .map(|(c, e)| ("prover", c.as_str(), e));
        let zkir = self.zkir.iter().map(|(c, e)| ("zkir", c.as_str(), e));
        verifier.chain(prover).chain(zkir)
    }

    /// All circuit names referenced anywhere in the manifest.
    #[must_use]
    pub fn circuits(&self) -> Vec<&str> {
        let mut s: Vec<&str> = self
            .verifier_keys
            .keys()
            .chain(self.prover_keys.keys())
            .chain(self.zkir.keys())
            .map(String::as_str)
            .collect();
        s.sort_unstable();
        s.dedup();
        s
    }
}

fn relative(_root: &Path, dir: &str, file: &str) -> PathBuf {
    PathBuf::from(dir).join(file)
}

fn hash_file(path: &Path) -> Result<String> {
    let bytes = std::fs::read(path).map_err(|source| CodegenError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    let mut hasher = Sha256::new();
    hasher.update(&bytes);
    Ok(hex::encode(hasher.finalize()))
}

fn verify_one(root: &Path, circuit: &str, kind: &'static str, e: &ManifestEntry) -> Result<()> {
    let abs = root.join(&e.path);
    let computed = hash_file(&abs)?;
    if !computed.eq_ignore_ascii_case(&e.sha256) {
        return Err(CodegenError::ManifestDigestMismatch(Box::new(
            crate::error::ManifestDigestMismatchInfo {
                circuit: circuit.to_owned(),
                kind,
                declared: e.sha256.clone(),
                computed,
                path: abs,
            },
        )));
    }
    Ok(())
}

fn normalise_paths(m: &BTreeMap<String, ManifestEntry>) -> BTreeMap<String, ManifestEntry> {
    m.iter()
        .map(|(k, v)| {
            (
                k.clone(),
                ManifestEntry {
                    path: PathBuf::from(v.path.to_string_lossy().replace('\\', "/")),
                    sha256: v.sha256.clone(),
                },
            )
        })
        .collect()
}

/// Index a manifest's entries into a form keyed by circuit name —
/// the shape downstream emitters consume.  Each `(circuit, kind)`
/// triple from the manifest collapses into one [`CircuitManifest`]
/// row keyed by circuit name.
#[must_use]
pub fn index_by_circuit(m: &ContentAddressedManifest) -> IndexMap<String, CircuitManifest> {
    let mut out: IndexMap<String, CircuitManifest> = IndexMap::new();
    for (circuit, e) in &m.verifier_keys {
        out.entry(circuit.clone()).or_default().verifier = Some(e.clone());
    }
    for (circuit, e) in &m.prover_keys {
        out.entry(circuit.clone()).or_default().prover = Some(e.clone());
    }
    for (circuit, e) in &m.zkir {
        out.entry(circuit.clone()).or_default().zkir = Some(e.clone());
    }
    out
}

/// Per-circuit manifest view: each circuit's three artifacts in one
/// struct.  All three are `Option` because the manifest may be
/// partial (e.g. for cross-contract refs the codegen only needs the
/// verifier digest, not the prover key).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CircuitManifest {
    pub verifier: Option<ManifestEntry>,
    pub prover: Option<ManifestEntry>,
    pub zkir: Option<ManifestEntry>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use tempfile::TempDir;

    fn write_file(root: &Path, rel: &str, bytes: &[u8]) -> PathBuf {
        let abs = root.join(rel);
        std::fs::create_dir_all(abs.parent().unwrap()).unwrap();
        let mut f = std::fs::File::create(&abs).unwrap();
        f.write_all(bytes).unwrap();
        abs
    }

    #[test]
    fn compute_from_dir_hashes_keys_and_zkir() {
        let dir = TempDir::new().unwrap();
        let root = dir.path();
        write_file(root, "keys/increment.prover", b"prover-bytes");
        write_file(root, "keys/increment.verifier", b"verifier-bytes");
        write_file(root, "zkir/increment.bzkir", b"bzkir-bytes");

        let m = ContentAddressedManifest::compute_from_dir(root, &["increment".into()]).unwrap();
        assert_eq!(m.prover_keys.len(), 1);
        assert_eq!(m.verifier_keys.len(), 1);
        assert_eq!(m.zkir.len(), 1);
        assert_eq!(
            m.verifier_keys["increment"].sha256.len(),
            64,
            "sha256 hex is 64 chars"
        );
    }

    #[test]
    fn load_and_verify_catches_tamper() {
        let dir = TempDir::new().unwrap();
        let root = dir.path();
        write_file(root, "keys/increment.prover", b"prover-bytes");
        write_file(root, "keys/increment.verifier", b"verifier-bytes");
        write_file(root, "zkir/increment.bzkir", b"bzkir-bytes");

        let mut m =
            ContentAddressedManifest::compute_from_dir(root, &["increment".into()]).unwrap();
        // Tamper with the recorded sha256.
        m.verifier_keys.get_mut("increment").unwrap().sha256 = "0".repeat(64);
        let toml_text = m.to_toml_string().unwrap();
        let manifest_path = root.join("manifest.toml");
        std::fs::write(&manifest_path, toml_text).unwrap();
        let err = ContentAddressedManifest::load_and_verify(&manifest_path, root).unwrap_err();
        assert!(
            matches!(err, CodegenError::ManifestDigestMismatch { .. }),
            "expected digest-mismatch error, got {err:?}"
        );
    }

    #[test]
    fn a_build_without_keys_leaves_its_circuits_out() {
        let dir = TempDir::new().unwrap();
        write_file(dir.path(), "zkir/increment.zkir", b"{}");
        let m =
            ContentAddressedManifest::compute_from_dir(dir.path(), &["increment".into()]).unwrap();
        assert!(m.verifier_keys.is_empty() && m.prover_keys.is_empty() && m.zkir.is_empty());
    }

    #[test]
    fn a_partial_key_set_is_still_an_error() {
        let dir = TempDir::new().unwrap();
        write_file(dir.path(), "zkir/increment.bzkir", b"z");
        write_file(dir.path(), "keys/increment.verifier", b"v");
        let err = ContentAddressedManifest::compute_from_dir(dir.path(), &["increment".into()])
            .unwrap_err();
        assert!(matches!(err, CodegenError::ManifestMissingCircuit { .. }));
    }

    #[test]
    fn missing_artifact_is_a_typed_error() {
        let dir = TempDir::new().unwrap();
        let err = ContentAddressedManifest::compute_from_dir(dir.path(), &["incrementBy".into()])
            .unwrap_err();
        assert!(matches!(err, CodegenError::ManifestMissingCircuit { .. }));
    }

    #[test]
    fn round_trip_through_toml_preserves_entries() {
        let dir = TempDir::new().unwrap();
        let root = dir.path();
        write_file(root, "keys/increment.prover", b"a");
        write_file(root, "keys/increment.verifier", b"b");
        write_file(root, "zkir/increment.bzkir", b"c");
        let m = ContentAddressedManifest::compute_from_dir(root, &["increment".into()]).unwrap();
        let s = m.to_toml_string().unwrap();
        let p = root.join("manifest.toml");
        std::fs::write(&p, &s).unwrap();
        let reloaded = ContentAddressedManifest::load_and_verify(&p, root).unwrap();
        assert_eq!(reloaded.verifier_keys, m.verifier_keys);
        assert_eq!(reloaded.prover_keys, m.prover_keys);
        assert_eq!(reloaded.zkir, m.zkir);
    }
}
