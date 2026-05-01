//! Versioned ZKIR dispatch — mirrors `midnight-ledger/proof-server/src/
//! versioned_ir.rs`.
//!
//! Compactc emits two flavours of `.zkir`:
//!
//! - **v2** (`"version": { "major": 2 }`) — default, backed by the
//!   `midnight-zkir` crate.
//! - **v3** (`"version": { "major": 3 }`) — emitted with
//!   `compactc --feature-zkir-v3`, backed by `midnight-zkir-v3`.
//!
//! Both formats reach the prover the same way: as bytes in
//! [`midnight_transient_crypto::proofs::ProvingKeyMaterial::ir_source`]
//! (binary tagged form) or as raw JSON (text form, from the compiler
//! output directory). This module sniffs the version and dispatches
//! the typed `Zkir` impl into [`ProofPreimage::check`] /
//! [`ProofPreimage::prove`], which are generic over `Z: Zkir`.
//!
//! Keep this in sync with the upstream proof-server's dispatch — the
//! moonproof prover is the in-process equivalent of that server.

use std::io::Cursor;

use midnight_serialize::tagged_deserialize;
use midnight_transient_crypto::curve::Fr;
use midnight_transient_crypto::proofs::{Proof, ProofPreimage, Resolver, Zkir};
use midnight_zkir::IrSource as IrSourceV2;
use midnight_zkir_v3::IrSource as IrSourceV3;
use rand::rngs::OsRng;

use crate::error::ProverError;

/// One parsed ZKIR, dynamically dispatched between the v2 and v3
/// crates' `IrSource` types.
#[derive(Debug, Clone)]
pub enum VersionedIr {
    V2(IrSourceV2),
    V3(IrSourceV3),
}

impl VersionedIr {
    /// Major IR version (2 or 3).
    #[must_use]
    pub fn major(&self) -> u8 {
        match self {
            VersionedIr::V2(_) => 2,
            VersionedIr::V3(_) => 3,
        }
    }

    /// Circuit size parameter `k`. Mirrors `IrSource::model().k()`
    /// (v2) and `IrSource::k()` (v3).
    #[must_use]
    pub fn k(&self) -> u8 {
        match self {
            VersionedIr::V2(ir) => ir.model().k(),
            VersionedIr::V3(ir) => ir.k(),
        }
    }

    /// Number of rows in the circuit (constraint count proxy).
    #[must_use]
    pub fn rows(&self) -> usize {
        match self {
            VersionedIr::V2(ir) => ir.model().rows(),
            VersionedIr::V3(ir) => ir.model().rows(),
        }
    }

    /// Validate the witness without producing a proof.
    pub fn check(&self, preimage: &ProofPreimage) -> Result<Vec<Option<usize>>, ProverError> {
        match self {
            VersionedIr::V2(ir) => preimage
                .check(ir)
                .map_err(|e| ProverError::InvalidWitness(format!("v2: {e}"))),
            VersionedIr::V3(ir) => preimage
                .check(ir)
                .map_err(|e| ProverError::InvalidWitness(format!("v3: {e}"))),
        }
    }
}

/// Try to parse a Compact-emitted `.zkir` JSON document. Detects
/// version by trying v2's loader first (which only accepts
/// `major: 2`), then v3's (which only accepts `major: 3`).
pub fn parse_zkir_json(json: &str) -> Result<VersionedIr, ProverError> {
    if let Ok(ir) = IrSourceV2::load(Cursor::new(json.as_bytes())) {
        return Ok(VersionedIr::V2(ir));
    }
    if let Ok(ir) = IrSourceV3::load(Cursor::new(json.as_bytes())) {
        return Ok(VersionedIr::V3(ir));
    }
    Err(ProverError::ZkirParse(
        "unrecognized ZKIR JSON: not v2 or v3".into(),
    ))
}

/// Try to parse the binary tagged ZKIR carried inside a
/// [`ProvingKeyMaterial::ir_source`]. Tries v2's `load_from_tagged`
/// first, then v3's `tagged_deserialize` — mirrors upstream
/// proof-server dispatch order.
pub fn parse_zkir_tagged(bytes: &[u8]) -> Result<VersionedIr, ProverError> {
    if let Ok(ir) = IrSourceV2::load_from_tagged(Cursor::new(bytes)) {
        return Ok(VersionedIr::V2(ir));
    }
    if let Ok(ir) = tagged_deserialize::<IrSourceV3>(bytes) {
        return Ok(VersionedIr::V3(ir));
    }
    Err(ProverError::ZkirParse(
        "unrecognized tagged ZKIR: not v2 or v3".into(),
    ))
}

/// Generate a proof, dispatching across v2 / v3. Mirrors the upstream
/// proof-server's `versioned_ir::prove`. The `version_probe_bytes`
/// must be the same `ir_source` bytes the [`Resolver`] would return
/// for `preimage.key_location` — they're sniffed once to pick the
/// `Zkir` type parameter, then [`ProofPreimage::prove`] re-fetches
/// them via the resolver during proving.
pub async fn prove(
    preimage: &ProofPreimage,
    version_probe_bytes: &[u8],
    overwrite_binding: Option<Fr>,
    params: &midnight_base_crypto::data_provider::MidnightDataProvider,
    resolver: &impl Resolver,
) -> Result<(Proof, Vec<Option<usize>>), ProverError> {
    let preimage = if let Some(bi) = overwrite_binding {
        let mut p = preimage.clone();
        p.binding_input = bi;
        p
    } else {
        preimage.clone()
    };

    if IrSourceV2::load_from_tagged(Cursor::new(version_probe_bytes)).is_ok() {
        return preimage
            .prove::<IrSourceV2>(OsRng, params, resolver)
            .await
            .map_err(|e| ProverError::Proving(format!("v2: {e}")));
    }
    if tagged_deserialize::<IrSourceV3>(version_probe_bytes).is_ok() {
        return preimage
            .prove::<IrSourceV3>(OsRng, params, resolver)
            .await
            .map_err(|e| ProverError::Proving(format!("v3: {e}")));
    }
    Err(ProverError::Proving(
        "unrecognized ZKIR version (not v2 or v3)".into(),
    ))
}
