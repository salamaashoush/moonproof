#![deny(clippy::all)]

//! NAPI bindings for Midnight proof generation.
//!
//! Provides native Node.js bindings (via NAPI-RS) and WASM support
//! for generating and verifying Midnight zk-SNARK proofs.
//!
//! Heavy operations (prove, verify) use AsyncTask to run on the libuv
//! thread pool, keeping the Node.js event loop responsive.

use std::collections::HashMap;
use std::sync::Arc;

use midnight_prover_core::{IrValue, ProverEngine, SrsManager};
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
/// ```ts
/// const prover = new MidnightProver('./srs');
/// prover.preloadSrs([10, 11, 12, 13, 14, 15]);
/// const result = await prover.prove(zkirJson, witnessJson);
/// ```
#[napi]
pub struct MidnightProver {
    engine: Arc<ProverEngine>,
}

#[napi]
impl MidnightProver {
    /// Creates a new prover instance.
    /// @param srsDir - Directory containing SRS files. Defaults to `SRS_DIR` env var or `./srs`.
    #[napi(constructor)]
    pub fn new(srs_dir: Option<String>) -> Self {
        let srs = match srs_dir {
            Some(dir) => Arc::new(SrsManager::new(dir)),
            None => Arc::new(SrsManager::from_env()),
        };
        Self {
            engine: Arc::new(ProverEngine::new(srs)),
        }
    }

    /// Preloads SRS parameters for the given circuit sizes.
    /// Common values: [10, 11, 12, 13, 14, 15].
    #[napi]
    pub fn preload_srs(&self, k_values: Vec<u32>) -> Result<()> {
        self.engine
            .srs()
            .preload(&k_values)
            .map_err(|e| Error::from_reason(e.to_string()))
    }

    /// Returns the circuit size (k) for a ZKIR JSON circuit.
    #[napi]
    pub fn get_circuit_k(&self, zkir_json: String) -> Result<u32> {
        let relation = ProverEngine::parse_zkir(&zkir_json)
            .map_err(|e| Error::from_reason(e.to_string()))?;
        Ok(ProverEngine::circuit_k(&relation))
    }

    /// Generates a zk-SNARK proof for a ZKIR circuit.
    /// Runs on the libuv thread pool — does NOT block the event loop.
    ///
    /// @param zkirJson - ZKIR circuit as JSON string (from Compact compiler).
    /// @param witnessJson - Witness as JSON: `{ "key": "hex_bytes", ... }`.
    /// @returns Promise<ProveResult>
    #[napi(ts_return_type = "Promise<ProveResult>")]
    pub fn prove(&self, zkir_json: String, witness_json: String) -> AsyncTask<ProveTask> {
        AsyncTask::new(ProveTask {
            engine: self.engine.clone(),
            zkir_json,
            witness_json,
        })
    }

    /// Verifies a proof against a ZKIR circuit and witness.
    /// Runs on the libuv thread pool — does NOT block the event loop.
    ///
    /// @param zkirJson - ZKIR circuit as JSON string.
    /// @param witnessJson - Witness as JSON string.
    /// @param proofHex - Proof as hex-encoded string.
    /// @returns Promise<boolean>
    #[napi(ts_return_type = "Promise<boolean>")]
    pub fn verify(
        &self,
        zkir_json: String,
        witness_json: String,
        proof_hex: String,
    ) -> AsyncTask<VerifyTask> {
        AsyncTask::new(VerifyTask {
            engine: self.engine.clone(),
            zkir_json,
            witness_json,
            proof_hex,
        })
    }

    /// Sets up a verifying key for a ZKIR circuit.
    /// Runs on the libuv thread pool — does NOT block the event loop.
    #[napi(ts_return_type = "Promise<Buffer>")]
    pub fn setup_vk(&self, zkir_json: String) -> AsyncTask<SetupVkTask> {
        AsyncTask::new(SetupVkTask {
            engine: self.engine.clone(),
            zkir_json,
        })
    }

    /// Checks if SRS parameters are cached for a given circuit size.
    #[napi]
    pub fn is_srs_cached(&self, k: u32) -> bool {
        self.engine.srs().is_cached(k)
    }
}

// ============================================================================
// Result types
// ============================================================================

