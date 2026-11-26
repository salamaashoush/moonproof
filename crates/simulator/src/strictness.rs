//! Port of midnight-wallet/packages/capabilities/src/simulation/SimulatorState.ts
//! `StrictnessConfig` + `defaultStrictness` / `genesisStrictness` /
//! `createStrictness`.
//!
//! Wraps `moonproof_ledger::ledger::verify::WellFormedStrictness`. The ledger
//! type's fields are pub but `#[non_exhaustive]`, so wallets must use
//! `Default::default()` and assign through. This module exposes
//! semantic presets so test code doesn't have to remember which
//! flags get toggled.

use moonproof_ledger::ledger::verify::WellFormedStrictness;

/// Configuration mirror of TS `StrictnessConfig`. All fields default
/// to `false` for testing flexibility — call [`StrictnessConfig::default_post_genesis`]
/// or [`StrictnessConfig::genesis`] for the realistic presets.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "mirrors the ledger's WellFormedStrictness flags, each an independent toggle"
)]
pub struct StrictnessConfig {
    pub enforce_balancing: bool,
    pub verify_native_proofs: bool,
    pub verify_contract_proofs: bool,
    pub enforce_limits: bool,
    pub verify_signatures: bool,
}

impl StrictnessConfig {
    /// Realistic post-genesis preset. Signatures verified, limits
    /// enforced, balancing required. Native + contract proofs are
    /// **not** verified — proof-erased transactions are the simulator's
    /// input format (matches TS `defaultStrictness`).
    pub const fn default_post_genesis() -> Self {
        Self {
            enforce_balancing: true,
            verify_native_proofs: false,
            verify_contract_proofs: false,
            enforce_limits: true,
            verify_signatures: true,
        }
    }

    /// All checks disabled. Used to land genesis token distribution
    /// (matches TS `genesisStrictness`).
    pub const fn genesis() -> Self {
        Self {
            enforce_balancing: false,
            verify_native_proofs: false,
            verify_contract_proofs: false,
            enforce_limits: false,
            verify_signatures: false,
        }
    }

    /// Lower into the ledger's `WellFormedStrictness`. Always uses
    /// `ProofVerificationMode::Real` — the simulator deals with
    /// proof-erased txs so the field is irrelevant for real proving.
    pub fn to_ledger(self) -> WellFormedStrictness {
        let mut s = WellFormedStrictness::default();
        s.enforce_balancing = self.enforce_balancing;
        s.verify_native_proofs = self.verify_native_proofs;
        s.verify_contract_proofs = self.verify_contract_proofs;
        s.enforce_limits = self.enforce_limits;
        s.verify_signatures = self.verify_signatures;
        s
    }
}
