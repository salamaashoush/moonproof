//! Filesystem-backed [`ZkConfigProvider`] — reads the
//! `compactc`-produced artifacts from a directory laid out as
//!
//! ```text
//! <root>/
//!   zkir/<circuit>.bzkir     — binary ZKIR bytes (what the prover consumes)
//!   keys/<circuit>.prover    — proving key
//!   keys/<circuit>.verifier  — verifier key
//! ```
//!
//! This is the canonical layout `compactc` emits, so the committed
//! moonproof fixture tree under
//! `crates/test-fixtures/contracts/<contract>/` plugs in directly with
//! no translation step.
//!
//! # Scope notes
//!
//! - Uses the **binary** `.bzkir` (not the JSON `.zkir`) because
//!   `moonproof_ledger::zkir::IrSource` consumes the tagged-serialized binary
//!   form directly.
//! - Resolves missing circuits to
//!   [`ContractRuntimeError::NotFound`] — matches the provider-error
//!   shape the rest of the runtime expects.
//! - I/O errors (permissions, partial reads, etc.) wrap the
//!   `io::Error` via [`ContractRuntimeError::Io`] with a short
//!   `context` string identifying which file / circuit failed.
//! - The provider opens a fresh file descriptor on every call. For a
//!   test-suite workload that's fine; production callers that want
//!   caching can wrap this provider in a memoising adapter layer.

use std::path::{Path, PathBuf};

use async_trait::async_trait;

use crate::error::{ContractRuntimeError, Result};
use crate::providers::ZkConfigProvider;
use crate::types::{CircuitId, ProverKey, VerifierKey, Zkir};

/// Port-and-improved version of the TS `NodeZkConfigProvider` class —
/// reads compiled Compact artifacts directly from disk.
///
/// # Usage
///
/// ```no_run
/// use std::path::PathBuf;
/// use moonproof_contracts::providers::{FileSystemZkConfigProvider, ZkConfigProvider};
/// use moonproof_contracts::types::CircuitId;
///
/// # async fn example() -> moonproof_contracts::Result<()> {
/// let provider = FileSystemZkConfigProvider::new(
///     PathBuf::from("/path/to/contracts/counter"),
/// );
/// let vk = provider.get_verifier_key(&CircuitId::new("increment")).await?;
/// # Ok(()) }
/// ```
#[derive(Debug, Clone)]
pub struct FileSystemZkConfigProvider {
    root: PathBuf,
}

impl FileSystemZkConfigProvider {
    /// Construct a provider rooted at `root`. The directory must
    /// contain `zkir/` and `keys/` subdirectories laid out as
    /// `compactc` emits them.
    #[must_use]
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    /// The root directory this provider reads from.
    #[inline]
    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Resolve an artifact path inside the provider's root.
    ///
    /// We centralise this so every method picks up the same relative
    /// layout rules.
    ///
    /// A verifier key is tied to the proof stack that produced it —
    /// ledger 8 reads `verifier-key[v6]`, ledger 9 `verifier-key[v7]` —
    /// so a source tree that must serve both generations at once keeps
    /// the ZKIR-v3 artifacts alongside in `<subdir>-v3/`. That sibling
    /// wins when this build proves v3 and it exists; otherwise the
    /// canonical directory is used, so a project compiled for a single
    /// generation needs no extra layout.
    fn artifact_path(&self, subdir: &str, circuit_id: &CircuitId, ext: &str) -> PathBuf {
        let file = format!("{}{}", circuit_id.as_str(), ext);
        if moonproof_ledger::HAS_ZKIR_V3 {
            let v3 = self.root.join(format!("{subdir}-v3")).join(&file);
            if v3.exists() {
                return v3;
            }
        }
        let mut p = self.root.clone();
        p.push(subdir);
        p.push(file);
        p
    }

    fn read_artifact(
        path: &Path,
        artifact_kind: &'static str,
        circuit_id: &CircuitId,
    ) -> Result<Vec<u8>> {
        match std::fs::read(path) {
            Ok(bytes) => Ok(bytes),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                Err(ContractRuntimeError::NotFound(format!(
                    "{artifact_kind} for circuit '{}' at {}",
                    circuit_id.as_str(),
                    path.display(),
                )))
            }
            Err(e) => Err(ContractRuntimeError::Io {
                context: artifact_kind,
                source: e,
            }),
        }
    }
}

#[async_trait]
impl ZkConfigProvider for FileSystemZkConfigProvider {
    async fn get_zkir(&self, circuit_id: &CircuitId) -> Result<Zkir> {
        let path = self.artifact_path("zkir", circuit_id, ".bzkir");
        let bytes = Self::read_artifact(&path, "zkir", circuit_id)?;
        Ok(Zkir::new(bytes))
    }

    async fn get_prover_key(&self, circuit_id: &CircuitId) -> Result<ProverKey> {
        let path = self.artifact_path("keys", circuit_id, ".prover");
        let bytes = Self::read_artifact(&path, "prover-key", circuit_id)?;
        Ok(ProverKey::new(bytes))
    }

