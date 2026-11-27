//! In-process ZK proving surface for Flutter & Dart applications.

use std::sync::Arc;

use flutter_rust_bridge::frb;
use moonproof_prover::{BuiltinResolver, KeyLocation, ProverEngine as InnerEngine, Resolver};

/// Opaque handle to a process-local proving engine (`Arc<ProverEngine>`).
#[frb(opaque)]
pub struct Prover {
    inner: Arc<InnerEngine>,
}

impl Prover {
    /// Construct a proving engine using `$MIDNIGHT_PP` / platform cache dir.
    #[frb]
    pub fn from_env() -> anyhow::Result<Self> {
        let inner = InnerEngine::from_env().map_err(|e| anyhow::anyhow!("init prover: {e}"))?;
        Ok(Self {
            inner: Arc::new(inner),
        })
    }

    /// Generate a proof for tagged-serialized transaction preimage bytes.
    #[frb]
    pub async fn prove_tx_bytes(&self, payload: Vec<u8>) -> anyhow::Result<Vec<u8>> {
        self.inner
            .prove_tx_bytes(&payload)
            .await
            .map_err(|e| anyhow::anyhow!("prove_tx: {e}"))
    }

    /// Pre-fetch the SRS parameters for circuit size `k`.
    #[frb]
    pub async fn fetch_srs(&self, k: u8) -> anyhow::Result<()> {
        self.inner
            .fetch_srs(k)
            .await
            .map_err(|e| anyhow::anyhow!("fetch_srs(k={k}): {e}"))
    }

    /// Access the underlying `Arc<moonproof_prover::ProverEngine>` for Rust callers.
    #[frb(ignore)]
    pub fn inner(&self) -> &Arc<InnerEngine> {
        &self.inner
    }
}

/// Parse a Compact ZKIR JSON document and return its circuit size `k`.
#[frb(sync)]
#[allow(clippy::needless_pass_by_value)]
pub fn zkir_circuit_k(json: String) -> anyhow::Result<u8> {
    let (_, k) =
        InnerEngine::parse_and_analyze(&json).map_err(|e| anyhow::anyhow!("parse zkir: {e}"))?;
    Ok(k)
}

/// Built-in `ZSwap` + Dust circuit key locations required for a native NIGHT send.
pub const NATIVE_SEND_KEY_LOCATIONS: &[&str] = &[
    "midnight/zswap/spend",
    "midnight/zswap/output",
    "midnight/zswap/sign",
    "midnight/dust/spend",
];

#[frb(sync)]
pub fn native_send_key_locations() -> Vec<String> {
    NATIVE_SEND_KEY_LOCATIONS
        .iter()
        .map(|s| (*s).to_owned())
        .collect()
}

/// Pre-warm a single built-in proving key location (e.g. `"midnight/zswap/spend"`).
#[frb]
pub async fn resolve_builtin_proving_key(location: String) -> anyhow::Result<()> {
    let resolver = BuiltinResolver::new().map_err(|e| anyhow::anyhow!("init resolver: {e}"))?;
    resolver
        .resolve_key(KeyLocation(location.into()))
        .await
        .map_err(|e| anyhow::anyhow!("resolve key: {e}"))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_locations_are_deterministic() {
        let locs = native_send_key_locations();
        assert_eq!(locs.len(), 4);
        assert_eq!(locs[0], "midnight/zswap/spend");
    }
}
