use anyhow::{anyhow, Result};
use lru::LruCache;
use midnight_base_crypto::data_provider::{FetchMode, MidnightDataProvider, OutputMode};
use midnight_base_crypto::signatures::Signature;
use midnight_ledger::dust::DustResolver;
use midnight_ledger::prove::Resolver;
use midnight_ledger::structure::{
    ProofPreimageMarker, ProofPreimageVersioned, ProofVersioned, Transaction,
};
use midnight_serialize::{tagged_deserialize, tagged_serialize};
use midnight_storage::db::InMemoryDB;
use midnight_transient_crypto::commitment::PedersenRandomness;
use midnight_transient_crypto::curve::Fr;
use midnight_transient_crypto::proofs::{KeyLocation, ProvingKeyMaterial, Resolver as ResolverT, WrappedIr};
use midnight_zswap::prove::ZswapResolver;
use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use std::num::NonZeroUsize;
use std::sync::Arc;
use std::time::Instant;
use zkir::{IrSource as ZkirV2, LocalProvingProvider};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProofRequest {
    pub transaction: Vec<u8>,
    pub network_id: String,
    pub platform_hints: PlatformHints,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProofResponse {
    pub transaction: Vec<u8>,
    pub metrics: ProvingMetrics,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlatformHints {
    pub low_memory: bool,
    pub background_mode: bool,
    pub max_parallel: Option<usize>,
}

impl Default for PlatformHints {
    fn default() -> Self {
        Self {
            low_memory: false,
            background_mode: false,
            max_parallel: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProvingMetrics {
    pub duration_ms: u64,
    pub peak_memory_kb: u64,
    pub proofs_generated: usize,
}

#[derive(Clone)]
pub enum PlatformConfig {
    Desktop {
        max_threads: usize,
        cache_size_mb: usize,
    },
    Mobile {
        low_memory_mode: bool,
        background_proving: bool,
    },
    Web {
        use_workers: bool,
        chunk_size: usize,
    },
    Server {
        parallel_proofs: usize,
        key_preload: bool,
    },
}

pub struct ProofEngine {
    key_cache: Arc<RwLock<LruCache<String, Arc<ProvingKeyMaterial>>>>,
    platform_config: PlatformConfig,
    zswap_resolver: ZswapResolver,
}

impl ProofEngine {
    pub fn new(platform_config: PlatformConfig) -> Result<Self> {
        let cache_size = match &platform_config {
            PlatformConfig::Desktop { cache_size_mb, .. } => *cache_size_mb,
            PlatformConfig::Mobile { .. } => 50,
            PlatformConfig::Web { .. } => 100,
            PlatformConfig::Server { .. } => 500,
        };

        let cache_entries = NonZeroUsize::new((cache_size * 1024 * 1024) / (10 * 1024 * 1024))
            .unwrap_or(NonZeroUsize::new(5).unwrap());

        // Initialize ZSwap resolver with data provider
        let zswap_resolver = ZswapResolver(
            MidnightDataProvider::new(
                FetchMode::OnDemand,
                OutputMode::Log,
                midnight_zswap::ZSWAP_EXPECTED_FILES.to_vec(),
            )?,
        );

        Ok(Self {
            key_cache: Arc::new(RwLock::new(LruCache::new(cache_entries))),
            platform_config,
            zswap_resolver,
        })
    }

    pub async fn prove_transaction(&self, request: ProofRequest) -> Result<ProofResponse> {
        let start = Instant::now();

        // Deserialize the transaction
        let tx: Transaction<Signature, ProofPreimageMarker, PedersenRandomness, InMemoryDB> =
            tagged_deserialize(&mut &request.transaction[..])
                .map_err(|e| anyhow!("Failed to deserialize transaction: {}", e))?;

        // Create resolver with custom key provider
        let zswap_resolver_for_closure = self.zswap_resolver.clone();
        let resolver = Resolver::new(
            self.zswap_resolver.clone(),
            DustResolver(
                MidnightDataProvider::new(
                    FetchMode::OnDemand,
                    OutputMode::Log,
                    midnight_ledger::dust::DUST_EXPECTED_FILES.to_owned(),
                )?,
            ),
            Box::new({
                let cache = self.key_cache.clone();
                move |loc: KeyLocation| {
                    let cache = cache.clone();
                    let zswap_resolver = zswap_resolver_for_closure.clone();
                    Box::pin(async move {
                        // Check cache first
                        if let Some(key) = cache.read().peek(&loc.0.to_string()) {
                            return Ok(Some(key.as_ref().clone()));
                        }

                        // Fetch from resolver
                        let key = zswap_resolver.resolve_key(loc.clone()).await?;
                        if let Some(ref key_data) = key {
                            cache.write().put(loc.0.to_string(), Arc::new(key_data.clone()));
                        }
                        Ok(key)
                    })
                }
            }),
        );

        // Create proving provider
        let provider = LocalProvingProvider {
            rng: rand::rngs::OsRng,
            params: &resolver,
            resolver: &resolver,
        };

        // Prove the transaction with the cost model
        let proven_tx = tx
            .prove(
                provider,
                &midnight_ledger::structure::INITIAL_TRANSACTION_COST_MODEL.runtime_cost_model,
            )
            .await
            .map_err(|e| anyhow!("Failed to prove transaction: {}", e))?;

        // Serialize the proven transaction
        let mut proven_bytes = Vec::new();
        tagged_serialize(&proven_tx, &mut proven_bytes)
            .map_err(|e| anyhow!("Failed to serialize proven transaction: {}", e))?;

        // Count the number of proofs generated based on transaction type
        // Note: We can't easily count the exact number without iterating the storage maps
        // For now, we'll estimate based on transaction structure
        let proofs_generated = match &proven_tx {
            midnight_ledger::structure::Transaction::Standard(_std_tx) => {
                // Just estimate: 1 for guaranteed, some for fallible and intents
                // In a real implementation, you'd iterate or track during construction
                3 // Placeholder estimate
            }
            midnight_ledger::structure::Transaction::ClaimRewards(_) => 1,
        };

        let metrics = ProvingMetrics {
            duration_ms: start.elapsed().as_millis() as u64,
            peak_memory_kb: self.estimate_memory_usage() / 1024,
            proofs_generated,
        };

        Ok(ProofResponse {
            transaction: proven_bytes,
            metrics,
        })
    }

    pub async fn prove_incremental(&self, request: ProofRequest) -> Result<ProofResponse> {
        // For mobile platforms, use same logic but with memory optimizations
        // In a real implementation, you would process parts of the transaction incrementally
        self.prove_transaction(request).await
    }

    pub async fn check_proof(&self, proof_bytes: &[u8]) -> Result<Vec<Option<u64>>> {
        let (ppi, ir): (ProofPreimageVersioned, Option<WrappedIr>) =
            tagged_deserialize(&mut &proof_bytes[..])
                .map_err(|e| anyhow!("Failed to deserialize proof preimage: {}", e))?;

        let ir = match ir {
            Some(ir) => ir.0,
            None => {
                let proof_data = self
                    .zswap_resolver
                    .resolve_key(ppi.key_location().clone())
                    .await
                    .map_err(|e| anyhow!("Failed to resolve key: {}", e))?
                    .ok_or_else(|| {
                        anyhow!("Couldn't find built-in key {}", &ppi.key_location().0)
                    })?
                    .ir_source;
                proof_data
            }
        };

        let result = match ppi {
            ProofPreimageVersioned::V1(ppi) => {
                let ir: ZkirV2 = tagged_deserialize(&mut &ir[..])
                    .map_err(|e| anyhow!("Failed to deserialize IR: {}", e))?;
                ppi.check(&ir)
                    .map_err(|e| anyhow!("Check failed: {}", e))?
            }
            _ => unreachable!(),
        };

        Ok(result.into_iter().map(|i| i.map(|i| i as u64)).collect())
    }

    pub async fn prove_raw(
        &self,
        proof_preimage: &[u8],
        binding_input: Option<Fr>,
    ) -> Result<Vec<u8>> {
        let (ppi, data): (ProofPreimageVersioned, Option<ProvingKeyMaterial>) =
            tagged_deserialize(&mut &proof_preimage[..])
                .map_err(|e| anyhow!("Failed to deserialize proof preimage: {}", e))?;

        let resolver = Resolver::new(
            self.zswap_resolver.clone(),
            DustResolver(
                MidnightDataProvider::new(
                    FetchMode::OnDemand,
                    OutputMode::Log,
                    midnight_ledger::dust::DUST_EXPECTED_FILES.to_owned(),
                )?,
            ),
            Box::new(move |_loc: KeyLocation| {
                Box::pin(std::future::ready(Ok(data.clone())))
            }),
        );

        // Create proving provider
        let provider = LocalProvingProvider {
            rng: rand::rngs::OsRng,
            params: &resolver,
            resolver: &resolver,
        };

        let proof = match ppi.clone() {
            ProofPreimageVersioned::V1(mut ppi) => {
                if let Some(binding_input) = binding_input {
                    ppi.binding_input = binding_input;
                }
                ProofVersioned::V1(
                    ppi.prove::<ZkirV2>(
                        provider.rng,
                        provider.params,
                        provider.resolver,
                    )
                    .await
                    .map_err(|e| anyhow!("Failed to generate proof: {}", e))?
                    .0,
                )
            }
            _ => unreachable!(),
        };

        let mut response = Vec::new();
        tagged_serialize(&proof, &mut response)
            .map_err(|e| anyhow!("Failed to serialize proof: {}", e))?;
        Ok(response)
    }

    pub async fn load_proving_key(&self, key_location: &str) -> Result<Arc<Vec<u8>>> {
        let loc = KeyLocation(key_location.to_string().into());

        // Check cache first
        if let Some(key) = self.key_cache.read().peek(&loc.0.to_string()) {
            let mut serialized = Vec::new();
            tagged_serialize(key.as_ref(), &mut serialized)?;
            return Ok(Arc::new(serialized));
        }

        // Load from resolver
        let key_data = self
            .zswap_resolver
            .resolve_key(loc.clone())
            .await?
            .ok_or_else(|| anyhow!("Key not found: {}", key_location))?;

        // Cache it
        self.key_cache.write().put(loc.0.to_string(), Arc::new(key_data.clone()));

        // Serialize and return
        let mut serialized = Vec::new();
        tagged_serialize(&key_data, &mut serialized)?;
        Ok(Arc::new(serialized))
    }

    pub async fn ensure_params_available(&self) -> Result<()> {
        // Preload common proving parameters
        for k in 10..=15 {
            self.zswap_resolver.0.fetch_k(k).await?;
        }

        // Preload common proving keys
        for key in &[
            "midnight/zswap/spend",
            "midnight/zswap/output",
            "midnight/zswap/sign",
        ] {
            let _ = self
                .zswap_resolver
                .resolve_key(KeyLocation(key.to_string().into()))
                .await?;
        }

        Ok(())
    }

    fn estimate_memory_usage(&self) -> u64 {
        // Estimate based on cache size
        let cache_size = self.key_cache.read().len() as u64 * 10 * 1024 * 1024;
        cache_size
    }

    pub fn get_platform_info(&self) -> String {
        match &self.platform_config {
            PlatformConfig::Desktop {
                max_threads,
                cache_size_mb,
            } => {
                format!(
                    "Desktop: {} threads, {}MB cache",
                    max_threads, cache_size_mb
                )
            }
            PlatformConfig::Mobile {
                low_memory_mode,
                background_proving,
            } => {
                format!(
                    "Mobile: low_memory={}, background={}",
                    low_memory_mode, background_proving
                )
            }
            PlatformConfig::Web {
                use_workers,
                chunk_size,
            } => {
                format!("Web: workers={}, chunk_size={}", use_workers, chunk_size)
            }
            PlatformConfig::Server {
                parallel_proofs,
                key_preload,
            } => {
                format!(
                    "Server: parallel={}, preload={}",
                    parallel_proofs, key_preload
                )
            }
        }
    }

    pub async fn ensure_k_params(&self, k: u8) -> Result<()> {
        self.zswap_resolver.0.fetch_k(k).await?;
        Ok(())
    }

    pub async fn check_proof_with_ir(
        &self,
        ppi: &ProofPreimageVersioned,
        ir: Option<WrappedIr>,
    ) -> Result<Vec<Option<u64>>> {
        let ir = match ir {
            Some(ir) => ir.0,
            None => {
                let proof_data = self
                    .zswap_resolver
                    .resolve_key(ppi.key_location().clone())
                    .await
                    .map_err(|e| anyhow!("Failed to resolve key: {}", e))?
                    .ok_or_else(|| {
                        anyhow!("Couldn't find built-in key {}", &ppi.key_location().0)
                    })?
                    .ir_source;
                proof_data
            }
        };

        let result = match ppi {
            ProofPreimageVersioned::V1(ppi) => {
                let ir: ZkirV2 = tagged_deserialize(&mut &ir[..])
                    .map_err(|e| anyhow!("Failed to deserialize IR: {}", e))?;
                ppi.check(&ir)
                    .map_err(|e| anyhow!("Check failed: {}", e))?
            }
            _ => unreachable!(),
        };

        Ok(result.into_iter().map(|i| i.map(|i| i as u64)).collect())
    }

    pub async fn prove_raw_with_data(
        &self,
        ppi: &ProofPreimageVersioned,
        data: Option<ProvingKeyMaterial>,
        binding_input: Option<Fr>,
    ) -> Result<ProofVersioned> {
        let resolver = Resolver::new(
            self.zswap_resolver.clone(),
            DustResolver(
                MidnightDataProvider::new(
                    FetchMode::OnDemand,
                    OutputMode::Log,
                    midnight_ledger::dust::DUST_EXPECTED_FILES.to_owned(),
                )?,
            ),
            Box::new(move |_loc: KeyLocation| {
                Box::pin(std::future::ready(Ok(data.clone())))
            }),
        );

        // Create proving provider
        let provider = LocalProvingProvider {
            rng: rand::rngs::OsRng,
            params: &resolver,
            resolver: &resolver,
        };

        let proof = match ppi.clone() {
            ProofPreimageVersioned::V1(mut ppi) => {
                if let Some(binding_input) = binding_input {
                    ppi.binding_input = binding_input;
                }
                ProofVersioned::V1(
                    ppi.prove::<ZkirV2>(
                        provider.rng,
                        provider.params,
                        provider.resolver,
                    )
                    .await
                    .map_err(|e| anyhow!("Failed to generate proof: {}", e))?
                    .0,
                )
            }
            _ => unreachable!(),
        };

        Ok(proof)
    }
}