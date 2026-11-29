//! Versioned ZKIR dispatch — mirrors `midnight-ledger/proof-server/src/
//! versioned_ir.rs`, accelerated with O(1) tag sniffing, cached SRS parameters,
//! and cached initialized circuit keys.

use std::io::Cursor;

#[cfg(not(feature = "ledger8"))]
use moonproof_ledger::serialize::tagged_deserialize;
use moonproof_ledger::transient_crypto::curve::Fr;
#[cfg(feature = "ledger8")]
use moonproof_ledger::transient_crypto::proofs::KeyLocation;
use moonproof_ledger::transient_crypto::proofs::{
    Proof, ProofPreimage, ProvingKeyMaterial, Resolver,
};
use moonproof_ledger::zkir::IrSource as IrSourceV2;
#[cfg(not(feature = "ledger8"))]
use moonproof_ledger::zkir_v3::IrSource as IrSourceV3;
use rand::rngs::OsRng;
#[cfg(not(feature = "ledger8"))]
use tracing::{debug, error};

use crate::error::ProverError;
use crate::key_cache::ParsedCircuitCache;
use crate::params_cache::CachingParamsProvider;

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

    /// Compute both `k` and `rows` from a single `IrSource::model()` pass.
    ///
    /// Prefer this over calling [`Self::k`] and [`Self::rows`] separately,
    /// because `IrSource::model()` synthesizes the full circuit layout on
    /// every call.
    #[must_use]
    pub fn k_and_rows(&self) -> (u8, usize) {
        match self {
            VersionedIr::V2(ir) => {
                let model = ir.model();
                (model.k(), model.rows())
            }
            #[cfg(not(feature = "ledger8"))]
            VersionedIr::V3(ir) => {
                let model = ir.model();
                (model.k(), model.rows())
            }
        }
    }

    /// Circuit size parameter `k`. Mirrors `IrSource::model().k()`
    /// (v2) and `IrSource::k()` (v3).
    #[must_use]
    pub fn k(&self) -> u8 {
        self.k_and_rows().0
    }

    /// Number of rows in the circuit (constraint count proxy).
    #[must_use]
    pub fn rows(&self) -> usize {
        self.k_and_rows().1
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

/// Detected ZKIR wire format from a tagged binary header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ZkirFlavor {
    V2,
    #[cfg(not(feature = "ledger8"))]
    V3,
}

/// O(1) zero-allocation tag sniff of a tagged-binary ZKIR buffer.
///
/// Tagged ZKIR bytes always begin with `midnight:ir-source[v2]:` (or v0/v1
/// legacy tags handled by `IrSourceV2`) or `midnight:ir-source[v3...]:`.
/// Sniffing the prefix avoids deserializing the entire ZKIR just to choose
/// between v2 and v3.
#[must_use]
pub(crate) fn sniff_zkir_flavor(bytes: &[u8]) -> Option<ZkirFlavor> {
    if bytes.starts_with(b"midnight:ir-source[v2")
        || bytes.starts_with(b"midnight:ir-source[v1")
        || bytes.starts_with(b"midnight:ir-source[v0")
    {
        return Some(ZkirFlavor::V2);
    }
    #[cfg(not(feature = "ledger8"))]
    if bytes.starts_with(b"midnight:ir-source[v3") {
        return Some(ZkirFlavor::V3);
    }
    None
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
/// [`ProvingKeyMaterial::ir_source`]. Sniffs the tagged header first so v3
/// circuits don't pay a failed v2 parse attempt before parsing as v3.
pub fn parse_zkir_tagged(bytes: &[u8]) -> Result<VersionedIr, ProverError> {
    match sniff_zkir_flavor(bytes) {
        Some(ZkirFlavor::V2) => {
            return IrSourceV2::load_from_tagged(Cursor::new(bytes))
                .map(VersionedIr::V2)
                .map_err(|e| ProverError::ZkirParse(format!("v2 tagged ZKIR: {e}")));
        }
        #[cfg(not(feature = "ledger8"))]
        Some(ZkirFlavor::V3) => {
            return tagged_deserialize::<IrSourceV3>(bytes)
                .map(VersionedIr::V3)
                .map_err(|e| ProverError::ZkirParse(format!("v3 tagged ZKIR: {e}")));
        }
        None => {}
    }
    if let Ok(ir) = IrSourceV2::load_from_tagged(Cursor::new(bytes)) {
        return Ok(VersionedIr::V2(ir));
    }
    #[cfg(not(feature = "ledger8"))]
    if let Ok(ir) = tagged_deserialize::<IrSourceV3>(bytes) {
        return Ok(VersionedIr::V3(ir));
    }
    Err(ProverError::ZkirParse(unrecognized_zkir("tagged")))
}

/// Zero-I/O resolver that hands back an already-resolved [`ProvingKeyMaterial`]
/// reference. Used on the ledger-8 v2 proving path so `ProofPreimage::prove`
/// never re-reads disk or re-queries `BuiltinResolver`.
#[cfg(feature = "ledger8")]
struct SingleMaterialResolver<'a>(&'a ProvingKeyMaterial);

