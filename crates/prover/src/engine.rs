//! Core proof generation engine.
//!
//! Wraps midnight-ledger's ZKIR pipeline (v2 + v3 dispatch, mirrors
//! the upstream proof-server) into a high-level API compatible with
//! Compact compiler output.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;

use moonproof_ledger::base_crypto::data_provider::MidnightDataProvider;
use moonproof_ledger::ledger::structure::{
    ProofMarker, ProofPreimageMarker, Transaction, INITIAL_TRANSACTION_COST_MODEL,
};
use moonproof_ledger::serialize::{tagged_deserialize, tagged_serialize};
use moonproof_ledger::signatures::Signature;
use moonproof_ledger::storage::db::InMemoryDB;
use moonproof_ledger::transient_crypto::commitment::PedersenRandomness;
use moonproof_ledger::transient_crypto::curve::Fr;
use moonproof_ledger::transient_crypto::proofs::{
    KeyLocation, ProofPreimage, ProvingKeyMaterial, Resolver,
};
use tracing::{debug, info};

use crate::error::ProverError;
use crate::provider::EngineProvingProvider;
use crate::resolver::BuiltinResolver;
use crate::versioned_ir::{parse_zkir_json, prove as versioned_prove, VersionedIr};

/// Tagged-binary input/output type for `/prove-tx`. Mirrors upstream
/// `midnight-ledger/proof-server`'s `TransactionProvePayload`.
pub type ProveTxInput = (
    Transaction<Signature, ProofPreimageMarker, PedersenRandomness, InMemoryDB>,
    HashMap<String, ProvingKeyMaterial>,
);
pub type ProveTxOutput = Transaction<Signature, ProofMarker, PedersenRandomness, InMemoryDB>;

/// Result of a proof generation.
#[derive(Debug, Clone)]
pub struct ProofResult {
    /// The proof bytes.
    pub proof: Vec<u8>,
    /// Time taken for proof generation in milliseconds.
    pub duration_ms: u64,
    /// The k value (circuit size parameter).
    pub k: u8,
    /// Public input skip sequence.
    pub pi_skips: Vec<Option<usize>>,
}

/// High-level proof generation engine.
///
/// Uses midnight-ledger's ZKIR pipeline (v2 + v3 dispatch) to
/// generate proofs for circuits compiled by the Compact compiler.
/// Mirrors the upstream `midnight-ledger/proof-server` behavior:
/// sniff the IR version baked into the resolved key material, then
/// route through `ProofPreimage::prove::<v2|v3::IrSource>`.
///
/// Includes built-in key resolution for `ZSwap` and Dust circuits,
/// matching the official Midnight proof server behavior.
///
/// # Concurrency model
///
/// Proof generation is CPU-bound. Per Tokio team guidance
/// (<https://ryhl.io/blog/async-what-is-blocking/>), CPU work belongs on
/// a thread pool sized to the number of cores, not Tokio's blocking
/// pool (~512 threads — fine for I/O, ruinous for CPU). Internally
/// every proof entry point dispatches via [`rayon::spawn`] + a
/// [`tokio::sync::oneshot`] handoff, gated by an
/// `Arc<tokio::sync::Semaphore>` sized to `num_cpus` so concurrent
/// requests queue rather than fork unbounded prover instances.
///
/// `ProverEngine` is `Send + Sync` and cheap to clone via `Arc`.
pub struct ProverEngine {
    params: Arc<MidnightDataProvider>,
    /// Backpressure for in-flight proof jobs. Permits = `num_cpus`.
    /// Prevents thread blowup under concurrent prove load.
    proving_semaphore: Arc<tokio::sync::Semaphore>,
}

impl std::fmt::Debug for ProverEngine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProverEngine")
            .field("params_dir", &self.params.dir)
            .field(
                "max_concurrent_proofs",
                &self.proving_semaphore.available_permits(),
            )
            .finish()
    }
}

/// Where keys and SRS parameters are cached: `$MIDNIGHT_PP`, else
/// `$XDG_CACHE_HOME/midnight/zk-params`, else
/// `$HOME/.cache/midnight/zk-params`. `MidnightDataProvider` resolves the
/// same way but keeps the result private.
#[must_use]
pub fn params_dir() -> Option<std::path::PathBuf> {
    use std::path::PathBuf;
    std::env::var_os("MIDNIGHT_PP")
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("XDG_CACHE_HOME")
                .map(|p| PathBuf::from(p).join("midnight").join("zk-params"))
        })
        .or_else(|| {
            std::env::var_os("HOME").map(|p| {
                PathBuf::from(p)
                    .join(".cache")
                    .join("midnight")
                    .join("zk-params")
            })
        })
}

