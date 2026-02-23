//! Core proof generation engine.
//!
//! Wraps midnight-zk's proving pipeline into a high-level API.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;

use midnight_zk_stdlib::{
    cost_model, setup_pk, setup_vk, MidnightPK, MidnightVK,
};
use midnight_zkir::{IrType, IrValue, ZkirRelation};
use rand::rngs::OsRng;
use tracing::{debug, info};

use crate::error::ProverError;
use crate::srs::SrsManager;

/// Result of a proof generation.
#[derive(Debug, Clone)]
pub struct ProofResult {
    /// The proof bytes.
    pub proof: Vec<u8>,
    /// Time taken for proof generation in milliseconds.
    pub duration_ms: u64,
    /// The k value (circuit size parameter).
    pub k: u32,
}

/// High-level proof generation engine.
pub struct ProverEngine {
    srs: Arc<SrsManager>,
}

impl std::fmt::Debug for ProverEngine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProverEngine")
            .field("srs", &self.srs)
            .finish()
    }
}

impl ProverEngine {
    /// Creates a new ProverEngine with the given SRS manager.
    pub fn new(srs: Arc<SrsManager>) -> Self {
        Self { srs }
    }

    /// Creates a ProverEngine with default SRS from environment.
    pub fn from_env() -> Self {
        Self::new(Arc::new(SrsManager::from_env()))
    }

    /// Returns the SRS manager.
    pub fn srs(&self) -> &SrsManager {
        &self.srs
    }

    /// Parses a ZKIR JSON string into a relation.
    ///
    /// The JSON string must be leaked to satisfy the `&'static str` requirement
    /// of `ZkirRelation::read`. This is intentional — ZKIR programs are typically
    /// loaded once and cached for the lifetime of the process.
    pub fn parse_zkir(json: &str) -> Result<ZkirRelation, ProverError> {
        // ZkirRelation::read requires &'static str, so we leak the allocation.
        // This is fine because relations are long-lived (cached per circuit).
        let static_json: &'static str = Box::leak(json.to_string().into_boxed_str());
        ZkirRelation::read(static_json).map_err(|e| ProverError::ZkirParse(format!("{e:?}")))
    }

    /// Determines the circuit size (k) for a given relation.
    pub fn circuit_k(relation: &ZkirRelation) -> u32 {
        let model = cost_model(relation);
        model.k
    }

    /// Sets up the verifying key for a relation.
    pub fn setup_vk(
        &self,
        relation: &ZkirRelation,
    ) -> Result<MidnightVK, ProverError> {
        let k = Self::circuit_k(relation);
        let params = self.srs.get(k)?;
        Ok(setup_vk(&params, relation))
    }

    /// Sets up the proving key for a relation (requires VK first).
    pub fn setup_pk(
        relation: &ZkirRelation,
        vk: &MidnightVK,
    ) -> MidnightPK<ZkirRelation> {
        setup_pk(relation, vk)
    }

    /// Computes public inputs for a relation given a witness.
    pub fn public_inputs(
        relation: &ZkirRelation,
        witness: HashMap<&'static str, IrValue>,
    ) -> Result<Vec<(IrValue, IrType)>, ProverError> {
        relation
            .public_inputs(witness)
            .map_err(|e| ProverError::InvalidWitness(format!("{e:?}")))
    }

    /// Generates a proof for a ZKIR relation with the given witness.
    ///
    /// This is the main entry point. It:
    /// 1. Computes the circuit size (k)
    /// 2. Loads SRS parameters
    /// 3. Sets up VK and PK
    /// 4. Computes public inputs
    /// 5. Generates the proof
    pub fn prove(
        &self,
        relation: &ZkirRelation,
        witness: HashMap<&'static str, IrValue>,
    ) -> Result<ProofResult, ProverError> {
        let start = Instant::now();

        // 1. Compute circuit size
        let k = Self::circuit_k(relation);
        debug!(k, "Circuit requires k={k}");

        // 2. Load SRS
        let params = self.srs.get(k)?;

        // 3. Setup keys
        let vk = setup_vk(&params, relation);
        let pk = setup_pk(relation, &vk);
        debug!(k, "Keys setup complete");

        // 4. Compute public inputs
        let instance = relation
            .public_inputs(witness.clone())
            .map_err(|e| ProverError::InvalidWitness(format!("{e:?}")))?;

        // 5. Generate proof
        let proof = midnight_zk_stdlib::prove::<ZkirRelation, blake2b_simd::State>(
            &params, &pk, relation, &instance, witness, OsRng,
        )
        .map_err(|e| ProverError::Proving(format!("{e:?}")))?;

        let duration_ms = start.elapsed().as_millis() as u64;
        info!(k, duration_ms, proof_size = proof.len(), "Proof generated");

        Ok(ProofResult {
            proof,
            duration_ms,
            k,
        })
    }

    /// Generates a proof with pre-computed keys (faster for repeated proofs of same circuit).
    pub fn prove_with_keys(
        &self,
        relation: &ZkirRelation,
        pk: &MidnightPK<ZkirRelation>,
        witness: HashMap<&'static str, IrValue>,
    ) -> Result<ProofResult, ProverError> {
        let start = Instant::now();
        let k = pk.k() as u32;
        let params = self.srs.get(k)?;

        let instance = relation
            .public_inputs(witness.clone())
            .map_err(|e| ProverError::InvalidWitness(format!("{e:?}")))?;

        let proof = midnight_zk_stdlib::prove::<ZkirRelation, blake2b_simd::State>(
            &params, pk, relation, &instance, witness, OsRng,
        )
        .map_err(|e| ProverError::Proving(format!("{e:?}")))?;

        let duration_ms = start.elapsed().as_millis() as u64;
        info!(k, duration_ms, proof_size = proof.len(), "Proof generated (cached keys)");

        Ok(ProofResult {
            proof,
            duration_ms,
            k,
        })
    }

    /// Verifies a proof against a relation and public inputs.
    pub fn verify(
        &self,
        vk: &MidnightVK,
        instance: &Vec<(IrValue, IrType)>,
        proof: &[u8],
    ) -> Result<(), ProverError> {
        let k = vk.k() as u32;
        let params = self.srs.get(k)?;
        let params_verifier = params.verifier_params();

        midnight_zk_stdlib::verify::<ZkirRelation, blake2b_simd::State>(
            &params_verifier,
            vk,
            instance,
            None, // no committed instance for ZKIR circuits
            proof,
        )
        .map_err(|e| ProverError::Verification(format!("{e:?}")))
    }

    /// Serializes a verifying key to bytes.
    pub fn serialize_vk(vk: &MidnightVK) -> Result<Vec<u8>, ProverError> {
        let mut buf = Vec::new();
        vk.write(&mut buf, midnight_proofs::utils::SerdeFormat::RawBytes)?;
        Ok(buf)
    }

    /// Deserializes a verifying key from bytes.
    pub fn deserialize_vk(bytes: &[u8]) -> Result<MidnightVK, ProverError> {
        let mut reader = std::io::Cursor::new(bytes);
        MidnightVK::read(&mut reader, midnight_proofs::utils::SerdeFormat::RawBytes)
            .map_err(|e| ProverError::Serialization(format!("Failed to read VK: {e}")))
    }
}
