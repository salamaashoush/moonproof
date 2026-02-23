use async_trait::async_trait;

use crate::{BackendError, BackendHealth, CircuitInfo, ProofOutput, ProverBackend, Result};

/// Local proving backend for desktop use.
///
/// When the `local` feature is enabled, delegates to `midnight-prover-core`'s
/// `ProverEngine` for real proof generation. Otherwise returns "unavailable" stubs.
#[derive(Debug)]
pub struct LocalBackend {
    srs_dir: String,
    #[cfg(feature = "local")]
    engine: midnight_prover_core::ProverEngine,
}

impl LocalBackend {
    pub fn new(srs_dir: String) -> Self {
        Self {
            #[cfg(feature = "local")]
            engine: {
                use std::sync::Arc;
                let srs = midnight_prover_core::SrsManager::new(&srs_dir);
                midnight_prover_core::ProverEngine::new(Arc::new(srs))
            },
            srs_dir,
        }
    }

    pub fn srs_dir(&self) -> &str {
        &self.srs_dir
    }
}

#[cfg(feature = "local")]
#[async_trait]
impl ProverBackend for LocalBackend {
    async fn prove(&self, zkir_json: &str, witness_json: &str) -> Result<ProofOutput> {
        use std::collections::HashMap;

        let relation = midnight_prover_core::ProverEngine::parse_zkir(zkir_json)
            .map_err(|e| BackendError::ProvingFailed(e.to_string()))?;

        // Parse witness JSON into HashMap<&'static str, IrValue>
        let witness_map: HashMap<String, String> = serde_json::from_str(witness_json)
            .map_err(|e| BackendError::InvalidInput(format!("Invalid witness JSON: {e}")))?;

        let witness: HashMap<&'static str, midnight_prover_core::IrValue> = witness_map
            .into_iter()
            .map(|(k, v)| {
                let key: &'static str = Box::leak(k.into_boxed_str());
                let bytes =
                    hex::decode(&v).unwrap_or_else(|_| v.into_bytes());
                (key, midnight_prover_core::IrValue::Bytes(bytes))
            })
            .collect();

        let result = self
            .engine
            .prove(&relation, witness)
            .map_err(|e| BackendError::ProvingFailed(e.to_string()))?;

        Ok(ProofOutput {
            proof_hex: hex::encode(&result.proof),
            duration_ms: result.duration_ms,
            k: result.k,
            proof_size: result.proof.len(),
        })
    }

    async fn verify(
        &self,
        zkir_json: &str,
        witness_json: &str,
        proof_hex: &str,
    ) -> Result<bool> {
        use std::collections::HashMap;

        let relation = midnight_prover_core::ProverEngine::parse_zkir(zkir_json)
            .map_err(|e| BackendError::VerificationFailed(e.to_string()))?;

        let witness_map: HashMap<String, String> = serde_json::from_str(witness_json)
            .map_err(|e| BackendError::InvalidInput(format!("Invalid witness JSON: {e}")))?;

        let witness: HashMap<&'static str, midnight_prover_core::IrValue> = witness_map
            .into_iter()
            .map(|(k, v)| {
                let key: &'static str = Box::leak(k.into_boxed_str());
                let bytes =
                    hex::decode(&v).unwrap_or_else(|_| v.into_bytes());
                (key, midnight_prover_core::IrValue::Bytes(bytes))
            })
            .collect();

        let vk = self
            .engine
            .setup_vk(&relation)
            .map_err(|e| BackendError::VerificationFailed(e.to_string()))?;

        let instance = midnight_prover_core::ProverEngine::public_inputs(&relation, witness)
            .map_err(|e| BackendError::VerificationFailed(e.to_string()))?;

        let proof_bytes = hex::decode(proof_hex)
            .map_err(|e| BackendError::InvalidInput(format!("Invalid proof hex: {e}")))?;

        self.engine
            .verify(&vk, &instance, &proof_bytes)
            .map_err(|e| BackendError::VerificationFailed(e.to_string()))?;

        Ok(true)
    }

    async fn circuit_info(&self, zkir_json: &str) -> Result<CircuitInfo> {
        let relation = midnight_prover_core::ProverEngine::parse_zkir(zkir_json)
            .map_err(|e| BackendError::InvalidInput(e.to_string()))?;

        let k = midnight_prover_core::ProverEngine::circuit_k(&relation);

        Ok(CircuitInfo {
            k,
            num_constraints: 0,
            num_public_inputs: 0,
            num_private_inputs: 0,
        })
    }

    async fn health(&self) -> Result<BackendHealth> {
        Ok(BackendHealth {
            healthy: true,
            name: self.name().to_string(),
            message: format!("Local backend ready (SRS dir: {})", self.srs_dir),
        })
    }

    fn name(&self) -> &'static str {
        "local"
    }
}

#[cfg(not(feature = "local"))]
#[async_trait]
impl ProverBackend for LocalBackend {
    async fn prove(&self, _zkir_json: &str, _witness_json: &str) -> Result<ProofOutput> {
        Err(BackendError::Unavailable(
            "Local proving requires the 'local' feature. Rebuild with --features local".into(),
        ))
    }

    async fn verify(
        &self,
        _zkir_json: &str,
        _witness_json: &str,
        _proof_hex: &str,
    ) -> Result<bool> {
        Err(BackendError::Unavailable(
            "Local verification requires the 'local' feature".into(),
        ))
    }

    async fn circuit_info(&self, _zkir_json: &str) -> Result<CircuitInfo> {
        Err(BackendError::Unavailable(
            "Local circuit info requires the 'local' feature".into(),
        ))
    }

    async fn health(&self) -> Result<BackendHealth> {
        Ok(BackendHealth {
            healthy: false,
            name: self.name().to_string(),
            message: format!(
                "Local backend stub (SRS dir: {}). Built without 'local' feature.",
                self.srs_dir
            ),
        })
    }

    fn name(&self) -> &'static str {
        "local"
    }
}