impl ProverEngine {
    /// Creates a new `ProverEngine` with the given data provider.
    /// Concurrent proof slots default to `num_cpus`.
    ///
    /// `MidnightDataProvider` handles downloading and caching SRS files
    /// from the Midnight S3 bucket automatically.
    pub fn new(params: Arc<MidnightDataProvider>) -> Self {
        Self::with_concurrency(params, num_cpus::get().max(1))
    }

    /// Creates a `ProverEngine` with an explicit concurrent-proof
    /// cap. `max_concurrent` is clamped to at least 1.
    pub fn with_concurrency(params: Arc<MidnightDataProvider>, max_concurrent: usize) -> Self {
        let permits = max_concurrent.max(1);
        Self {
            params,
            proving_semaphore: Arc::new(tokio::sync::Semaphore::new(permits)),
        }
    }

    /// Creates a `ProverEngine` with default settings.
    ///
    /// SRS files are downloaded on demand and cached in the default
    /// Keys and SRS parameters are cached in [`params_dir`].
    pub fn from_env() -> Result<Self, ProverError> {
        let provider = MidnightDataProvider::new(
            moonproof_ledger::base_crypto::data_provider::FetchMode::OnDemand,
            moonproof_ledger::base_crypto::data_provider::OutputMode::Log,
            Vec::new(),
        )
        .map_err(|e| ProverError::SrsLoad(format!("Failed to init data provider: {e}")))?;
        Ok(Self::new(Arc::new(provider)))
    }

    /// Returns the data provider.
    pub fn params(&self) -> &MidnightDataProvider {
        &self.params
    }

    /// Parses a Compact ZKIR JSON string. Auto-detects v2 vs v3.
    pub fn parse_zkir(json: &str) -> Result<VersionedIr, ProverError> {
        parse_zkir_json(json)
    }

    /// Determines the circuit size (k) for a given ZKIR.
    #[must_use]
    pub fn circuit_k(ir: &VersionedIr) -> u8 {
        ir.k()
    }

    /// Fetches SRS parameters for a given k value.
    ///
    /// Downloads from the Midnight S3 bucket if not already cached locally.
    pub async fn fetch_srs(&self, k: u8) -> Result<(), ProverError> {
        self.params
            .fetch_k(k)
            .await
            .map_err(|e| ProverError::SrsLoad(format!("Failed to fetch SRS for k={k}: {e}")))
    }

    /// Generates a proof using a `ProofPreimage` and optional `ProvingKeyMaterial`.
    ///
    /// If `proving_key_material` is `Some`, it is used directly (inline resolution).
    /// If `None`, built-in key resolution is attempted for ZSwap/Dust circuits
    /// using the key location from the proof preimage.
    ///
    /// This matches the official midnight-ledger proof-server behavior:
    /// - Client-provided key material takes priority
    /// - Built-in keys (`ZSwap` spend/output/sign, Dust spend) are resolved
    ///   from `MidnightDataProvider` when no key material is provided
    ///
    /// CPU-heavy work (the actual proof gen) runs on the rayon pool
    /// via [`Self::dispatch_cpu`]; the async resolver inside it gets
    /// driven via the surrounding tokio runtime handle.
    pub async fn prove_preimage(
        self: &Arc<Self>,
        preimage: &ProofPreimage,
        proving_key_material: Option<ProvingKeyMaterial>,
        binding_input: Option<Fr>,
    ) -> Result<ProofResult, ProverError> {
        let me = Arc::clone(self);
        let preimage = preimage.clone();
        self.dispatch_cpu(move || async move {
            me.prove_preimage_inner(&preimage, proving_key_material, binding_input)
                .await
        })
        .await
    }

