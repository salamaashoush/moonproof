//! Versioned ZKIR dispatch — mirrors `midnight-ledger/proof-server/src/
//! versioned_ir.rs`.
//!
//! Compactc emits two flavours of `.zkir`:
//!
//! - **v2** (`"version": { "major": 2 }`) — default, backed by the
//!   `midnight-zkir` crate.
//! - **v3** (`"version": { "major": 3 }`) — emitted with
//!   `compactc --feature-zkir-v3`, backed by `midnight-zkir-v3`.
//!   ZKIR v3 is part of the ledger-9 proof stack: it is built against
//!   transient-crypto 3.x and no ledger-8 release references it, so on
//!   a ledger-8 build the v3 arm is absent and v3 input is rejected
//!   rather than mis-proved.
//!
//! Both formats reach the prover the same way: as bytes in
//! [`moonproof_ledger::transient_crypto::proofs::ProvingKeyMaterial::ir_source`]
//! (binary tagged form) or as raw JSON (text form, from the compiler
//! output directory). This module sniffs the version and dispatches
//! the typed `Zkir` impl into [`ProofPreimage::check`] /
//! [`ProofPreimage::prove`], which are generic over `Z: Zkir`.
//!
//! Keep this in sync with the upstream proof-server's dispatch — the
//! moonproof prover is the in-process equivalent of that server.

use std::io::Cursor;

#[cfg(not(feature = "ledger8"))]
use moonproof_ledger::serialize::tagged_deserialize;
use moonproof_ledger::transient_crypto::curve::Fr;
use moonproof_ledger::transient_crypto::proofs::{Proof, ProofPreimage, Resolver};
use moonproof_ledger::zkir::IrSource as IrSourceV2;
#[cfg(not(feature = "ledger8"))]
use moonproof_ledger::zkir_v3::IrSource as IrSourceV3;
use rand::rngs::OsRng;

use crate::error::ProverError;

/// One parsed ZKIR, dynamically dispatched between the v2 and v3
/// crates' `IrSource` types.
#[derive(Debug, Clone)]
pub enum VersionedIr {
    V2(IrSourceV2),
    #[cfg(not(feature = "ledger8"))]
    V3(IrSourceV3),
}

impl VersionedIr {
    /// Major IR version (2 or 3).
    #[must_use]
    pub fn major(&self) -> u8 {
        match self {
            VersionedIr::V2(_) => 2,
            #[cfg(not(feature = "ledger8"))]
            VersionedIr::V3(_) => 3,
        }
    }

    /// Circuit size parameter `k`. Mirrors `IrSource::model().k()`
    /// (v2) and `IrSource::k()` (v3).
    #[must_use]
    pub fn k(&self) -> u8 {
        match self {
            VersionedIr::V2(ir) => ir.model().k(),
            // `IrSource::k` became a `Zkir` trait method in zkir-v3
            // 3.0.0; `Model::k` stays inherent, and is the same number.
            #[cfg(not(feature = "ledger8"))]
            VersionedIr::V3(ir) => ir.model().k(),
        }
    }

    /// Number of rows in the circuit (constraint count proxy).
    #[must_use]
    pub fn rows(&self) -> usize {
        match self {
            VersionedIr::V2(ir) => ir.model().rows(),
            #[cfg(not(feature = "ledger8"))]
            VersionedIr::V3(ir) => ir.model().rows(),
        }
    }

    /// Validate the witness without producing a proof.
    pub fn check(&self, preimage: &ProofPreimage) -> Result<Vec<Option<usize>>, ProverError> {
        match self {
            VersionedIr::V2(ir) => preimage
                .check(ir)
                .map_err(|e| ProverError::InvalidWitness(format!("v2: {e}"))),
            #[cfg(not(feature = "ledger8"))]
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
    #[cfg(not(feature = "ledger8"))]
    if let Ok(ir) = IrSourceV3::load(Cursor::new(json.as_bytes())) {
        return Ok(VersionedIr::V3(ir));
    }
    Err(ProverError::ZkirParse(unrecognized_zkir("JSON")))
}

/// Try to parse the binary tagged ZKIR carried inside a
/// [`ProvingKeyMaterial::ir_source`]. Tries v2's `load_from_tagged`
/// first, then v3's `tagged_deserialize` — mirrors upstream
/// proof-server dispatch order.
pub fn parse_zkir_tagged(bytes: &[u8]) -> Result<VersionedIr, ProverError> {
    if let Ok(ir) = IrSourceV2::load_from_tagged(Cursor::new(bytes)) {
        return Ok(VersionedIr::V2(ir));
    }
    #[cfg(not(feature = "ledger8"))]
    if let Ok(ir) = tagged_deserialize::<IrSourceV3>(bytes) {
        return Ok(VersionedIr::V3(ir));
    }
    Err(ProverError::ZkirParse(unrecognized_zkir("tagged")))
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
    params: &moonproof_ledger::base_crypto::data_provider::MidnightDataProvider,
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
        // Ledger 9 runs two proof stacks side by side. `ProofPreimage`
        // there belongs to transient-crypto 3.x, whose `prove` always
        // self-verifies against a `verifier-key[v7]` — but a v2 circuit's
        // key material is the older `verifier-key[v6]`, which is what the
        // ledger's own `DUST_EXPECTED_FILES` pins. Proving a v2 IR
        // through the 3.x preimage therefore fails on every
        // fee-paying transaction.
        //
        // zkir 2.2 ships `LocalProvingProvider`, which implements the
        // 3.x `ProvingProvider` over the 2.x pipeline: it lowers the
        // preimage to v1 and proves with the old prover key, never
        // reaching for a v7 verifier key. That is the bridge upstream
        // itself uses (`ledger/src/test_utilities.rs`'s
        // `CombinedProofProvider` routes `ir-source[v2]` through exactly
        // this type), so mirror it.
        #[cfg(not(feature = "ledger8"))]
        {
            use moonproof_ledger::transient_crypto::proofs::ProvingProvider as _;
            let local = moonproof_ledger::zkir::LocalProvingProvider {
                rng: OsRng,
                resolver,
                params,
            };
            let pi_skips = local
                .check(&preimage)
                .await
                .map_err(|e| ProverError::Proving(format!("v2 check: {e}")))?;
            let proof = local
                .prove(&preimage, None)
                .await
                .map_err(|e| ProverError::Proving(format!("v2: {e}")))?;
            return Ok((proof, pi_skips));
        }
        // Ledger 8 has a single transient-crypto, so the preimage and
        // the v2 key material already agree.
        #[cfg(feature = "ledger8")]
        return preimage
            .prove::<IrSourceV2>(OsRng, params, resolver)
            .await
            .map_err(|e| ProverError::Proving(format!("v2: {e}")));
    }
    #[cfg(not(feature = "ledger8"))]
    if tagged_deserialize::<IrSourceV3>(version_probe_bytes).is_ok() {
        return preimage
            .prove::<IrSourceV3>(OsRng, params, resolver)
            .await
            .map_err(|e| ProverError::Proving(format!("v3: {e}")));
    }
    Err(ProverError::Proving(unrecognized_zkir("version probe")))
}

/// Names the versions this build can actually prove, so a v3 circuit
/// hitting a ledger-8 prover says why instead of "unrecognized".
fn unrecognized_zkir(what: &str) -> String {
    if moonproof_ledger::HAS_ZKIR_V3 {
        format!("unrecognized ZKIR {what}: not v2 or v3")
    } else {
        format!(
            "unrecognized ZKIR {what}: this build proves v2 only \
             (ZKIR v3 needs the ledger-9 proof stack; rebuild without \
             the `ledger8` feature)"
        )
    }
}
