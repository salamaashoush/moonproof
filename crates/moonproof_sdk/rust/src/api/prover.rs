//! ZK proving surface of the Moonproof Flutter SDK.
//!
//! Wraps `moonproof_prover::ProverEngine`. Bridges the byte-level
//! proving protocol (the same wire format the standalone proof-server
//! uses): callers hand in the tagged-serialized `ProofPreimageVersioned`
//! payload, the engine returns the tagged-serialized `ProofVersioned`.
//!
//! SRS files are fetched on demand from the Midnight S3 bucket and
//! cached at `~/.midnight/` (or `MIDNIGHT_DATA_DIR`).

use std::sync::Arc;

use flutter_rust_bridge::frb;
use moonproof_prover::ProverEngine as InnerEngine;

/// Opaque handle to a process-local proving engine. Cheap to clone
/// (internally `Arc<ProverEngine>`); pass it around freely.
#[frb(opaque)]
pub struct ProverEngine {
    pub(crate) inner: Arc<InnerEngine>,
}

impl ProverEngine {
    /// Construct a proving engine with default settings — SRS files
    /// lazily fetched from the Midnight S3 bucket on first use,
    /// cached at the platform default data dir.
    #[frb]
    pub fn from_env() -> anyhow::Result<Self> {
        let inner = InnerEngine::from_env()
            .map_err(|e| anyhow::anyhow!("init prover: {e}"))?;
        Ok(Self { inner: Arc::new(inner) })
    }

    /// Generate a proof for a tagged-serialized
    /// `Transaction<ProofPreimageMarker, _, _>` payload. Returns the
    /// tagged-serialized `Transaction<ProofMarker, _, _>` bytes.
    ///
    /// Wire format matches the official proof-server `/prove`
    /// endpoint. Pass the body as raw bytes; this is the wallet's
    /// transaction-level proving entry point.
    #[frb]
    pub async fn prove_tx_bytes(&self, payload: Vec<u8>) -> anyhow::Result<Vec<u8>> {
        self.inner
            .prove_tx_bytes(&payload)
            .await
            .map_err(|e| anyhow::anyhow!("prove_tx: {e}"))
    }

    /// Pre-fetch SRS for a given circuit size `k`. Useful for
    /// "downloading proving keys (one-time setup)" UX flows on first
    /// send: call this before the first `prove_tx_bytes` so the user
    /// sees progress instead of a stalled spinner.
    #[frb]
    pub async fn fetch_srs(&self, k: u8) -> anyhow::Result<()> {
        self.inner
            .fetch_srs(k)
            .await
            .map_err(|e| anyhow::anyhow!("fetch_srs(k={k}): {e}"))
    }
}

/// Parse a Compact ZKIR JSON document and return its circuit size
/// `k`. Auto-detects v2 vs v3. Synchronous — no I/O. Used by tooling
/// that wants to size SRS pre-fetch before the first prove call.
#[frb(sync)]
pub fn zkir_circuit_k(json: String) -> anyhow::Result<u8> {
    let (_, k) = InnerEngine::parse_and_analyze(&json)
        .map_err(|e| anyhow::anyhow!("parse zkir: {e}"))?;
    Ok(k)
}
