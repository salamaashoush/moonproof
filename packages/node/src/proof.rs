//! Proving bindings over [`moonproof_prover::ProverEngine`]: ZKIR
//! analysis, SRS fetches, and proofs in the Midnight proof-server binary
//! protocol (`ProofPreimageVersioned` + `ProvingKeyMaterial`).

use std::sync::Arc;

use moonproof_prover::{tagged_serialize, ProverEngine};
use napi::bindgen_prelude::*;
use napi_derive::napi;
use tracing_subscriber::EnvFilter;

// ============================================================================
// Helpers
// ============================================================================

/// Run an async operation via `spawn_blocking` + `block_on`.
/// This satisfies Send bounds (the closure is Send even if the future isn't)
/// and keeps CPU-heavy proof work off the async runtime threads.
async fn run_blocking<F, T>(f: F) -> std::result::Result<T, napi::Error>
where
    F: FnOnce() -> T + Send + 'static,
    T: Send + 'static,
{
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| napi::Error::from_reason(format!("Task panicked: {e}")))
}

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
// MoonproofProver
// ============================================================================

/// ZK proof generator for the Midnight blockchain.
///
/// Supports Compact ZKIR v2 format (the format output by the Compact compiler).
/// SRS parameters are downloaded on demand and cached locally.
///
/// Includes built-in key resolution for `ZSwap` and Dust circuits,
/// matching the official Midnight proof server behavior.
#[napi]
pub struct MoonproofProver {
    engine: Arc<ProverEngine>,
}

#[napi]
impl MoonproofProver {
    /// Creates a new prover instance.
    ///
    /// SRS parameters are automatically downloaded and cached locally
    /// in the default data directory.
    #[napi(constructor)]
    pub fn new() -> Result<Self> {
        let engine = ProverEngine::from_env().map_err(|e| Error::from_reason(e.to_string()))?;
        Ok(Self {
            engine: Arc::new(engine),
        })
    }

    /// Pre-fetch SRS parameters for a given circuit size.
    /// Downloads if not already cached.
    #[napi]
    pub async fn fetch_srs(&self, k: u8) -> Result<()> {
        let engine = self.engine.clone();
        run_blocking(move || tokio::runtime::Handle::current().block_on(engine.fetch_srs(k)))
            .await?
            .map_err(|e| Error::from_reason(e.to_string()))
    }

    /// Returns the circuit size (k) for a Compact ZKIR JSON circuit
    /// (v2 or v3 — auto-detected).
    #[napi]
    pub fn get_circuit_k(
        &self,
        #[expect(
            clippy::needless_pass_by_value,
            reason = "napi passes exported arguments by value"
        )]
        zkir_json: String,
    ) -> Result<u8> {
        let ir =
            ProverEngine::parse_zkir(&zkir_json).map_err(|e| Error::from_reason(e.to_string()))?;
        Ok(ProverEngine::circuit_k(&ir))
    }

    /// Get circuit info (k value and row count) from ZKIR JSON
    /// (v2 or v3 — auto-detected).
    #[napi(object)]
    pub fn get_circuit_info(
        &self,
        #[expect(
            clippy::needless_pass_by_value,
            reason = "napi passes exported arguments by value"
        )]
        zkir_json: String,
    ) -> Result<CircuitInfo> {
        let ir =
            ProverEngine::parse_zkir(&zkir_json).map_err(|e| Error::from_reason(e.to_string()))?;
        Ok(CircuitInfo {
            k: ir.k(),
            rows: u32::try_from(ir.rows())
                .map_err(|_| Error::from_reason("circuit rows past u32::MAX"))?,
        })
    }

    /// Generates a zk-SNARK proof using the Midnight binary protocol.
    ///
    /// @param requestBytes - Binary tagged `(ProofPreimageVersioned, Option<ProvingKeyMaterial>, Option<Fr>)`,
    ///   the proof server's `/prove` body. Without `ProvingKeyMaterial`,
    ///   the keys of a built-in `ZSwap` or Dust circuit are resolved.
    /// @returns Promise<Buffer> - Binary tagged `ProofVersioned`.
    #[napi]
    pub async fn prove(&self, request_bytes: Buffer) -> Result<Buffer> {
        self.engine
            .prove_serialized_preimage(&request_bytes)
            .await
            .map(Buffer::from)
            .map_err(|e| Error::from_reason(e.to_string()))
    }

    /// Check a proof preimage without generating a proof.
    ///
    /// @param requestBytes - Binary tagged `(ProofPreimageVersioned, Option<WrappedIr>)`,
    ///   the proof server's `/check` body. Without the IR, a built-in
    ///   circuit's is resolved.
    /// @returns Promise<Buffer> - Binary tagged `Vec<Option<u64>>` (`pi_skips`).
    #[napi]
    pub async fn check(&self, request_bytes: Buffer) -> Result<Buffer> {
        let pi_skips = self
            .engine
            .check_payload(&request_bytes)
            .await
            .map_err(|e| Error::from_reason(e.to_string()))?;
        let result: Vec<Option<u64>> = pi_skips.into_iter().map(|i| i.map(|i| i as u64)).collect();
        let mut response = Vec::new();
        tagged_serialize(&result, &mut response)
            .map_err(|e| Error::from_reason(format!("Failed to serialize: {e}")))?;
        Ok(response.into())
    }

    /// Prove every proof in an unproven transaction.
    ///
    /// @param requestBytes - The proof server's `/prove-tx` body: a tagged
    ///   unproven transaction and its contracts' proving keys.
    /// @returns Promise<Buffer> - The tagged proven transaction.
    #[napi]
    pub async fn prove_tx(&self, request_bytes: Buffer) -> Result<Buffer> {
        self.engine
            .prove_tx_bytes(&request_bytes)
            .await
            .map(Buffer::from)
            .map_err(|e| Error::from_reason(e.to_string()))
    }
}

// ============================================================================
// Result types
// ============================================================================

/// Circuit information.
#[napi(object)]
pub struct CircuitInfo {
    /// Circuit size parameter (2^k rows).
    pub k: u8,
    /// Number of rows in the circuit.
    pub rows: u32,
}
