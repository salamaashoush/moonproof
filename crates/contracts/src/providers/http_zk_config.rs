//! HTTP-backed [`ZkConfigProvider`] — fetches `compactc`-produced ZK
//! artifacts by URL, caching each circuit's bytes in memory.
//!
//! Expected URL layout mirrors `FileSystemZkConfigProvider`:
//!
//! ```text
//! <base_url>/
//!   zkir/<circuit>.bzkir     — binary ZKIR bytes (falls back to `.zkir`)
//!   keys/<circuit>.prover    — proving key
//!   keys/<circuit>.verifier  — verifier key
//! ```
//!
//! Works identically on native hosts (via `reqwest` + rustls) and in
//! browsers (`wasm32-unknown-unknown`, via `reqwest` over `fetch`).

use std::collections::HashMap;
use std::sync::Arc;

use moonproof_macros::async_trait;
use parking_lot::RwLock;

use crate::error::{ContractRuntimeError, Result};
use crate::providers::ZkConfigProvider;
use crate::types::{CircuitId, ProverKey, VerifierKey, Zkir};

#[derive(Default)]
struct Cache {
    zkir: HashMap<String, Zkir>,
    prover: HashMap<String, ProverKey>,
    verifier: HashMap<String, VerifierKey>,
}

/// Fetches compiled Compact ZK artifacts over HTTP and caches them per
/// circuit in memory.
#[derive(Clone)]
pub struct HttpZkConfigProvider {
    base_url: Arc<String>,
    client: reqwest::Client,
    cache: Arc<RwLock<Cache>>,
}

impl std::fmt::Debug for HttpZkConfigProvider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HttpZkConfigProvider")
            .field("base_url", &self.base_url)
            .finish_non_exhaustive()
    }
}

fn build_http_client() -> reqwest::Client {
    #[cfg(not(target_arch = "wasm32"))]
    {
        reqwest::Client::builder()
            .tcp_nodelay(true)
            .pool_max_idle_per_host(8)
            .build()
            .unwrap_or_else(|_| reqwest::Client::new())
    }
    #[cfg(target_arch = "wasm32")]
    {
        reqwest::Client::new()
    }
}

impl HttpZkConfigProvider {
    /// Construct a provider rooted at `base_url` (trailing slash optional).
    #[must_use]
    pub fn new(base_url: impl Into<String>) -> Self {
        let trimmed = base_url.into().trim_end_matches('/').to_owned();
        Self {
            base_url: Arc::new(trimmed),
            client: build_http_client(),
            cache: Arc::new(RwLock::new(Cache::default())),
        }
    }

    /// Seed the verifier-key cache with keys already fetched (for example
    /// when a browser loaded an `Artifact`), avoiding redundant requests.
    #[must_use]
    pub fn with_preloaded_verifier_keys(self, keys: HashMap<String, VerifierKey>) -> Self {
        self.cache.write().verifier.extend(keys);
        self
    }

    /// The base URL this provider fetches artifacts from.
    #[must_use]
    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    async fn fetch_optional(&self, rel: &str) -> Result<Option<Vec<u8>>> {
        let url = format!("{}/{rel}", self.base_url);
        let resp =
            self.client
                .get(&url)
                .send()
                .await
                .map_err(|e| ContractRuntimeError::Provider {
                    provider: "zk_config",
                    message: format!("GET {url}: {e}"),
                })?;
        let status = resp.status();
        if status == reqwest::StatusCode::NOT_FOUND {
            return Ok(None);
        }
        if !status.is_success() {
            return Err(ContractRuntimeError::Provider {
                provider: "zk_config",
                message: format!("GET {url} returned {status}"),
            });
        }
        if resp
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|ct| ct.contains("text/html"))
        {
            return Ok(None);
        }
        let bytes = resp
            .bytes()
            .await
            .map_err(|e| ContractRuntimeError::Provider {
                provider: "zk_config",
                message: format!("reading {url}: {e}"),
            })?;
        Ok(Some(bytes.to_vec()))
    }

    async fn fetch_artifact(
        &self,
        subdir: &str,
        circuit_id: &CircuitId,
        exts: &[&str],
    ) -> Result<Vec<u8>> {
        let name = circuit_id.as_str();
        for ext in exts {
            if !moonproof_ledger::HAS_ZKIR_V3 {
                if let Some(bytes) = self
                    .fetch_optional(&format!("{subdir}-v2/{name}{ext}"))
                    .await?
                {
                    return Ok(bytes);
                }
            }
            if let Some(bytes) = self
                .fetch_optional(&format!("{subdir}/{name}{ext}"))
                .await?
            {
                return Ok(bytes);
            }
        }
        Err(ContractRuntimeError::NotFound(format!(
            "{}/{subdir}/{name}{}",
            self.base_url,
            exts.first().copied().unwrap_or("")
        )))
    }
}

#[async_trait]
impl ZkConfigProvider for HttpZkConfigProvider {
    async fn get_zkir(&self, circuit_id: &CircuitId) -> Result<Zkir> {
        if let Some(cached) = self.cache.read().zkir.get(circuit_id.as_str()).cloned() {
            return Ok(cached);
        }
        let bytes = self
            .fetch_artifact("zkir", circuit_id, &[".bzkir", ".zkir"])
            .await?;
        let zkir = Zkir::new(bytes);
        self.cache
            .write()
            .zkir
            .insert(circuit_id.as_str().to_owned(), zkir.clone());
        Ok(zkir)
    }

    async fn get_prover_key(&self, circuit_id: &CircuitId) -> Result<ProverKey> {
        if let Some(cached) = self.cache.read().prover.get(circuit_id.as_str()).cloned() {
            return Ok(cached);
        }
        let bytes = self
            .fetch_artifact("keys", circuit_id, &[".prover"])
            .await?;
        let pk = ProverKey::new(bytes);
        self.cache
            .write()
            .prover
            .insert(circuit_id.as_str().to_owned(), pk.clone());
        Ok(pk)
    }

    async fn get_verifier_key(&self, circuit_id: &CircuitId) -> Result<VerifierKey> {
        if let Some(cached) = self.cache.read().verifier.get(circuit_id.as_str()).cloned() {
            return Ok(cached);
        }
        let bytes = self
            .fetch_artifact("keys", circuit_id, &[".verifier"])
            .await?;
        let vk = VerifierKey::new(bytes);
        self.cache
            .write()
            .verifier
            .insert(circuit_id.as_str().to_owned(), vk.clone());
        Ok(vk)
    }
}
