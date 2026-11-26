//! [`ProvingProvider`] adapter wrapping a [`ProverEngine`].
//!
//! `midnight-ledger`'s `Transaction::prove` and `DustActions::prove` (and
//! every other in-place proof step) take an `impl ProvingProvider`. The
//! trait surface is small:
//!
//! ```text
//! pub trait ProvingProvider {
//!     async fn check(&self, preimage: &ProofPreimage) -> Result<Vec<Option<usize>>, anyhow::Error>;
//!     async fn prove(self, preimage: &ProofPreimage, overwrite_binding: Option<Fr>) -> Result<Proof, anyhow::Error>;
//!     fn split(&mut self) -> Self;
//! }
//! ```
//!
//! Our [`ProverEngine`] already does the heavy lifting (built-in key
//! resolution for `ZSwap` and Dust circuits, `IrSource`-based proving). All
//! we need is the trait wrapping. [`EngineProvingProvider`] is that
//! wrapper — cheap to clone (the engine is `Arc`-backed internally) and
//! safe for `split` because each clone shares the same data provider.
//!
//! ## Where this fits in
//!
//! Use this in places where the wallet needs to call `Transaction::prove`
//! locally (i.e. without going through the HTTP proof server). Today
//! that's the dust-spend path in integration tests; once shielded /
//! contract-call wallets land, they'll use the same adapter.

use std::collections::HashMap;
use std::sync::Arc;

use moonproof_ledger::transient_crypto::curve::Fr;
use moonproof_ledger::transient_crypto::proofs::{
    KeyLocation, Proof, ProofPreimage, ProvingKeyMaterial, ProvingProvider, Resolver,
};

use crate::engine::ProverEngine;
use crate::versioned_ir::{parse_zkir_tagged, prove as versioned_prove};

/// `ProvingProvider` implementation that delegates to a shared
/// [`ProverEngine`].
///
/// Cloning is cheap — the inner engine is `Arc<ProverEngine>`. Each call
/// to [`ProvingProvider::prove`] consumes its `self`, but `split` clones
/// the `Arc` so callers can still keep their original handle.
///
/// Safe for use across threads — the `Arc<ProverEngine>` is `Send + Sync`
/// because `ProverEngine` only owns `Arc<MidnightDataProvider>`.
///
/// # Contract keys
///
/// For contract-call preimages whose `key_location` isn't one of the
/// built-in dust / zswap locations, callers populate
/// `contract_keys` with the `(key_location_str → ProvingKeyMaterial)`
/// pairs loaded from their `ZkConfigProvider`. The combined resolver
/// consults `contract_keys` first, then falls back to
/// [`BuiltinResolver`]. Both are read-only after construction, so
/// cloning the provider is safe and cheap.
#[derive(Clone)]
pub struct EngineProvingProvider {
    engine: Arc<ProverEngine>,
    contract_keys: Arc<HashMap<String, ProvingKeyMaterial>>,
    resolver: crate::ContractKeyResolver,
}

impl std::fmt::Debug for EngineProvingProvider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EngineProvingProvider")
            .field("contract_key_count", &self.contract_keys.len())
            .finish_non_exhaustive()
    }
}

impl EngineProvingProvider {
    /// Wrap a shared [`ProverEngine`] handle. No contract keys
    /// attached — use [`Self::with_contract_keys`] if the caller will
    /// drive contract-call preimages.
    #[inline]
    #[must_use]
    pub fn new(engine: Arc<ProverEngine>) -> Self {
        let contract_keys = Arc::new(HashMap::new());
        Self {
            engine,
            resolver: crate::ContractKeyResolver::new(Arc::clone(&contract_keys)),
            contract_keys,
        }
    }

    /// Attach a map of contract circuit key locations to
    /// [`ProvingKeyMaterial`]. Typically called by the runtime's
    /// `InProcessProofProvider::prove_tx` after pre-fetching every
    /// circuit's keys from a `ZkConfigProvider`.
    #[must_use]
    pub fn with_contract_keys(
        mut self,
        contract_keys: HashMap<String, ProvingKeyMaterial>,
    ) -> Self {
        self.contract_keys = Arc::new(contract_keys);
        self.resolver = crate::ContractKeyResolver::new(Arc::clone(&self.contract_keys));
        self
    }

    /// Inner engine handle — useful for callers that also want direct
    /// access (e.g. fetching SRS upfront).
    #[inline]
    #[must_use]
    pub fn engine(&self) -> &Arc<ProverEngine> {
        &self.engine
    }
}

