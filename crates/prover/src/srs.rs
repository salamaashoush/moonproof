//! SRS (Structured Reference String) management.
//!
//! Loads and caches the Filecoin BLS12-381 SRS parameters required for proof generation.

use std::collections::HashMap;
use std::fs::File;
use std::io::BufReader;
use std::path::{Path, PathBuf};

use midnight_curves::Bls12;
use midnight_proofs::poly::kzg::params::ParamsKZG;
use midnight_proofs::utils::SerdeFormat;
use parking_lot::RwLock;
use tracing::{debug, info, warn};

use crate::ProverError;

/// Manages SRS parameters, loading from disk and caching in memory.
pub struct SrsManager {
    srs_dir: PathBuf,
    cache: RwLock<HashMap<u32, ParamsKZG<Bls12>>>,
}

impl std::fmt::Debug for SrsManager {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SrsManager")
            .field("srs_dir", &self.srs_dir)
            .field("cached_k_values", &self.cache.read().keys().collect::<Vec<_>>())
            .finish()
    }
}

impl SrsManager {
    /// Creates a new SRS manager with the given directory for SRS files.
    pub fn new(srs_dir: impl Into<PathBuf>) -> Self {
        Self {
            srs_dir: srs_dir.into(),
            cache: RwLock::new(HashMap::new()),
        }
    }

    /// Creates a new SRS manager using the `SRS_DIR` env var, falling back to `./srs`.
    pub fn from_env() -> Self {
        let dir = std::env::var("SRS_DIR").unwrap_or_else(|_| "./srs".into());
        Self::new(dir)
    }

    /// Returns the SRS for the given k, loading from disk if necessary.
    /// Will downsize from a larger k if the exact file isn't available.
    pub fn get(&self, k: u32) -> Result<ParamsKZG<Bls12>, ProverError> {
        // Check cache first
        if let Some(params) = self.cache.read().get(&k) {
            return Ok(params.clone());
        }

        // Load from disk
        let params = self.load_srs(k)?;

        // Cache it
        self.cache.write().insert(k, params.clone());
        info!(k, "Cached SRS parameters");

        Ok(params)
    }

    /// Preloads SRS for the given k values.
    pub fn preload(&self, k_values: &[u32]) -> Result<(), ProverError> {
        for &k in k_values {
            self.get(k)?;
        }
        Ok(())
    }

    /// Checks if SRS for a given k is already cached.
    pub fn is_cached(&self, k: u32) -> bool {
        self.cache.read().contains_key(&k)
    }

    fn load_srs(&self, k: u32) -> Result<ParamsKZG<Bls12>, ProverError> {
        assert!(k <= 19, "SRS only available for k <= 19");

        let exact_path = self.srs_dir.join(format!("bls_filecoin_2p{k}"));

        if exact_path.exists() {
            debug!(k, path = %exact_path.display(), "Loading SRS from exact file");
            return Self::read_srs_file(&exact_path);
        }

        // Try to downsize from largest available
        let max_path = self.srs_dir.join("bls_filecoin_2p19");
        if max_path.exists() {
            debug!(k, "Downsizing SRS from k=19");
            let mut params = Self::read_srs_file(&max_path)?;
            params.downsize(k);

            // Cache the downsized version to disk
            if let Err(e) = self.write_srs_file(&exact_path, &params) {
                warn!(k, error = %e, "Failed to cache downsized SRS to disk");
            }

            return Ok(params);
        }

        Err(ProverError::SrsLoad(format!(
            "SRS file not found. Download it with:\n\
             curl -L -o {}/bls_filecoin_2p19 \
             https://midnight-s3-fileshare-dev-eu-west-1.s3.eu-west-1.amazonaws.com/bls_filecoin_2p19",
            self.srs_dir.display()
        )))
    }

    fn read_srs_file(path: &Path) -> Result<ParamsKZG<Bls12>, ProverError> {
        let file = File::open(path).map_err(|e| {
            ProverError::SrsLoad(format!("Failed to open {}: {e}", path.display()))
        })?;
        let mut reader = BufReader::new(file);
        ParamsKZG::read_custom(&mut reader, SerdeFormat::RawBytesUnchecked).map_err(|e| {
            ProverError::SrsLoad(format!("Failed to read SRS from {}: {e}", path.display()))
        })
    }

    fn write_srs_file(&self, path: &Path, params: &ParamsKZG<Bls12>) -> Result<(), ProverError> {
        let mut buf = Vec::new();
        params
            .write_custom(&mut buf, SerdeFormat::RawBytesUnchecked)
            .map_err(|e| ProverError::SrsLoad(format!("Failed to serialize SRS: {e}")))?;
        std::fs::write(path, &buf)
            .map_err(|e| ProverError::SrsLoad(format!("Failed to write SRS to {}: {e}", path.display())))
    }
}
