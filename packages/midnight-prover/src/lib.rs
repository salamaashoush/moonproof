#![deny(clippy::all)]

//! NAPI bindings for Midnight proof generation.
//!
//! Provides native Node.js bindings (via NAPI-RS) for parsing Compact-compiled
//! ZKIR circuits, analyzing circuit sizes, and generating proofs.
//!
//! Proof generation uses the standard Midnight protocol with `ProofPreimage`
//! and `ProvingKeyMaterial`, matching the official Docker proof-server.

use std::sync::Arc;

use midnight_prover_core::{
    tagged_deserialize, tagged_serialize, IrSource, ProofPreimage,
    ProverEngine, ProvingKeyMaterial, Fr,
};
use napi::bindgen_prelude::*;
use napi_derive::napi;
use tracing_subscriber::EnvFilter;

// ============================================================================
// Initialization
// ============================================================================

/// Initialize tracing/logging. Call once at startup.
#[napi]
pub fn init_tracing(level: Option<String>) {
    let filter = level.unwrap_or_else(|| "info".to_string());
    let _ = tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::new(filter))
        .try_init();
}

// ============================================================================
// MidnightProver
// ============================================================================

/// The main proof generator. Wraps the Midnight ZK proving pipeline.
///
/// Supports Compact ZKIR v2 format (the format output by the Compact compiler).
/// SRS parameters are downloaded on demand from the Midnight S3 bucket.
///
/// ```ts
/// const prover = new MidnightProver();
/// const k = prover.getCircuitK(zkirJson);
/// // For actual proving, use the binary protocol via prove()
/// ```
#[napi]
pub struct MidnightProver {
    engine: Arc<ProverEngine>,
}

#[napi]
impl MidnightProver {
    /// Creates a new prover instance.
    ///
    /// SRS parameters are automatically downloaded from the Midnight S3 bucket
    /// and cached locally in the default data directory.
    #[napi(constructor)]
    pub fn new() -> Result<Self> {
        let engine = ProverEngine::from_env()
            .map_err(|e| Error::from_reason(e.to_string()))?;
        Ok(Self {
            engine: Arc::new(engine),
        })
    }

    /// Pre-fetch SRS parameters for a given circuit size.
    /// Downloads from the Midnight S3 bucket if not already cached.
    #[napi(ts_return_type = "Promise<void>")]
    pub fn fetch_srs(&self, k: u8) -> AsyncTask<FetchSrsTask> {
        AsyncTask::new(FetchSrsTask {
            engine: self.engine.clone(),
            k,
        })
    }

    /// Returns the circuit size (k) for a Compact ZKIR v2 JSON circuit.
    #[napi]
    pub fn get_circuit_k(&self, zkir_json: String) -> Result<u8> {
        let ir = ProverEngine::parse_zkir(&zkir_json)
            .map_err(|e| Error::from_reason(e.to_string()))?;
        Ok(ProverEngine::circuit_k(&ir))
    }

    /// Get circuit info (k value and row count) from ZKIR JSON.
    #[napi(object)]
    pub fn get_circuit_info(&self, zkir_json: String) -> Result<CircuitInfo> {
        let ir = ProverEngine::parse_zkir(&zkir_json)
            .map_err(|e| Error::from_reason(e.to_string()))?;
        let model = ir.model();
        Ok(CircuitInfo {
            k: model.k(),
            rows: model.rows() as u32,
        })
    }

    /// Generates a zk-SNARK proof using the standard Midnight binary protocol.
    ///
    /// @param requestBytes - Binary tagged `(ProofPreimage, ProvingKeyMaterial, Option<Fr>)`.
    ///   This is the same format sent by `httpClientProofProvider` from the Midnight JS SDK.
    /// @returns Promise<Buffer> - Binary tagged `Proof`.
    #[napi(ts_return_type = "Promise<Buffer>")]
    pub fn prove(&self, request_bytes: Buffer) -> AsyncTask<ProveTask> {
        AsyncTask::new(ProveTask {
            engine: self.engine.clone(),
            request_bytes: request_bytes.to_vec(),
        })
    }

