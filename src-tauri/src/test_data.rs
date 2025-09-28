// Test data generation utilities for midnight-prover
use midnight_serialize::{tagged_serialize, Tagged};
use zkir::IrSource as ZkirV2;
use midnight_ledger::structure::{ProofPreimageVersioned, ProofPreimageV1};
use midnight_transient_crypto::proofs::{ProvingKeyMaterial, WrappedIr, KeyLocation};
use midnight_transient_crypto::curve::Fr;
use rand::rngs::OsRng;
use rand::Rng;

/// Generate a simple test ZKIR with specified k value
pub fn generate_test_zkir(k: u8) -> Vec<u8> {
    // Create a minimal ZKIR structure
    // This is a simplified version - real ZKIR would have proper circuit data
    let zkir = create_minimal_zkir(k);

    let mut result = Vec::new();
    tagged_serialize(&zkir, &mut result).expect("Failed to serialize ZKIR");
    result
}

fn create_minimal_zkir(k: u8) -> ZkirV2 {
    // Create a minimal ZKIR v2 structure with the specified k
    // In a real implementation, this would contain actual circuit data
    // For testing, we create a minimal structure that satisfies the format

    // ZKIR v2 has a specific structure that includes:
    // - k value (circuit size parameter)
    // - circuit description
    // - constraints

    // This is a placeholder - the actual structure depends on zkir crate internals
    // We need to look at the actual zkir module to create proper test data
    unimplemented!("Need to implement based on zkir module structure")
}

/// Generate test proof preimage data
pub fn generate_test_proof_preimage() -> Vec<u8> {
    let proof_preimage = ProofPreimageVersioned::V1(ProofPreimageV1 {
        proof_type: midnight_ledger::structure::ProofType::Shielded,
        key_location: KeyLocation("test_key".to_string()),
        // Add other required fields based on ProofPreimageV1 structure
        ..Default::default()
    });

    let mut result = Vec::new();
    tagged_serialize(&proof_preimage, &mut result).expect("Failed to serialize proof preimage");
    result
}

/// Generate test proving key material
pub fn generate_test_proving_key() -> Option<ProvingKeyMaterial> {
    // This would normally contain the actual proving key data
    // For testing, we return None or a minimal structure
    None
}

/// Generate test binding input
pub fn generate_test_binding() -> Option<Fr> {
    Some(Fr::from(42u64))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_zkir_generation() {
        let zkir_data = generate_test_zkir(10);
        assert!(!zkir_data.is_empty());
    }

    #[test]
    fn test_proof_preimage_generation() {
        let proof_data = generate_test_proof_preimage();
        assert!(!proof_data.is_empty());
    }
}