#[cfg(feature = "ledger8")]
impl Resolver for SingleMaterialResolver<'_> {
    fn resolve_key(
        &self,
        _key: KeyLocation,
    ) -> impl std::future::Future<Output = std::io::Result<Option<ProvingKeyMaterial>>> {
        std::future::ready(Ok(Some(self.0.clone())))
    }
}

/// Fast cached proof generation path used by [`ProverEngine`](crate::ProverEngine)
/// and [`EngineProvingProvider`](crate::EngineProvingProvider).
///
/// - Uses O(1) tag sniffing instead of trial deserialization.
/// - Serves SRS `ParamsProver` and `ParamsVerifier` from `params_cache` (zero
///   disk reads or G1/G2 point decompression after first use of `k`).
/// - On ZKIR v3, reuses cached parsed `IrSourceV3` + initialized `ProverKey` +
///   initialized `VerifierKey` from `circuit_cache` (skipping re-parse, key
///   decompression, and upstream's 5-slot `PK_CACHE` thrashing).
/// - On ZKIR v2, skips the redundant `local.check(&preimage)` pass when
///   `need_pi_skips` is `false`.
pub(crate) async fn prove_cached(
    preimage: &ProofPreimage,
    material: &ProvingKeyMaterial,
    overwrite_binding: Option<Fr>,
    params_cache: &CachingParamsProvider,
    circuit_cache: &ParsedCircuitCache,
    need_pi_skips: bool,
) -> Result<(Proof, Vec<Option<usize>>), ProverError> {
    let preimage = if let Some(bi) = overwrite_binding {
        let mut p = preimage.clone();
        p.binding_input = bi;
        p
    } else {
        preimage.clone()
    };

    let flavor = detect_flavor(&material.ir_source)?;

    match flavor {
        ZkirFlavor::V2 => {
            #[cfg(not(feature = "ledger8"))]
            {
                let _ = need_pi_skips;
                let cached = circuit_cache.get_or_init_v2(material)?;
                match cached.as_ref() {
                    crate::key_cache::CachedV2Circuit::V1 { ir, pk } => {
                        let old_preimage = moonproof_ledger::zkir::ir_v1::preimage_to_v1(&preimage);
                        let (old_proof, _pis, pi_skips) =
                            moonproof_ledger::transient_crypto_v1::proofs::Zkir::prove(
                                ir,
                                OsRng,
                                params_cache,
                                pk.clone(),
                                &old_preimage,
                            )
                            .await
                            .map_err(|e| ProverError::Proving(format!("v1: {e}")))?;
                        Ok((Proof(old_proof.0), pi_skips))
                    }
                    crate::key_cache::CachedV2Circuit::V2 { ir, pk, vk, k } => {
                        use moonproof_ledger::transient_crypto::proofs::Zkir as _;
                        let (proof, pis, pi_skips) = ir
                            .prove(OsRng, params_cache, pk.clone(), &preimage)
                            .await
                            .map_err(|e| ProverError::Proving(format!("v2: {e}")))?;
                        let verifier_params =
                            params_cache.get_verifier_params(*k).await.map_err(|e| {
                                ProverError::SrsLoad(format!("verifier params k={k}: {e}"))
                            })?;
                        if let Err(e) = vk.verify(&verifier_params, &proof, pis.iter().copied()) {
                            error!(error = ?e, k, "v2 self-verification failed");
                            return Err(ProverError::Proving(format!("v2 self-verify: {e}")));
                        }
                        Ok((proof, pi_skips))
                    }
                }
            }
            #[cfg(feature = "ledger8")]
            {
                let _ = (circuit_cache, need_pi_skips);
                let resolver = SingleMaterialResolver(material);
                preimage
                    .prove::<IrSourceV2>(OsRng, params_cache, &resolver)
                    .await
                    .map_err(|e| ProverError::Proving(format!("v2: {e}")))
            }
        }
        #[cfg(not(feature = "ledger8"))]
        ZkirFlavor::V3 => {
            use moonproof_ledger::transient_crypto::proofs::Zkir as _;

            let cached = circuit_cache.get_or_init_v3(material)?;
            let (proof, pis, pi_skips) = cached
                .ir
                .prove(OsRng, params_cache, cached.pk.clone(), &preimage)
                .await
                .map_err(|e| ProverError::Proving(format!("v3: {e}")))?;
            debug!("v3 proof created; self-verifying with cached VK + SRS");
            let verifier_params =
                params_cache
                    .get_verifier_params(cached.k)
                    .await
                    .map_err(|e| {
                        ProverError::SrsLoad(format!("verifier params k={}: {e}", cached.k))
                    })?;
            if let Err(e) = cached
                .vk
                .verify(&verifier_params, &proof, pis.iter().copied())
            {
                error!(
                    error = ?e,
                    k = cached.k,
                    "v3 self-verification failed; check that prover and verifier keys match"
                );
                return Err(ProverError::Proving(format!("v3 self-verify: {e}")));
            }
            Ok((proof, pi_skips))
        }
    }
}