/// Result of proof generation.
#[napi(object)]
pub struct ProveResult {
    /// Proof as hex-encoded string.
    pub proof: String,
    /// Time taken in milliseconds.
    pub duration_ms: u32,
    /// Circuit size parameter (2^k rows).
    pub k: u32,
    /// Proof size in bytes.
    pub proof_size: u32,
}

// ============================================================================
// AsyncTask implementations
// ============================================================================

/// Async task for proof generation — runs on libuv thread pool.
pub struct ProveTask {
    engine: Arc<ProverEngine>,
    zkir_json: String,
    witness_json: String,
}

#[napi]
impl Task for ProveTask {
    type Output = ProveResult;
    type JsValue = ProveResult;

    fn compute(&mut self) -> Result<Self::Output> {
        let relation = ProverEngine::parse_zkir(&self.zkir_json)
            .map_err(|e| Error::from_reason(e.to_string()))?;
        let witness =
            parse_witness(&self.witness_json).map_err(|e| Error::from_reason(e.to_string()))?;

        let result = self
            .engine
            .prove(&relation, witness)
            .map_err(|e| Error::from_reason(e.to_string()))?;

        Ok(ProveResult {
            proof: hex::encode(&result.proof),
            duration_ms: result.duration_ms as u32,
            k: result.k,
            proof_size: result.proof.len() as u32,
        })
    }

    fn resolve(&mut self, _env: Env, output: Self::Output) -> Result<Self::JsValue> {
        Ok(output)
    }
}

/// Async task for proof verification.
pub struct VerifyTask {
    engine: Arc<ProverEngine>,
    zkir_json: String,
    witness_json: String,
    proof_hex: String,
}

#[napi]
impl Task for VerifyTask {
    type Output = bool;
    type JsValue = bool;

    fn compute(&mut self) -> Result<Self::Output> {
        let relation = ProverEngine::parse_zkir(&self.zkir_json)
            .map_err(|e| Error::from_reason(e.to_string()))?;
        let witness =
            parse_witness(&self.witness_json).map_err(|e| Error::from_reason(e.to_string()))?;
        let proof = hex::decode(&self.proof_hex)
            .map_err(|e| Error::from_reason(format!("Invalid hex: {e}")))?;

        let vk = self
            .engine
            .setup_vk(&relation)
            .map_err(|e| Error::from_reason(e.to_string()))?;
        let instance = ProverEngine::public_inputs(&relation, witness)
            .map_err(|e| Error::from_reason(e.to_string()))?;

        match self.engine.verify(&vk, &instance, &proof) {
            Ok(()) => Ok(true),
            Err(_) => Ok(false),
        }
    }

    fn resolve(&mut self, _env: Env, output: Self::Output) -> Result<Self::JsValue> {
        Ok(output)
    }
}

/// Async task for VK setup.
pub struct SetupVkTask {
    engine: Arc<ProverEngine>,
    zkir_json: String,
}

#[napi]
impl Task for SetupVkTask {
    type Output = Vec<u8>;
    type JsValue = Buffer;

    fn compute(&mut self) -> Result<Self::Output> {
        let relation = ProverEngine::parse_zkir(&self.zkir_json)
            .map_err(|e| Error::from_reason(e.to_string()))?;
        let vk = self
            .engine
            .setup_vk(&relation)
            .map_err(|e| Error::from_reason(e.to_string()))?;
        ProverEngine::serialize_vk(&vk).map_err(|e| Error::from_reason(e.to_string()))
    }

    fn resolve(&mut self, _env: Env, output: Self::Output) -> Result<Self::JsValue> {
        Ok(output.into())
    }
}

// ============================================================================
// Helpers
// ============================================================================

fn parse_witness(
    json: &str,
) -> std::result::Result<HashMap<&'static str, IrValue>, midnight_prover_core::ProverError> {
    let raw: HashMap<String, String> = serde_json::from_str(json).map_err(|e| {
        midnight_prover_core::ProverError::InvalidWitness(format!("JSON parse: {e}"))
    })?;

    let mut witness = HashMap::new();
    for (k, v) in raw {
        let key: &'static str = Box::leak(k.into_boxed_str());
        let bytes = hex::decode(&v).map_err(|e| {
            midnight_prover_core::ProverError::InvalidWitness(format!(
                "Hex decode for '{key}': {e}"
            ))
        })?;
        witness.insert(key, IrValue::Bytes(bytes));
    }

    Ok(witness)
}
