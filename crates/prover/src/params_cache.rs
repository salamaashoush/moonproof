//! In-memory SRS (`ParamsProver` + `ParamsVerifier`) cache.
//!
//! `MidnightDataProvider::get_params(k)` opens the on-disk SRS file
//! (`bls_filecoin_2p{k}`, 16–64 MiB), verifies its digest, and decompresses
//! every BLS12-381 G1/G2 point on **every single call** — twice per proof
//! (once during proving, once during self-verification).
//!
//! `ParamsProver` and `ParamsVerifier` are both `Arc`-backed handles, so
//! caching them in a fixed 26-slot `OnceCell` array (`k ∈ 0..=25`) turns
//! every warm `get_params(k)` into a lock-free `Arc::clone` (~3 ns) and
//! coalesces concurrent cold loads for the same `k` automatically.

use std::io;
use std::sync::Arc;

use moonproof_ledger::base_crypto::data_provider::MidnightDataProvider;
use moonproof_ledger::transient_crypto::proofs::{
    ParamsProver, ParamsProverProvider, ParamsVerifier,
};
use tokio::sync::OnceCell;

/// Maximum valid SRS `k` slot count (`k ∈ 0..=25`).
pub const MAX_K_SLOTS: usize = 26;

/// `ParamsProverProvider` that caches deserialized KZG SRS parameters in RAM
/// per `k`, backed by [`MidnightDataProvider`] for cold loads / S3 fetches.
pub struct CachingParamsProvider {
    inner: Arc<MidnightDataProvider>,
    prover_slots: [OnceCell<ParamsProver>; MAX_K_SLOTS],
    verifier_slots: [OnceCell<ParamsVerifier>; MAX_K_SLOTS],
    #[cfg(not(feature = "ledger8"))]
    v1_prover_slots:
        [OnceCell<moonproof_ledger::transient_crypto_v1::proofs::ParamsProver>; MAX_K_SLOTS],
}

impl std::fmt::Debug for CachingParamsProvider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let cached_ks: Vec<usize> = self
            .prover_slots
            .iter()
            .enumerate()
            .filter_map(|(k, slot)| slot.initialized().then_some(k))
            .collect();
        f.debug_struct("CachingParamsProvider")
            .field("params_dir", &self.inner.dir)
            .field("cached_ks", &cached_ks)
            .finish_non_exhaustive()
    }
}

impl CachingParamsProvider {
    /// Wrap `inner` with an empty in-memory SRS cache.
    #[must_use]
    pub fn new(inner: Arc<MidnightDataProvider>) -> Self {
        Self {
            inner,
            prover_slots: std::array::from_fn(|_| OnceCell::new()),
            verifier_slots: std::array::from_fn(|_| OnceCell::new()),
            #[cfg(not(feature = "ledger8"))]
            v1_prover_slots: std::array::from_fn(|_| OnceCell::new()),
        }
    }

    /// Underlying [`MidnightDataProvider`] (for `fetch_k` / directory inspection).
    #[inline]
    #[must_use]
    pub fn inner(&self) -> &Arc<MidnightDataProvider> {
        &self.inner
    }

    /// Cached [`ParamsProver`] for circuit size `k`. Loads from disk/S3 at most
    /// once per `k`; subsequent calls clone the `Arc`.
    pub async fn get_prover_params(&self, k: u8) -> io::Result<ParamsProver> {
        let idx = usize::from(k);
        if let Some(slot) = self.prover_slots.get(idx) {
            if let Some(cached) = slot.get() {
                return Ok(cached.clone());
            }
            let inner = Arc::clone(&self.inner);
            let loaded = slot
                .get_or_try_init(|| async move { inner.get_params(k).await })
                .await?;
            Ok(loaded.clone())
        } else {
            self.inner.get_params(k).await
        }
    }

    /// Cached [`ParamsVerifier`] for circuit size `k`.
    ///
    /// For `k <= VERIFIER_MAX_DEGREE`, reuses the pre-built static
    /// `PARAMS_VERIFIER` directly (zero disk I/O). For larger `k`, reads
    /// once from `MidnightDataProvider` and caches the `Arc`-backed handle.
    pub async fn get_verifier_params(&self, k: u8) -> io::Result<ParamsVerifier> {
        #[cfg(not(feature = "ledger8"))]
        if k <= moonproof_ledger::transient_crypto::proofs::VERIFIER_MAX_DEGREE {
            return Ok(moonproof_ledger::transient_crypto::proofs::PARAMS_VERIFIER.clone());
        }
        let idx = usize::from(k);
        if let Some(slot) = self.verifier_slots.get(idx) {
            if let Some(cached) = slot.get() {
                return Ok(cached.clone());
            }
            let inner = Arc::clone(&self.inner);
            let loaded = slot
                .get_or_try_init(|| async move {
                    let name = MidnightDataProvider::name_k(k);
                    let reader = inner
                        .get_file(
                            &name,
                            &format!("public verifier parameters for k={k} not found in cache"),
                        )
                        .await?;
                    ParamsVerifier::read(reader)
                })
                .await?;
            Ok(loaded.clone())
        } else {
            let name = MidnightDataProvider::name_k(k);
            let reader = self
                .inner
                .get_file(
                    &name,
                    &format!("public verifier parameters for k={k} not found in cache"),
                )
                .await?;
            ParamsVerifier::read(reader)
        }
    }

    /// Pre-load the SRS for every `k` in `ks` into RAM.
    pub async fn warm(&self, ks: &[u8]) -> io::Result<()> {
        for &k in ks {
            let _ = self.get_prover_params(k).await?;
        }
        Ok(())
    }
}

impl ParamsProverProvider for CachingParamsProvider {
    async fn get_params(&self, k: u8) -> io::Result<ParamsProver> {
        self.get_prover_params(k).await
    }
}

#[cfg(not(feature = "ledger8"))]
impl moonproof_ledger::transient_crypto_v1::proofs::ParamsProverProvider for CachingParamsProvider {
    async fn get_params(
        &self,
        k: u8,
    ) -> io::Result<moonproof_ledger::transient_crypto_v1::proofs::ParamsProver> {
        use moonproof_ledger::transient_crypto_v1::proofs::ParamsProver as V1ParamsProver;

        let idx = usize::from(k);
        if let Some(slot) = self.v1_prover_slots.get(idx) {
            if let Some(cached) = slot.get() {
                return Ok(cached.clone());
            }
            let inner = Arc::clone(&self.inner);
            let loaded = slot
                .get_or_try_init(|| async move {
                    let name = MidnightDataProvider::name_k(k);
                    let reader = inner
                        .get_file(
                            &name,
                            &format!("public v1 parameters for k={k} not found in cache"),
                        )
                        .await?;
                    V1ParamsProver::read(reader)
                })
                .await?;
            Ok(loaded.clone())
        } else {
            let name = MidnightDataProvider::name_k(k);
            let reader = self
                .inner
                .get_file(
                    &name,
                    &format!("public v1 parameters for k={k} not found in cache"),
                )
                .await?;
            V1ParamsProver::read(reader)
        }
    }
}
