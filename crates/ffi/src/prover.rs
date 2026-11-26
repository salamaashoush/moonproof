//! `Prover` opaque interface, parsed-ZKIR handle, and the `ProofResult`
//! record. Wraps `moonproof_prover::ProverEngine` with `[uniffi::export]`
//! proc-macros — async functions use `async_runtime = "tokio"` so
//! Tokio-based dependencies (reqwest in the SRS download path) get a
//! real reactor without the per-call workaround we needed under UDL.

use std::io::Cursor;
use std::sync::Arc;

use moonproof_ledger::serialize::tagged_deserialize;
use moonproof_ledger::transient_crypto::curve::Fr as RustFr;
use moonproof_ledger::transient_crypto::proofs::{
    ProofPreimage, ProvingKeyMaterial as RustProvingKeyMaterial,
};
use moonproof_prover::{ProofPreimageVersioned, ProverEngine, VersionedIr};

use crate::error::ProverError;

/// Result of a successful proof generation. Mirrors
/// `moonproof_prover::ProofResult`.
#[derive(Debug, Clone, uniffi::Record)]
pub struct ProofResult {
    /// Tagged-serialized proof bytes (`ProofVersioned` form).
    pub proof: Vec<u8>,
    /// Wall-clock duration of the proof generation, in milliseconds.
    pub duration_ms: u64,
    /// Circuit size parameter used.
    pub k: u8,
    /// Public-input skip indices. `None` → that input slot was unused.
    pub pi_skips: Vec<Option<u32>>,
}

/// Parsed ZKIR — opaque handle wrapping a [`VersionedIr`] (auto-detected
/// v2 or v3). Construct via [`Prover::parse_zkir`].
#[derive(uniffi::Object)]
pub struct IrSource {
    inner: VersionedIr,
}

#[uniffi::export]
impl IrSource {
    /// Convenience: circuit-size parameter (`k`) of the parsed ZKIR.
    pub fn k(&self) -> u8 {
        self.inner.k()
    }

    /// ZKIR major version of the parsed source (2 or 3).
    pub fn major_version(&self) -> u8 {
        self.inner.major()
    }
}

/// High-level proof generator. Construction is fast — SRS files are
/// fetched lazily on first prove (or eagerly via [`Prover::fetch_srs`]).
#[derive(uniffi::Object)]
pub struct Prover {
    engine: Arc<ProverEngine>,
}

impl Prover {
    /// Borrow the wrapped [`ProverEngine`] for sibling FFI modules
    /// that build a [`InProcessProofProvider`](
    /// crate::runtime_builtin_providers::InProcessProofProvider) on top
    /// of an already-constructed FFI [`Prover`].
    pub(crate) fn engine(&self) -> Arc<ProverEngine> {
        self.engine.clone()
    }
}

#[uniffi::export(async_runtime = "tokio")]
impl Prover {
    #[uniffi::constructor]
    pub fn new() -> Result<Arc<Self>, ProverError> {
        let engine = ProverEngine::from_env().map_err(ProverError::from)?;
        Ok(Arc::new(Self {
            engine: Arc::new(engine),
        }))
    }