    /// Check a proof preimage without generating a proof.
    ///
    /// @param requestBytes - Binary tagged `(ProofPreimage, Vec<u8>)` where
    ///   the second element is the tagged IrSource.
    /// @returns Promise<Buffer> - Binary tagged `Vec<Option<u64>>` (pi_skips).
    #[napi(ts_return_type = "Promise<Buffer>")]
    pub fn check(&self, request_bytes: Buffer) -> AsyncTask<CheckTask> {
        AsyncTask::new(CheckTask {
            request_bytes: request_bytes.to_vec(),
        })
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

// ============================================================================
// AsyncTask implementations
// ============================================================================

/// Async task for SRS fetching.
pub struct FetchSrsTask {
    engine: Arc<ProverEngine>,
    k: u8,
}

#[napi]
impl Task for FetchSrsTask {
    type Output = ();
    type JsValue = ();

    fn compute(&mut self) -> Result<Self::Output> {
        let engine = self.engine.clone();
        let k = self.k;
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| Error::from_reason(e.to_string()))?;
        rt.block_on(engine.fetch_srs(k))
            .map_err(|e| Error::from_reason(e.to_string()))
    }

    fn resolve(&mut self, _env: Env, _output: Self::Output) -> Result<Self::JsValue> {
        Ok(())
    }
}

/// Async task for proof generation — runs on libuv thread pool.
pub struct ProveTask {
    engine: Arc<ProverEngine>,
    request_bytes: Vec<u8>,
}

#[napi]
impl Task for ProveTask {
    type Output = Vec<u8>;
    type JsValue = Buffer;

    fn compute(&mut self) -> Result<Self::Output> {
        let (preimage, data, binding_input): (
            ProofPreimage,
            Option<ProvingKeyMaterial>,
            Option<Fr>,
        ) = tagged_deserialize(&self.request_bytes[..])
            .map_err(|e| Error::from_reason(format!("Failed to deserialize request: {e}")))?;

        let proving_key_material = data.ok_or_else(|| {
            Error::from_reason("ProvingKeyMaterial is required".to_string())
        })?;

        let engine = self.engine.clone();
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| Error::from_reason(e.to_string()))?;

        let result = rt
            .block_on(engine.prove_preimage(&preimage, proving_key_material, binding_input))
            .map_err(|e| Error::from_reason(e.to_string()))?;

        let proof = midnight_transient_crypto::proofs::Proof(result.proof);
        let mut response = Vec::new();
        tagged_serialize(&proof, &mut response)
            .map_err(|e| Error::from_reason(format!("Failed to serialize proof: {e}")))?;
        Ok(response)
    }

    fn resolve(&mut self, _env: Env, output: Self::Output) -> Result<Self::JsValue> {
        Ok(output.into())
    }
}

/// Async task for proof preimage checking.
pub struct CheckTask {
    request_bytes: Vec<u8>,
}

#[napi]
impl Task for CheckTask {
    type Output = Vec<u8>;
    type JsValue = Buffer;

    fn compute(&mut self) -> Result<Self::Output> {
        let (preimage, ir_bytes): (ProofPreimage, Option<Vec<u8>>) =
            tagged_deserialize(&self.request_bytes[..])
                .map_err(|e| Error::from_reason(format!("Failed to deserialize: {e}")))?;

        let ir_data = ir_bytes.ok_or_else(|| {
            Error::from_reason("IR source is required for check".to_string())
        })?;

        let ir: IrSource = tagged_deserialize(&ir_data[..])
            .map_err(|e| Error::from_reason(format!("Failed to parse IR: {e}")))?;

        let pi_skips = preimage
            .check(&ir)
            .map_err(|e| Error::from_reason(format!("Check failed: {e}")))?;

        let result: Vec<Option<u64>> =
            pi_skips.into_iter().map(|i| i.map(|i| i as u64)).collect();
        let mut response = Vec::new();
        tagged_serialize(&result, &mut response)
            .map_err(|e| Error::from_reason(format!("Failed to serialize: {e}")))?;
        Ok(response)
    }

    fn resolve(&mut self, _env: Env, output: Self::Output) -> Result<Self::JsValue> {
        Ok(output.into())
    }
}