/// Resolver that consults the caller-supplied contract-circuit key
/// map first, then falls back to [`BuiltinResolver`] for dust /
/// zswap built-ins. Mirrors the [`CombinedResolver`](crate::engine)
/// pattern but for externally-sourced contract keys instead of
/// inline single-key material.
struct ContractPlusBuiltinResolver<'a> {
    contract_keys: &'a HashMap<String, ProvingKeyMaterial>,
    builtin: crate::resolver::BuiltinResolver,
}

impl Resolver for ContractPlusBuiltinResolver<'_> {
    async fn resolve_key(&self, key: KeyLocation) -> std::io::Result<Option<ProvingKeyMaterial>> {
        if let Some(material) = self.contract_keys.get(key.0.as_ref()) {
            return Ok(Some(material.clone()));
        }
        self.builtin.resolve_key(key).await
    }
}

impl ProvingProvider for EngineProvingProvider {
    async fn check(&self, preimage: &ProofPreimage) -> Result<Vec<Option<usize>>, anyhow::Error> {
        // Resolve the circuit's ZKIR via the combined resolver
        // (contract keys first, then built-in dust / zswap). Contract
        // calls always need `check` before `prove`; dust / zswap
        // spends skip this path entirely because the ledger's
        // dust-spend `prove` flow never invokes it.
        let builtin = crate::resolver::BuiltinResolver::new()
            .map_err(|e| anyhow::anyhow!("init builtin resolver: {e}"))?;
        let resolver = ContractPlusBuiltinResolver {
            contract_keys: &self.contract_keys,
            builtin,
        };
        let proof_data = resolver
            .resolve_key(preimage.key_location.clone())
            .await?
            .ok_or_else(|| {
                anyhow::anyhow!(
                    "no key material available for key_location '{}' — \
                     attach contract keys via EngineProvingProvider::with_contract_keys \
                     before proving a contract-call tx",
                    preimage.key_location.0,
                )
            })?;
        // Auto-detect ZKIR version (v2 / v3) from the tagged-binary
        // bytes. Mirrors upstream proof-server's versioned dispatch.
        let ir = parse_zkir_tagged(&proof_data.ir_source)
            .map_err(|e| anyhow::anyhow!("parse_zkir_tagged: {e}"))?;
        ir.check(preimage)
            .map_err(|e| anyhow::anyhow!("ProofPreimage::check: {e}"))
    }

    async fn prove(
        self,
        preimage: &ProofPreimage,
        overwrite_binding_input: Option<Fr>,
    ) -> Result<Proof, anyhow::Error> {
        // Combined resolver: contract keys (populated by the caller
        // via `with_contract_keys`) first, then dust / zswap built-in
        // resolution. Matches the layering
        // [`ProverEngine::prove_preimage`] uses internally — only
        // extended to route contract-circuit key_locations through
        // the map we were handed.
        let builtin = crate::resolver::BuiltinResolver::new()
            .map_err(|e| anyhow::anyhow!("init builtin resolver: {e}"))?;
        let resolver = ContractPlusBuiltinResolver {
            contract_keys: &self.contract_keys,
            builtin,
        };

        // Pre-resolve the same key material `prove` would fetch so we
        // can sniff the ZKIR version (v2 vs v3) before dispatching
        // the typed prove call. This matches the upstream
        // proof-server `versioned_ir::prove` shape.
        let probe_material = resolver
            .resolve_key(preimage.key_location.clone())
            .await
            .map_err(|e| anyhow::anyhow!("resolve key for version probe: {e}"))?
            .ok_or_else(|| {
                anyhow::anyhow!(
                    "no key material for key_location '{}' — \
                     attach contract keys via EngineProvingProvider::with_contract_keys",
                    preimage.key_location.0,
                )
            })?;

        let (proof, _pi_skips) = versioned_prove(
            preimage,
            &probe_material.ir_source,
            overwrite_binding_input,
            self.engine.params(),
            &resolver,
        )
        .await
        .map_err(|e| anyhow::anyhow!("prove: {e}"))?;
        Ok(proof)
    }

    /// Ledger 9 asks a provider for the resolver behind it; ledger 8's
    /// trait has no such method, so it is gated rather than always
    /// present.
    #[cfg(not(feature = "ledger8"))]
    fn resolver(&self) -> &impl moonproof_ledger::transient_crypto::proofs::Resolver {
        &self.resolver
    }

    fn split(&mut self) -> Self {
        // Cloning is cheap: bumps the Arc refcount for both the
        // engine and the contract-keys map.
        EngineProvingProvider {
            engine: Arc::clone(&self.engine),
            contract_keys: Arc::clone(&self.contract_keys),
            resolver: self.resolver.clone(),
        }
    }
}