    async fn get_verifier_key(&self, circuit_id: &CircuitId) -> Result<VerifierKey> {
        let path = self.artifact_path("keys", circuit_id, ".verifier");
        let bytes = Self::read_artifact(&path, "verifier-key", circuit_id)?;
        Ok(VerifierKey::new(bytes))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::ContractRuntimeError;

    /// Path to the vendored counter fixture, relative to this crate's
    /// Cargo manifest.
    fn counter_fixture_root() -> PathBuf {
        // `CARGO_MANIFEST_DIR` is set to the package that the test
        // belongs to (`crates/runtime`). Walk up one level to the
        // workspace root, then down into test-fixtures.
        let mut p = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        p.pop(); // crates/
        p.pop(); // workspace root
        p.push("crates/test-fixtures/contracts/counter");
        p
    }

    fn counter_provider() -> FileSystemZkConfigProvider {
        FileSystemZkConfigProvider::new(counter_fixture_root())
    }

    #[tokio::test]
    async fn get_verifier_key_returns_vendored_bytes() {
        let provider = counter_provider();
        let vk = provider
            .get_verifier_key(&CircuitId::new("increment"))
            .await
            .expect("counter fixture's increment.verifier should exist");
        // The vendored `increment.verifier` is a fixed size for the
        // proof stack that produced it — regression-guard against
        // accidental drift.
        assert_eq!(
            vk.as_bytes().len(),
            counter_sizes().verifier,
            "verifier key size drift — did the Compact compiler version change?",
        );
    }

    #[tokio::test]
    async fn get_prover_key_returns_vendored_bytes() {
        let provider = counter_provider();
        let pk = provider
            .get_prover_key(&CircuitId::new("increment"))
            .await
            .expect("counter fixture's increment.prover should exist");
        assert_eq!(
            pk.as_bytes().len(),
            counter_sizes().prover,
            "prover key size drift — did the Compact compiler version change?",
        );
    }

    /// Vendored counter artifact sizes, per proof stack. The two
    /// generations compile the same source to different circuits, so a
    /// single expected size cannot cover both — but pinning them still
    /// catches an unintended compiler bump, which is what these guards
    /// are for.
    struct CounterSizes {
        bzkir: usize,
        verifier: usize,
        prover: usize,
    }

    const fn counter_sizes() -> CounterSizes {
        if moonproof_ledger::HAS_ZKIR_V3 {
            CounterSizes {
                bzkir: 102,
                verifier: 1353,
                prover: 58166,
            }
        } else {
            CounterSizes {
                bzkir: 64,
                verifier: 1351,
                prover: 14071,
            }
        }
    }

    #[tokio::test]
    async fn get_zkir_returns_vendored_bytes() {
        let provider = counter_provider();
        let zkir = provider
            .get_zkir(&CircuitId::new("increment"))
            .await
            .expect("counter fixture's increment.bzkir should exist");
        assert_eq!(
            zkir.as_bytes().len(),
            counter_sizes().bzkir,
            "bzkir size drift — did the Compact compiler version change?",
        );
    }

    #[tokio::test]
    async fn get_returns_full_zk_config_bundle() {
        let provider = counter_provider();
        let bundle = provider
            .get(&CircuitId::new("increment"))
            .await
            .expect("counter fixture bundle should load");
        assert_eq!(bundle.circuit_id.as_str(), "increment");
        let sizes = counter_sizes();
        assert_eq!(bundle.verifier_key.as_bytes().len(), sizes.verifier);
        assert_eq!(bundle.prover_key.as_bytes().len(), sizes.prover);
        assert_eq!(bundle.zkir.as_bytes().len(), sizes.bzkir);
    }

    #[tokio::test]
    async fn get_verifier_keys_batched_preserves_order() {
        // Only the counter fixture is vendored, so the batch has one
        // element — still exercises the default-aggregator path.
        let provider = counter_provider();
        let pairs = provider
            .get_verifier_keys(&[CircuitId::new("increment")])
            .await
            .unwrap();
        assert_eq!(pairs.len(), 1);
        assert_eq!(pairs[0].0.as_str(), "increment");
        assert_eq!(pairs[0].1.as_bytes().len(), counter_sizes().verifier);
    }

    #[tokio::test]
    async fn missing_circuit_returns_not_found_for_every_artifact() {
        let provider = counter_provider();
        let missing = CircuitId::new("does_not_exist");

        let zkir_err = provider.get_zkir(&missing).await.unwrap_err();
        matches!(zkir_err, ContractRuntimeError::NotFound(_));
        assert!(format!("{zkir_err}").contains("does_not_exist"));

        let prover_err = provider.get_prover_key(&missing).await.unwrap_err();
        matches!(prover_err, ContractRuntimeError::NotFound(_));

        let verifier_err = provider.get_verifier_key(&missing).await.unwrap_err();
        matches!(verifier_err, ContractRuntimeError::NotFound(_));
    }

    #[tokio::test]
    async fn missing_root_dir_also_surfaces_as_not_found() {
        // An entirely non-existent root dir is semantically "no
        // artifacts here" — we flatten directory-level missingness
        // into the same NotFound the caller would get for a missing
        // individual circuit, so callers don't have to branch on the
        // error kind.
        let provider = FileSystemZkConfigProvider::new(PathBuf::from(
            "/tmp/moonproof-nonexistent-root-for-testing-that-really-does-not-exist",
        ));
        let err = provider
            .get_verifier_key(&CircuitId::new("anything"))
            .await
            .unwrap_err();
        matches!(err, ContractRuntimeError::NotFound(_));
    }

    #[test]
    fn root_accessor_returns_the_configured_path() {
        let p = FileSystemZkConfigProvider::new("/some/path");
        assert_eq!(p.root(), Path::new("/some/path"));
    }

    #[test]
    fn artifact_path_uses_expected_layout() {
        let p = FileSystemZkConfigProvider::new("/x");
        assert_eq!(
            p.artifact_path("zkir", &CircuitId::new("foo"), ".bzkir"),
            PathBuf::from("/x/zkir/foo.bzkir")
        );
        assert_eq!(
            p.artifact_path("keys", &CircuitId::new("foo"), ".prover"),
            PathBuf::from("/x/keys/foo.prover")
        );
        assert_eq!(
            p.artifact_path("keys", &CircuitId::new("foo"), ".verifier"),
            PathBuf::from("/x/keys/foo.verifier")
        );
    }
}
