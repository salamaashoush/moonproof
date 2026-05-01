#![deny(clippy::all)]

//! Moonproof SDK — NAPI bindings for ZK proof generation on the Midnight blockchain.
//!
//! Provides native Node.js bindings (via NAPI-RS) for parsing Compact-compiled
//! ZKIR circuits, analyzing circuit sizes, and generating zk-SNARK proofs.
//!
//! Compatible with the Midnight binary protocol (`ProofPreimageVersioned` + `ProvingKeyMaterial`).
//!
//! Uses NAPI-RS's built-in shared tokio runtime — no per-call runtime creation.

use std::sync::Arc;

use moonproof_prover::{
    parse_zkir_tagged, tagged_deserialize, tagged_serialize, Fr, Proof, ProofPreimageVersioned,
    ProofVersioned, ProverEngine, ProvingKeyMaterial, WrappedIr,
};
use napi::bindgen_prelude::*;
use napi_derive::napi;
#[cfg(not(target_arch = "wasm32"))]
use tracing_subscriber::EnvFilter;

// ============================================================================
// Helpers
// ============================================================================

/// Run an async operation via spawn_blocking + block_on.
/// This satisfies Send bounds (the closure is Send even if the future isn't)
/// and keeps CPU-heavy proof work off the async runtime threads.
async fn run_blocking<F, T>(f: F) -> std::result::Result<T, napi::Error>
where
    F: FnOnce() -> T + Send + 'static,
    T: Send + 'static,
{
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| napi::Error::from_reason(format!("Task panicked: {e}")))
}

// ============================================================================
// Initialization
// ============================================================================

/// Initialize tracing/logging. Call once at startup.
/// No-op on WASM targets.
#[napi]
pub fn init_tracing(level: Option<String>) {
    #[cfg(not(target_arch = "wasm32"))]
    {
        let filter = level.unwrap_or_else(|| "info".to_string());
        let _ = tracing_subscriber::fmt()
            .with_env_filter(EnvFilter::new(filter))
            .try_init();
    }
    #[cfg(target_arch = "wasm32")]
    let _ = level;
}

// ============================================================================
// MoonproofProver
// ============================================================================

/// ZK proof generator for the Midnight blockchain.
///
/// Supports Compact ZKIR v2 format (the format output by the Compact compiler).
/// SRS parameters are downloaded on demand and cached locally.
///
/// Includes built-in key resolution for ZSwap and Dust circuits,
/// matching the official Midnight proof server behavior.
#[napi]
pub struct MoonproofProver {
    engine: Arc<ProverEngine>,
}

#[napi]
impl MoonproofProver {
    /// Creates a new prover instance.
    ///
    /// SRS parameters are automatically downloaded and cached locally
    /// in the default data directory.
    #[napi(constructor)]
    pub fn new() -> Result<Self> {
        let engine = ProverEngine::from_env().map_err(|e| Error::from_reason(e.to_string()))?;
        Ok(Self {
            engine: Arc::new(engine),
        })
    }

    /// Pre-fetch SRS parameters for a given circuit size.
    /// Downloads if not already cached.
    #[napi]
    pub async fn fetch_srs(&self, k: u8) -> Result<()> {
        let engine = self.engine.clone();
        run_blocking(move || tokio::runtime::Handle::current().block_on(engine.fetch_srs(k)))
            .await?
            .map_err(|e| Error::from_reason(e.to_string()))
    }

    /// Returns the circuit size (k) for a Compact ZKIR JSON circuit
    /// (v2 or v3 — auto-detected).
    #[napi]
    pub fn get_circuit_k(&self, zkir_json: String) -> Result<u8> {
        let ir =
            ProverEngine::parse_zkir(&zkir_json).map_err(|e| Error::from_reason(e.to_string()))?;
        Ok(ProverEngine::circuit_k(&ir))
    }

    /// Get circuit info (k value and row count) from ZKIR JSON
    /// (v2 or v3 — auto-detected).
    #[napi(object)]
    pub fn get_circuit_info(&self, zkir_json: String) -> Result<CircuitInfo> {
        let ir =
            ProverEngine::parse_zkir(&zkir_json).map_err(|e| Error::from_reason(e.to_string()))?;
        Ok(CircuitInfo {
            k: ir.k(),
            rows: ir.rows() as u32,
        })
    }

    /// Generates a zk-SNARK proof using the Midnight binary protocol.
    ///
    /// @param requestBytes - Binary tagged `(ProofPreimageVersioned, Option<ProvingKeyMaterial>, Option<Fr>)`.
    ///   This is the same format sent by the Midnight JS SDK.
    ///   If ProvingKeyMaterial is None, built-in key resolution is used
    ///   for ZSwap and Dust circuits.
    /// @returns Promise<Buffer> - Binary tagged `ProofVersioned`.
    #[napi]
    pub async fn prove(&self, request_bytes: Buffer) -> Result<Buffer> {
        let (ppi_versioned, key_material, binding_input): (
            ProofPreimageVersioned,
            Option<ProvingKeyMaterial>,
            Option<Fr>,
        ) = tagged_deserialize(&request_bytes[..])
            .map_err(|e| Error::from_reason(format!("Failed to deserialize request: {e}")))?;

        let engine = self.engine.clone();

        let proof_result = run_blocking(move || {
            let preimage = ppi_versioned.inner();
            tokio::runtime::Handle::current().block_on(engine.prove_preimage(
                preimage,
                key_material,
                binding_input,
            ))
        })
        .await?
        .map_err(|e| Error::from_reason(e.to_string()))?;

        let proof_versioned = ProofVersioned::V2(Proof(proof_result.proof));
        let mut response = Vec::new();
        tagged_serialize(&proof_versioned, &mut response)
            .map_err(|e| Error::from_reason(format!("Failed to serialize proof: {e}")))?;

        Ok(response.into())
    }

    /// Check a proof preimage without generating a proof.
    ///
    /// @param requestBytes - Binary tagged `(ProofPreimageVersioned, Option<WrappedIr>)` where
    ///   the second element is the tagged IrSource.
    /// @returns Promise<Buffer> - Binary tagged `Vec<Option<u64>>` (pi_skips).
    #[napi]
    pub async fn check(&self, request_bytes: Buffer) -> Result<Buffer> {
        let (ppi_versioned, wrapped_ir): (ProofPreimageVersioned, Option<WrappedIr>) =
            tagged_deserialize(&request_bytes[..])
                .map_err(|e| Error::from_reason(format!("Failed to deserialize: {e}")))?;

        let preimage = ppi_versioned.inner();

        let ir_data = wrapped_ir
            .map(|w| w.0)
            .ok_or_else(|| Error::from_reason("IR source is required for check".to_string()))?;

        let ir = parse_zkir_tagged(&ir_data[..])
            .map_err(|e| Error::from_reason(format!("Failed to parse IR: {e}")))?;

        let pi_skips = ir
            .check(preimage)
            .map_err(|e| Error::from_reason(format!("Check failed: {e}")))?;

        let result: Vec<Option<u64>> = pi_skips.into_iter().map(|i| i.map(|i| i as u64)).collect();
        let mut response = Vec::new();
        tagged_serialize(&result, &mut response)
            .map_err(|e| Error::from_reason(format!("Failed to serialize: {e}")))?;

        Ok(response.into())
    }
}

// ============================================================================
// Result types
// ============================================================================

/// Circuit information.
#[napi(object)]
pub struct CircuitInfo {
    /// Circuit size parameter (2^k rows).
    pub k: u8,
    /// Number of rows in the circuit.
    pub rows: u32,
}