    /// Parse ZKIR JSON into an opaque `IrSource` handle. Useful when a
    /// host wants to repeatedly check / prove against the same circuit
    /// without re-parsing.
    pub fn parse_zkir(
        &self,
        #[expect(
            clippy::needless_pass_by_value,
            reason = "UniFFI passes exported arguments by value"
        )]
        zkir_json: String,
    ) -> Result<Arc<IrSource>, ProverError> {
        let inner = ProverEngine::parse_zkir(&zkir_json).map_err(ProverError::from)?;
        Ok(Arc::new(IrSource { inner }))
    }

    /// Parse ZKIR JSON and return its `k` (circuit-size parameter).
    /// Mirrors `POST /k` on the proof-server.
    pub fn circuit_k(
        &self,
        #[expect(
            clippy::needless_pass_by_value,
            reason = "UniFFI passes exported arguments by value"
        )]
        zkir_json: String,
    ) -> Result<u8, ProverError> {
        let ir = ProverEngine::parse_zkir(&zkir_json).map_err(ProverError::from)?;
        Ok(ProverEngine::circuit_k(&ir))
    }

    /// Pre-fetch (download + cache locally) the SRS file for a given
    /// circuit size `k`. Idempotent. Future `prove` calls on circuits
    /// of size `k` skip the fetch.
    pub async fn fetch_srs(&self, k: u8) -> Result<(), ProverError> {
        self.engine.fetch_srs(k).await.map_err(ProverError::from)
    }

    /// Validate a binary `ProofPreimageVersioned` (tagged-serialized,
    /// matches the proof-server `/check` payload) against a ZKIR
    /// without generating a proof. Returns the public-input skip
    /// indices — a non-error return means the witness satisfies the
    /// circuit.
    pub fn check_preimage(
        &self,
        #[expect(
            clippy::needless_pass_by_value,
            reason = "UniFFI passes exported arguments by value"
        )]
        zkir_json: String,
        #[expect(
            clippy::needless_pass_by_value,
            reason = "UniFFI passes exported arguments by value"
        )]
        preimage: Vec<u8>,
    ) -> Result<Vec<Option<u32>>, ProverError> {
        let ir = ProverEngine::parse_zkir(&zkir_json).map_err(ProverError::from)?;
        let versioned: ProofPreimageVersioned = tagged_deserialize(Cursor::new(&preimage[..]))
            .map_err(|e| ProverError::Deserialization {
                details: format!("decode preimage: {e}"),
            })?;
        let preimage: &ProofPreimage = versioned.inner();
        let pi_skips = ProverEngine::check_preimage(&ir, preimage).map_err(ProverError::from)?;
        Ok(pi_skips
            .into_iter()
            .map(|opt| opt.map(|i| u32::try_from(i).unwrap_or(u32::MAX)))
            .collect())
    }

    /// Generate a proof for `preimage` (tagged-serialized
    /// `ProofPreimageVersioned`).
    ///
    /// `proving_key_material`: optional tagged-serialized
    /// `ProvingKeyMaterial`. When `None`, built-in ZSwap/Dust key
    /// resolution is attempted using the key location embedded in the
    /// preimage.
    ///
    /// `binding_input`: optional 32-byte serialized `Fr` element to
    /// override the binding input embedded in the preimage. Useful
    /// when batching across a transaction's intents.
    pub async fn prove_preimage(
        &self,
        preimage: Vec<u8>,
        proving_key_material: Option<Vec<u8>>,
        binding_input: Option<Vec<u8>>,
    ) -> Result<ProofResult, ProverError> {
        let preimage_versioned: ProofPreimageVersioned =
            tagged_deserialize(Cursor::new(&preimage[..])).map_err(|e| {
                ProverError::Deserialization {
                    details: format!("decode preimage: {e}"),
                }
            })?;

        let key_material = proving_key_material
            .map(|bytes| {
                tagged_deserialize::<RustProvingKeyMaterial>(Cursor::new(&bytes[..])).map_err(|e| {
                    ProverError::Deserialization {
                        details: format!("decode proving key material: {e}"),
                    }
                })
            })
            .transpose()?;

        let binding = binding_input
            .map(|bytes| {
                tagged_deserialize::<RustFr>(Cursor::new(&bytes[..])).map_err(|e| {
                    ProverError::Deserialization {
                        details: format!("decode binding input: {e}"),
                    }
                })
            })
            .transpose()?;

        let preimage_for_run: ProofPreimage = preimage_versioned.inner().clone();
        let result = self
            .engine
            .prove_preimage(&preimage_for_run, key_material, binding)
            .await
            .map_err(ProverError::from)?;

        Ok(ProofResult {
            proof: result.proof,
            duration_ms: result.duration_ms,
            k: result.k,
            pi_skips: result
                .pi_skips
                .into_iter()
                .map(|opt| opt.map(|i| u32::try_from(i).unwrap_or(u32::MAX)))
                .collect(),
        })
    }
}