fn detect_flavor(ir_bytes: &[u8]) -> Result<ZkirFlavor, ProverError> {
    if let Some(f) = sniff_zkir_flavor(ir_bytes) {
        return Ok(f);
    }
    if IrSourceV2::load_from_tagged(Cursor::new(ir_bytes)).is_ok() {
        return Ok(ZkirFlavor::V2);
    }
    #[cfg(not(feature = "ledger8"))]
    if tagged_deserialize::<IrSourceV3>(ir_bytes).is_ok() {
        return Ok(ZkirFlavor::V3);
    }
    Err(ProverError::Proving(unrecognized_zkir("version probe")))
}

/// Generate a proof, dispatching across v2 / v3. Mirrors the upstream
/// proof-server's `versioned_ir::prove`. Prefer [`ProverEngine::prove_preimage`]
/// for cached SRS + parsed key reuse.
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

    match detect_flavor(version_probe_bytes)? {
        ZkirFlavor::V2 => {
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
                Ok((proof, pi_skips))
            }
            #[cfg(feature = "ledger8")]
            preimage
                .prove::<IrSourceV2>(OsRng, params, resolver)
                .await
                .map_err(|e| ProverError::Proving(format!("v2: {e}")))
        }
        #[cfg(not(feature = "ledger8"))]
        ZkirFlavor::V3 => preimage
            .prove::<IrSourceV3>(OsRng, params, resolver)
            .await
            .map_err(|e| ProverError::Proving(format!("v3: {e}"))),
    }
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
