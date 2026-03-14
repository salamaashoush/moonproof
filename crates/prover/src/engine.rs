//! Core proof generation engine.
//!
//! Wraps midnight-ledger's ZKIR v2 pipeline into a high-level API
//! compatible with Compact compiler output.

use std::io::Cursor;
use std::sync::Arc;
use std::time::Instant;

use midnight_base_crypto::data_provider::MidnightDataProvider;
use midnight_transient_crypto::curve::Fr;
use midnight_transient_crypto::proofs::{
    KeyLocation, ProofPreimage, ProvingKeyMaterial, Resolver,
};
use midnight_zkir::IrSource;
use rand::rngs::OsRng;
use tracing::{debug, info};

use crate::error::ProverError;
use crate::resolver::BuiltinResolver;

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
/// Uses midnight-ledger's ZKIR v2 pipeline to generate proofs for
/// circuits compiled by the Compact compiler.
///
/// Includes built-in key resolution for ZSwap and Dust circuits,
/// matching the official Midnight proof server behavior.
pub struct ProverEngine {
    params: Arc<MidnightDataProvider>,
}

impl std::fmt::Debug for ProverEngine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProverEngine")
            .field("params_dir", &self.params.dir)
            .finish()
    }
}

impl ProverEngine {
    /// Creates a new `ProverEngine` with the given data provider.
    ///
    /// `MidnightDataProvider` handles downloading and caching SRS files
    /// from the Midnight S3 bucket automatically.
    pub fn new(params: Arc<MidnightDataProvider>) -> Self {
        Self { params }
    }

    /// Creates a `ProverEngine` with default settings.
    ///
    /// SRS files are downloaded on demand and cached in the default
    /// Midnight data directory (`~/.midnight/` or `MIDNIGHT_DATA_DIR`).
    pub fn from_env() -> Result<Self, ProverError> {
        let provider = MidnightDataProvider::new(
            midnight_base_crypto::data_provider::FetchMode::OnDemand,
            midnight_base_crypto::data_provider::OutputMode::Log,
            Vec::new(),
        )
        .map_err(|e| ProverError::SrsLoad(format!("Failed to init data provider: {e}")))?;
        Ok(Self {
            params: Arc::new(provider),
        })
    }

    /// Returns the data provider.
    pub fn params(&self) -> &MidnightDataProvider {
        &self.params
    }

    /// Parses a Compact ZKIR v2 JSON string into an `IrSource`.
    pub fn parse_zkir(json: &str) -> Result<IrSource, ProverError> {
        let cursor = Cursor::new(json.as_bytes());
        IrSource::load(cursor).map_err(|e| ProverError::ZkirParse(format!("{e}")))
    }

    /// Determines the circuit size (k) for a given ZKIR.
    pub fn circuit_k(ir: &IrSource) -> u8 {
        ir.model().k()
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
    /// - Built-in keys (ZSwap spend/output/sign, Dust spend) are resolved
    ///   from `MidnightDataProvider` when no key material is provided
    pub async fn prove_preimage(
        &self,
        preimage: &ProofPreimage,
        proving_key_material: Option<ProvingKeyMaterial>,
        binding_input: Option<Fr>,
    ) -> Result<ProofResult, ProverError> {
        let start = Instant::now();

        // Apply optional binding input override
        let preimage = if let Some(bi) = binding_input {
            let mut p = preimage.clone();
            p.binding_input = bi;
            p
        } else {
            preimage.clone()
        };

        // Build a resolver that tries inline key material first,
        // then falls back to built-in ZSwap/Dust key resolution.
        let builtin = BuiltinResolver::new()
            .map_err(|e| ProverError::Proving(format!("Failed to init builtin resolver: {e}")))?;
        let resolver = CombinedResolver {
            inline: proving_key_material,
            builtin,
        };

        // Use ProofPreimage::prove with IrSource as the ZKIR type
        let (proof, pi_skips) = preimage
            .prove::<IrSource>(OsRng, &*self.params, &resolver)
            .await
            .map_err(|e| ProverError::Proving(format!("{e}")))?;

        let duration_ms = start.elapsed().as_millis() as u64;
        let k = 0; // k is embedded in the proof key, not easily accessible here

        info!(
            duration_ms,
            proof_size = proof.0.len(),
            "Proof generated"
        );

        Ok(ProofResult {
            proof: proof.0,
            duration_ms,
            k,
            pi_skips,
        })
    }

    /// Convenience: parse ZKIR JSON, compute k, and check the circuit.
    ///
    /// Returns the `IrSource` and its k value.
    pub fn parse_and_analyze(json: &str) -> Result<(IrSource, u8), ProverError> {
        let ir = Self::parse_zkir(json)?;
        let k = Self::circuit_k(&ir);
        debug!(k, "Circuit analyzed");
        Ok((ir, k))
    }

    /// Check a proof preimage without generating a proof.
    ///
    /// Validates that the witness satisfies the circuit constraints.
    pub fn check_preimage(
        ir: &IrSource,
        preimage: &ProofPreimage,
    ) -> Result<Vec<Option<usize>>, ProverError> {
        preimage
            .check(ir)
            .map_err(|e| ProverError::InvalidWitness(format!("{e}")))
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
    async fn resolve_key(
        &self,
        key: KeyLocation,
    ) -> std::io::Result<Option<ProvingKeyMaterial>> {
        // If inline key material was provided, use it
        if let Some(ref km) = self.inline {
            return Ok(Some(km.clone()));
        }
        // Otherwise try built-in resolution (ZSwap/Dust)
        self.builtin.resolve_key(key).await
    }
}