    /// Inner sync-async work for [`Self::prove_preimage`]. Runs on the
    /// rayon thread; never call from outside [`Self::dispatch_cpu`].
    async fn prove_preimage_inner(
        &self,
        preimage: &ProofPreimage,
        proving_key_material: Option<ProvingKeyMaterial>,
        binding_input: Option<Fr>,
    ) -> Result<ProofResult, ProverError> {
        let start = Instant::now();

        // Build a resolver that tries inline key material first,
        // then falls back to built-in ZSwap/Dust key resolution.
        let builtin = BuiltinResolver::new()
            .map_err(|e| ProverError::Proving(format!("Failed to init builtin resolver: {e}")))?;

        // We need the resolved key material's `ir_source` bytes to
        // sniff the ZKIR version (v2 vs v3) before dispatching
        // `ProofPreimage::prove::<Z>`.
        let probe_material = if let Some(km) = proving_key_material.clone() {
            km
        } else {
            builtin
                .resolve_key(preimage.key_location.clone())
                .await
                .map_err(|e| ProverError::Proving(format!("resolve key for version probe: {e}")))?
                .ok_or_else(|| {
                    ProverError::Proving(format!(
                        "no key material for key_location '{}'",
                        preimage.key_location.0,
                    ))
                })?
        };

        let resolver = CombinedResolver {
            inline: proving_key_material,
            builtin,
        };

        let (proof, pi_skips) = versioned_prove(
            preimage,
            &probe_material.ir_source,
            binding_input,
            &self.params,
            &resolver,
        )
        .await?;

        let duration_ms = u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX);
        let k = 0;

        info!(duration_ms, proof_size = proof.0.len(), "Proof generated");

