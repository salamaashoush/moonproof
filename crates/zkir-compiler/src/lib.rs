//! Direct single-IR compiler from `moonproof-runtime-ir` (`RuntimeIr`) to
//! Midnight **ZKIR v3.2** (`moonproof_ledger::zkir_v3::IrSource`), plus
//! in-process Halo2 key generation and `compiler/contract-manifest.json` emission.
//!
//! All ledger and ZKIR v3 types are imported exclusively through `moonproof-ledger`.

pub mod artifacts;
pub mod error;
pub mod lower;
pub mod zkir;

#[cfg(test)]
mod tests;

pub use artifacts::{
    ContractArtifacts, MANIFEST_VERSION, build_manifest_json, emit_contract_artifacts,
    emit_contract_artifacts_from_compiled,
};
#[cfg(not(feature = "ledger8"))]
pub use artifacts::{GeneratedCircuitKeys, keygen_circuit};
pub use error::CompileError;
pub use lower::{
    CompiledCircuit, MAX_CALL_PUBLIC_INPUTS, compile_circuit_to_zkir_json, compile_contract_to_zkir,
};
#[cfg(not(feature = "ledger8"))]
pub use lower::{compile_circuit_to_ir_source, zkir_json_to_ir_source};