        Ok(ProofResult {
            proof: proof.0,
            duration_ms,
            k,
            pi_skips,
        })
    }

    /// Generate a proof for a tagged-serialized
    /// `(ProofPreimageVersioned, Option<ProvingKeyMaterial>, Option<Fr>)`
    /// payload — the same wire format the standalone proof-server's
    /// `/prove` endpoint accepts. Returns the tagged-serialized
    /// `ProofVersioned::V2`.
    pub async fn prove_serialized_preimage(
        self: &Arc<Self>,
        body: &[u8],
    ) -> Result<Vec<u8>, ProverError> {
        use moonproof_ledger::transient_crypto::proofs::Proof;

        let parsed = tagged_deserialize::<(
            crate::versioned::ProofPreimageVersioned,
            Option<ProvingKeyMaterial>,
            Option<Fr>,
        )>(body);

        let (ppi_versioned, key_material, binding_input) = match parsed {
            Ok(v) => v,
            Err(e) => {
                return Err(ProverError::Proving(format!(
                    "parse tagged prove payload: {e}"
                )))
            }
        };

        let preimage = ppi_versioned.inner().clone();
        let result = self
            .prove_preimage(&preimage, key_material, binding_input)
            .await?;
        let proof_versioned = crate::versioned::ProofVersioned::V2(Proof(result.proof));
        let mut out = Vec::with_capacity(8192);
        tagged_serialize(&proof_versioned, &mut out)
            .map_err(|e| ProverError::Proving(format!("serialize ProofVersioned: {e}")))?;
        Ok(out)
    }

    /// Check a tagged-serialized
    /// `(ProofPreimageVersioned, Option<WrappedIr>)` payload — same
    /// wire format the standalone proof-server's `/check` endpoint
    /// accepts. Returns the public-input list as decimal strings
    /// (`None` for unconstrained inputs) so dApps over IPC can
    /// faithfully reconstruct the values without losing precision.
    ///
    /// When the dApp supplies no `WrappedIr`, the wallet falls back
    /// to the built-in ZSwap/Dust resolver to fetch the matching IR
    /// from cache.
    pub async fn check_serialized_preimage(
        &self,
        body: &[u8],
    ) -> Result<Vec<Option<String>>, ProverError> {
        Ok(self
            .check_payload(body)
            .await?
            .into_iter()
            .map(|opt| opt.map(|n| n.to_string()))
            .collect())
    }

    /// A `POST /check` request body, checked: the tagged
    /// `(ProofPreimageVersioned, Option<WrappedIr>)` pair, with the IR
    /// of a built-in circuit (`midnight/...`) resolved when the caller
    /// sends none, as the official proof server does.
    pub async fn check_payload(&self, body: &[u8]) -> Result<Vec<Option<usize>>, ProverError> {
        use crate::WrappedIr;

        let (ppi_versioned, wrapped_ir) = tagged_deserialize::<(
            crate::versioned::ProofPreimageVersioned,
            Option<WrappedIr>,
        )>(body)
        .map_err(|e| ProverError::Deserialization(format!("check payload: {e}")))?;
        let preimage = ppi_versioned.inner();
        let ir = match wrapped_ir {
            Some(WrappedIr(ir_bytes)) => crate::versioned_ir::parse_zkir_tagged(&ir_bytes)?,
            None => Self::builtin_ir(preimage).await?,
        };
        Self::check_preimage(&ir, preimage)
    }

    async fn builtin_ir(preimage: &ProofPreimage) -> Result<VersionedIr, ProverError> {
        let builtin = BuiltinResolver::new()
            .map_err(|e| ProverError::Proving(format!("init builtin resolver: {e}")))?;
        let material = builtin
            .resolve_key(preimage.key_location.clone())
            .await
            .map_err(|e| ProverError::Proving(format!("resolve key for check: {e}")))?
            .ok_or_else(|| {
                ProverError::Proving(format!(
                    "no IR / key material for key_location '{}'",
                    preimage.key_location.0
                ))
            })?;
        crate::versioned_ir::parse_zkir_tagged(&material.ir_source)
    }

    /// Like [`Self::prove_serialized_preimage`] but accepts an
    /// out-of-band [`ProvingKeyMaterial`] override + an explicit
    /// binding input. Used by the dApp connectivity bridge so
    /// dApps can hand the wallet contract-specific keys at prove
    /// time (mirrors midnight-js's `KeyMaterialProvider.getProverKey`
    /// callback shape).
    ///
    /// `body` carries only the tagged-serialized
    /// `ProofPreimageVersioned`. When `key_material` is `None`, the
    /// wallet falls back to its `BuiltinResolver` (`ZSwap` / Dust
    /// circuits).
    pub async fn prove_with_optional_keys(
        self: &Arc<Self>,
        body: &[u8],
        key_material: Option<ProvingKeyMaterial>,
        binding_input: Option<Fr>,
    ) -> Result<Vec<u8>, ProverError> {
        use moonproof_ledger::transient_crypto::proofs::Proof;

        let ppi_versioned: crate::versioned::ProofPreimageVersioned = tagged_deserialize(body)
            .map_err(|e| ProverError::Proving(format!("parse preimage: {e}")))?;
        let preimage = ppi_versioned.inner().clone();
        let result = self
            .prove_preimage(&preimage, key_material, binding_input)
            .await?;
        let proof_versioned = crate::versioned::ProofVersioned::V2(Proof(result.proof));
        let mut out = Vec::with_capacity(8192);
        tagged_serialize(&proof_versioned, &mut out)
            .map_err(|e| ProverError::Proving(format!("serialize ProofVersioned: {e}")))?;
        Ok(out)
    }

    /// Like [`Self::check_serialized_preimage`] but accepts an
    /// out-of-band [`ProvingKeyMaterial`] override. The IR comes
    /// from `key_material.ir_source` when supplied; otherwise
    /// falls back to the built-in resolver.
    pub async fn check_with_optional_keys(
        &self,
        body: &[u8],
        key_material: Option<ProvingKeyMaterial>,
    ) -> Result<Vec<Option<String>>, ProverError> {
        let ppi_versioned: crate::versioned::ProofPreimageVersioned = tagged_deserialize(body)
            .map_err(|e| ProverError::Proving(format!("parse preimage: {e}")))?;
        let preimage = ppi_versioned.inner().clone();

        let ir = if let Some(km) = &key_material {
            crate::versioned_ir::parse_zkir_tagged(&km.ir_source)?
        } else {
            Self::builtin_ir(&preimage).await?
        };
        let inputs = Self::check_preimage(&ir, &preimage)?;
        Ok(inputs
            .into_iter()
            .map(|opt| opt.map(|n| n.to_string()))
            .collect())
    }

    /// Convenience: parse ZKIR JSON, compute k, and check the circuit.
    ///
    /// Returns the `VersionedIr` and its k value.
    pub fn parse_and_analyze(json: &str) -> Result<(VersionedIr, u8), ProverError> {
        let ir = Self::parse_zkir(json)?;
        let k = Self::circuit_k(&ir);
        debug!(k, "Circuit analyzed");
        Ok((ir, k))
    }

    /// Check a proof preimage without generating a proof.
    ///
    /// Validates that the witness satisfies the circuit constraints.
    pub fn check_preimage(
        ir: &VersionedIr,
        preimage: &ProofPreimage,
    ) -> Result<Vec<Option<usize>>, ProverError> {
        ir.check(preimage)
    }

    /// Prove an entire `Transaction` in one call. Mirrors the upstream
    /// `midnight-ledger/proof-server`'s `prove_transaction` endpoint
    /// shape — accepts the unproven tx + a `key_location → ProvingKeyMaterial`
    /// map, returns the proven tx.
    ///
    /// Per-circuit `ProofPreimage`s inside the tx are walked through
    /// [`EngineProvingProvider`], which already does v2/v3 ZKIR
    /// dispatch per circuit, so the same call works against either
    /// flavor (mixed-version transactions included).
    ///
    /// Proof gen runs on the rayon CPU pool via [`Self::dispatch_cpu`].
    pub async fn prove_tx(
        self: &Arc<Self>,
        tx: Transaction<Signature, ProofPreimageMarker, PedersenRandomness, InMemoryDB>,
        contract_keys: HashMap<String, ProvingKeyMaterial>,
    ) -> Result<ProveTxOutput, ProverError> {
        let me = Arc::clone(self);
        self.dispatch_cpu(move || async move {
            let provider =
                EngineProvingProvider::new(Arc::clone(&me)).with_contract_keys(contract_keys);
            let cost_model = INITIAL_TRANSACTION_COST_MODEL.runtime_cost_model.clone();
            tx.prove(provider, &cost_model)
                .await
                .map_err(|e| ProverError::Proving(format!("prove-tx: {e}")))
        })
        .await
    }

    /// Bytes-in / bytes-out wrapper around [`Self::prove_tx`] — the
    /// shape every server frontend needs. Decodes the tagged payload,
    /// proves, encodes the proven tx as tagged binary.
    ///
    /// On the wire this matches the upstream proof-server `/prove-tx`
    /// endpoint byte-for-byte.
    pub async fn prove_tx_bytes(self: &Arc<Self>, payload: &[u8]) -> Result<Vec<u8>, ProverError> {
        let (tx, contract_keys): ProveTxInput = tagged_deserialize(payload)
            .map_err(|e| ProverError::Deserialization(format!("decode prove-tx payload: {e}")))?;
        let proven = self.prove_tx(tx, contract_keys).await?;
        let mut out = Vec::new();
        tagged_serialize(&proven, &mut out)
            .map_err(|e| ProverError::Proving(format!("serialize proven tx: {e}")))?;
        Ok(out)
    }

    /// Run a CPU-heavy async operation on the rayon pool, with a
    /// semaphore-bounded concurrency limit, returning the result via
    /// a `tokio::sync::oneshot` so the caller's async runtime stays
    /// non-blocked.
    ///
    /// Pattern matches the recommendation in
    /// <https://ryhl.io/blog/async-what-is-blocking/> (`rayon::spawn` +
    /// `tokio::sync::oneshot` for CPU-bound async work). The closure
    /// returns a `Future` because midnight-ledger's `prove` API is
    /// async (it drives the SRS/key resolver internally); we drive
    /// that future via `Handle::block_on` *inside* the rayon thread,
    /// keeping the tokio reactor free for other handlers.
    async fn dispatch_cpu<F, Fut, T>(self: &Arc<Self>, f: F) -> Result<T, ProverError>
    where
        F: FnOnce() -> Fut + Send + 'static,
        Fut: std::future::Future<Output = Result<T, ProverError>>,
        T: Send + 'static,
    {
        let permit = self
            .proving_semaphore
            .clone()
            .acquire_owned()
            .await
            .map_err(|e| ProverError::Proving(format!("acquire prover slot: {e}")))?;
        let handle = tokio::runtime::Handle::current();
        let (tx, rx) = tokio::sync::oneshot::channel::<Result<T, ProverError>>();
        rayon::spawn(move || {
            // Hold the permit for the duration of the rayon job so
            // concurrency cap reflects in-flight CPU work, not just
            // queued futures.
            let _permit = permit;
            let result = handle.block_on(f());
            let _ = tx.send(result);
        });
        rx.await
            .map_err(|e| ProverError::Proving(format!("rayon channel closed before send: {e}")))?
    }
}

/// Combined resolver: tries inline key material first, then built-in resolution.
///
/// This matches the official proof server behavior where client-provided
/// key material takes priority over built-in ZSwap/Dust keys.
struct CombinedResolver {
    inline: Option<ProvingKeyMaterial>,
    builtin: BuiltinResolver,
}

impl Resolver for CombinedResolver {
    async fn resolve_key(&self, key: KeyLocation) -> std::io::Result<Option<ProvingKeyMaterial>> {
        // If inline key material was provided, use it
        if let Some(ref km) = self.inline {
            return Ok(Some(km.clone()));
        }
        // Otherwise try built-in resolution (ZSwap/Dust)
        self.builtin.resolve_key(key).await
    }
}
