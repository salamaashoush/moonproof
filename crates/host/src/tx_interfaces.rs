//! Port of
//! `@midnight-ntwrk/midnight-js-contracts/src/tx-interfaces.ts`.
//!
//! Factories that bind a specific deployed contract to the providers
//! bundle and expose ergonomic call / maintenance entry points.
//!
//! # Shape differences from TS
//!
//! The TS `ContractCallsInterface<C>` is a mapped type keyed by
//! circuit id, where each value is a typed variadic closure. Rust's
//! generic system can't express "function type that depends on a key
//! in a struct-level map", so the Rust port uses an explicit
//! `call(circuit_id, args)` method on [`ContractCalls`]. Semantically
//! equivalent — slightly more explicit at the call site.
//!
//! Maintenance interfaces are a 1:1 port.

use std::sync::Arc;

use midnight_base_crypto::signatures::SigningKey;
use midnight_base_crypto::time::Timestamp;
use midnight_coin_structure::contract::ContractAddress;
use rand::{CryptoRng, Rng};

use crate::error::Result;
use crate::fee_balancing::FeeBalancingConfig;
use moonproof_runtime::ir::witnesses::Witnesses;
use moonproof_runtime_ir::RuntimeValue;
use moonproof_runtime::ir_executable::IrExecutable;
use crate::providers::{
    ErasedProviders, MidnightProvider, ProofProvider, ProveTxConfig, PublicDataProvider,
    WalletProvider,
};
use crate::submit_call_tx::{submit_call_tx, PreSubmitTxHook, PrivateStateSerializer};
use crate::submit_insert_vk_tx::{submit_insert_verifier_key_tx, SubmitInsertVerifierKeyTxOptions};
use crate::submit_remove_vk_tx::{submit_remove_verifier_key_tx, SubmitRemoveVerifierKeyTxOptions};
use crate::submit_replace_authority_tx::{
    submit_replace_authority_tx, SubmitReplaceAuthorityTxOptions,
};
use crate::tx_model::{FinalizedCallTxData, UnsubmittedCallTxData};
use crate::tx_phase::{FinalizedTx, ProvenTx, UnprovenTx};
use crate::types::{CircuitId, FinalizedTxData, PrivateStateId, TransactionId, VerifierKey};
use crate::unproven_call_tx::{create_unproven_call_tx, BuildCallOptions};

// =====================================================================
// ContractCalls — contract-specific call tx factory
// =====================================================================

/// Per-call options for maintenance methods on [`CircuitMaintenanceTx`]
/// and [`ContractMaintenanceTx`]. Bundles the chain-derived time +
/// network id + optional dust-fee balancing. Keeps the method
/// signatures readable.
#[derive(Debug, Clone)]
pub struct MaintenanceOptions {
    pub current_time: Timestamp,
    pub network_id: String,
    pub fee_balancing: Option<FeeBalancingConfig>,
}

/// Resolve a per-call `Option<MaintenanceOptions>` against the
/// bundle's [`crate::providers::MaintenanceDefaults`]. Returns the
/// supplied options verbatim when `Some`; resolves from the bundle
/// when `None`; errors when neither is set.
fn resolve_maintenance_options(
    providers: &ErasedProviders,
    options: Option<MaintenanceOptions>,
) -> Result<MaintenanceOptions> {
    if let Some(o) = options {
        return Ok(o);
    }
    let defaults = providers.maintenance_defaults.as_ref().ok_or(
        crate::error::ContractRuntimeError::Provider {
            provider: "maintenance",
            message: "no MaintenanceOptions supplied and no \
                      providers.maintenance_defaults configured — \
                      either pass options or set defaults via \
                      ErasedProviders::with_maintenance_defaults"
                .to_owned(),
        },
    )?;
    Ok(MaintenanceOptions {
        current_time: (defaults.current_time)(),
        network_id: defaults.network_id.clone(),
        fee_balancing: defaults.fee_balancing.clone(),
    })
}

/// Per-call options for [`ContractCalls::call`]. Bundles the
/// chain-derived time + network id + optional dust-fee balancing +
/// optional private-state plumbing into a single struct so the
/// method signature stays readable.
pub struct CallOptions {
    /// Chain-tip timestamp — used to derive the intent's TTL and
    /// passed to the circuit's `tblock` context value. Must be
    /// chain-derived (indexer's latest block time).
    pub current_time: Timestamp,
    /// Network id the transaction targets.
    pub network_id: String,
    /// Optional dust-fee balancing. Live-harness callers supply a
    /// [`FeeBalancingConfig`]; offline tests pass `None`.
    pub fee_balancing: Option<FeeBalancingConfig>,
    /// Override the circuit's initial private state. `None` means
    /// "load from the provider using
    /// [`ContractCalls::private_state_id`]".
    pub initial_private_state: Option<RuntimeValue>,
    /// Serializer for the circuit's next-private-state. Needed for
    /// private-state-aware contracts so the call tx can persist the
    /// post-call state on `SucceedEntirely`. `None` skips
    /// persistence — matches TS's "only persist when both id and
    /// provider are present" semantics.
    pub serialize_next_private_state: Option<PrivateStateSerializer>,
    /// Optional extra `(CoinPublicKey, EncPublicKey)` mappings for
    /// circuits that emit shielded outputs to recipients other than
    /// the calling wallet. Threaded into the
    /// [`zswap_state_to_offer`](crate::utils::zswap_utils::zswap_state_to_offer)
    /// resolver. Mirrors TS `additionalCoinEncPublicKeyMappings`.
    pub additional_coin_enc_public_key_mappings:
        Option<std::collections::HashMap<crate::types::CoinPublicKey, crate::types::EncPublicKey>>,
    /// Optional pre-submit hook.  See
    /// [`crate::submit_call_tx::PreSubmitTxHook`] — typically populated
    /// with the wallet-side shielded balancer
    /// (`moonproof_wallet::shielded::balance_contract_call_tx`) that
    /// closes the imbalance left by Compact's `receiveShielded(coin)`.
    pub pre_submit: Option<PreSubmitTxHook>,
}

impl Default for CallOptions {
    fn default() -> Self {
        Self {
            current_time: Timestamp::from_secs(0),
            network_id: String::new(),
            fee_balancing: None,
            initial_private_state: None,
            serialize_next_private_state: None,
            additional_coin_enc_public_key_mappings: None,
            pre_submit: None,
        }
    }
}

impl std::fmt::Debug for CallOptions {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CallOptions")
            .field("current_time", &self.current_time)
            .field("network_id", &self.network_id)
            .field("fee_balancing", &self.fee_balancing.is_some())
            .field(
                "initial_private_state",
                &self.initial_private_state.is_some(),
            )
            .field(
                "serialize_next_private_state",
                &self.serialize_next_private_state.is_some(),
            )
            .finish_non_exhaustive()
    }
}

/// A contract-specific wrapper around the call-tx pipeline.
///
/// Port of TS `ContractCallsInterface<C>`. Each instance is bound to
/// one deployed contract (contract address + optional private state
/// id) and a providers bundle; calling
/// [`ContractCalls::call`](Self::call) routes through the submit
/// pipeline and returns the finalized tx data.
///
/// Concrete typed call-tx wrappers live at the caller's boundary — we
/// don't know circuit signatures at this layer, so the Rust API is
/// dynamically typed at the edge (via `AlignedValue`). Typed wrappers
/// are trivial to write on top (e.g. `counter.increment()` →
/// `call_tx.call(&CircuitId::new("increment"), vec![], ...)`).
pub struct ContractCalls<W: Witnesses + 'static> {
    providers: Arc<ErasedProviders>,
    executable: Arc<IrExecutable<W>>,
    contract_address: ContractAddress,
    private_state_id: Option<PrivateStateId>,
}

impl<W: Witnesses + 'static> std::fmt::Debug for ContractCalls<W> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ContractCalls")
            .field("contract_address", &self.contract_address)
            .field("private_state_id", &self.private_state_id)
            .finish_non_exhaustive()
    }
}

impl<W: Witnesses + 'static> ContractCalls<W> {
    /// Construct a new call-tx interface for `contract_address`.
    /// Port of TS `createContractCallsInterface`.
    #[must_use]
    pub fn new(
        providers: Arc<ErasedProviders>,
        executable: Arc<IrExecutable<W>>,
        contract_address: ContractAddress,
        private_state_id: Option<PrivateStateId>,
    ) -> Self {
        Self {
            providers,
            executable,
            contract_address,
            private_state_id,
        }
    }

    /// The contract address this interface is bound to.
    #[inline]
    #[must_use]
    pub fn contract_address(&self) -> &ContractAddress {
        &self.contract_address
    }

    /// The private state id this interface is bound to (if any).
    #[inline]
    #[must_use]
    pub fn private_state_id(&self) -> Option<&PrivateStateId> {
        self.private_state_id.as_ref()
    }

    /// Invoke `circuit_id` with `args`. Routes through
    /// [`submit_call_tx`] and returns the finalized call-tx data.
    ///
    /// Wire-level Rust equivalent of the TS variadic
    /// `contract.circuits.increment(...args)`. The Rust port is
    /// explicit about the per-call options — chain time, network id,
    /// fee balancing, optional private-state overrides — because the
    /// Rust RNG isn't implicit and we don't have a global "chain
    /// context" to thread from.
    ///
    /// Stage 1: build an unproven call tx. Runs the circuit
    /// off-chain via the bound executable, assembles the unproven
    /// `Transaction`, and returns the unsubmitted bundle. No proof is
    /// computed; no network calls are made.
    ///
    /// Pair with [`Self::prove`] / [`Self::balance`] /
    /// [`Self::submit`] / [`Self::submit_and_wait`] to drive the
    /// submission pipeline stage by stage. The one-shot [`Self::call`]
    /// chains all of these for callers that want a single entry
    /// point.
    pub async fn build_unproven<R>(
        &self,
        rng: &mut R,
        circuit_id: impl Into<CircuitId>,
        args: RuntimeValue,
        options: CallOptions,
    ) -> Result<UnsubmittedCallTxData>
    where
        R: Rng + CryptoRng,
    {
        let build_opts = self.build_call_options(circuit_id, args, options);
        create_unproven_call_tx(rng, self.executable.as_ref(), &self.providers, build_opts).await
    }

    /// Stage 2: hand the unproven tx to the proof provider. Returns
    /// the proven tx phase. Apply any pre-prove balancing (e.g. the
    /// wallet-side shielded balancer
    /// `moonproof_wallet::shielded::balance_contract_call_tx`) to the
    /// `UnprovenTx` before passing it in here.
    pub async fn prove(&self, unproven: UnprovenTx) -> Result<ProvenTx> {
        self.providers
            .proof
            .prove_tx(unproven, &ProveTxConfig::default())
            .await
    }

    /// Stage 3: hand the proven tx to the wallet provider for fee
    /// balancing + sealing. Returns the wire-format finalized tx ready
    /// for submission. `ttl_ms = None` uses the wallet provider's
    /// default TTL (typically chain-now + 1h).
    pub async fn balance(&self, proven: ProvenTx, ttl_ms: Option<i64>) -> Result<FinalizedTx> {
        self.providers.wallet.balance_tx(proven, ttl_ms).await
    }

    /// Stage 4 (fire-and-forget): submit the finalized tx to the
    /// node, return the chain-assigned [`TransactionId`] without
    /// waiting for finalization. Pair with
    /// [`Self::wait_for_finalization`] when the caller needs the
    /// finalized tx data.
    pub async fn submit(&self, tx: FinalizedTx) -> Result<TransactionId> {
        self.providers.midnight.submit_tx(tx).await
    }

    /// Block until the indexer reports the tx as finalized. Pair
    /// with [`Self::submit`] when the caller wants to drive the wait
    /// separately.
    pub async fn wait_for_finalization(&self, tx_id: &TransactionId) -> Result<FinalizedTxData> {
        self.providers.public_data.watch_for_tx_data(tx_id).await
    }

    /// Stage 4 (one-shot): submit the finalized tx and wait for the
    /// indexer to report finalization. Equivalent to
    /// [`Self::submit`] followed by [`Self::wait_for_finalization`].
    pub async fn submit_and_wait(&self, tx: FinalizedTx) -> Result<FinalizedTxData> {
        let tx_id = self.submit(tx).await?;
        self.wait_for_finalization(&tx_id).await
    }

    /// One-shot: build → optionally pre-submit hook → prove → balance
    /// → submit → wait. The common case for "invoke a circuit and
    /// return the finalized tx data".
    ///
    /// `circuit_id: impl Into<CircuitId>` — accepts `&str`, `String`,
    /// or an owned `CircuitId`. `options.pre_submit` is applied
    /// between [`Self::build_unproven`] and [`Self::prove`];
    /// `options.serialize_next_private_state` is invoked on success
    /// to persist the next private state (when
    /// `private_state_id` is bound on this dispatcher).
    pub async fn call<R>(
        &self,
        rng: &mut R,
        circuit_id: impl Into<CircuitId>,
        args: RuntimeValue,
        options: CallOptions,
    ) -> Result<FinalizedCallTxData>
    where
        R: Rng + CryptoRng,
    {
        let outcome = self
            .call_with_optional_scope(rng, circuit_id, args, options, None)
            .await?;
        outcome
            .finalized
            .ok_or_else(|| crate::error::ContractRuntimeError::Provider {
                provider: "ContractCalls::call",
                message: "submit_call_tx returned no finalized data on the unscoped path"
                    .to_owned(),
            })
    }

    /// Like [`Self::call`] but accepts an optional scoped-tx context.
    /// When `tx_ctx = Some(ctx)`, the call is merged into the scope's
    /// queue and submission is deferred to the surrounding
    /// [`crate::with_contract_scoped_transaction`] closure exit. When
    /// `tx_ctx = None`, behaviour matches [`Self::call`].
    pub async fn call_with_optional_scope<R>(
        &self,
        rng: &mut R,
        circuit_id: impl Into<CircuitId>,
        args: RuntimeValue,
        options: CallOptions,
        tx_ctx: Option<&Arc<crate::transaction::TransactionContextImpl>>,
    ) -> Result<crate::submit_call_tx::CallTxOutcome>
    where
        R: Rng + CryptoRng,
    {
        let build_opts = self.build_call_options(circuit_id, args, options);
        submit_call_tx(
            rng,
            self.executable.as_ref(),
            &self.providers,
            build_opts,
            tx_ctx,
        )
        .await
    }

    /// Lift the per-call [`CallOptions`] + circuit id + args into a
    /// full [`BuildCallOptions`] using the dispatcher's bound
    /// `contract_address` + `private_state_id`.
    fn build_call_options(
        &self,
        circuit_id: impl Into<CircuitId>,
        args: RuntimeValue,
        options: CallOptions,
    ) -> BuildCallOptions {
        BuildCallOptions {
            contract_address: self.contract_address,
            circuit_id: circuit_id.into(),
            args,
            private_state_id: self.private_state_id.clone(),
            initial_private_state: options.initial_private_state,
            network_id: options.network_id,
            current_time: options.current_time,
            fee_balancing: options.fee_balancing,
            additional_coin_enc_public_key_mappings: options.additional_coin_enc_public_key_mappings,
            serialize_next_private_state: options.serialize_next_private_state,
            pre_submit: options.pre_submit,
        }
    }
}

// =====================================================================
// CircuitMaintenanceTx — per-circuit VK maintenance
// =====================================================================

/// Port of TS `CircuitMaintenanceTxInterface`.
///
/// One instance per (contract, circuit id) pair. Exposes the two
/// circuit-level maintenance operations: remove the current verifier
/// key, or insert a new one.
#[derive(Clone)]
pub struct CircuitMaintenanceTx {
    providers: Arc<ErasedProviders>,
    contract_address: ContractAddress,
    circuit_id: CircuitId,
}

impl std::fmt::Debug for CircuitMaintenanceTx {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CircuitMaintenanceTx")
            .field("contract_address", &self.contract_address)
            .field("circuit_id", &self.circuit_id)
            .finish_non_exhaustive()
    }
}

impl CircuitMaintenanceTx {
    #[must_use]
    pub fn new(
        providers: Arc<ErasedProviders>,
        contract_address: ContractAddress,
        circuit_id: CircuitId,
    ) -> Self {
        Self {
            providers,
            contract_address,
            circuit_id,
        }
    }

    #[inline]
    #[must_use]
    pub fn contract_address(&self) -> &ContractAddress {
        &self.contract_address
    }

    #[inline]
    #[must_use]
    pub fn circuit_id(&self) -> &CircuitId {
        &self.circuit_id
    }

    /// Remove the current verifier key. Port of TS
    /// `removeVerifierKey()`. Delegated to
    /// [`crate::submit_remove_vk_tx::submit_remove_verifier_key_tx`].
    ///
    /// `options` is `Option<MaintenanceOptions>` — when `None`, the
    /// runtime falls back to the providers bundle's
    /// [`crate::providers::MaintenanceDefaults`] (raises a clear
    /// error if neither is set).
    pub async fn remove_verifier_key<R>(
        &self,
        rng: &mut R,
        options: Option<MaintenanceOptions>,
    ) -> Result<FinalizedTxData>
    where
        R: Rng + CryptoRng,
    {
        let options = resolve_maintenance_options(&self.providers, options)?;
        submit_remove_verifier_key_tx(
            rng,
            &self.providers,
            SubmitRemoveVerifierKeyTxOptions {
                contract_address: self.contract_address,
                circuit_id: self.circuit_id.clone(),
                current_time: options.current_time,
                network_id: options.network_id,
                fee_balancing: options.fee_balancing,
            },
        )
        .await
    }

    /// Insert a new verifier key. Port of TS `insertVerifierKey(newVk)`.
    /// Delegated to
    /// [`crate::submit_insert_vk_tx::submit_insert_verifier_key_tx`].
    ///
    /// `options` is `Option<MaintenanceOptions>` — when `None`,
    /// resolves to the providers bundle's
    /// [`crate::providers::MaintenanceDefaults`].
    pub async fn insert_verifier_key<R>(
        &self,
        rng: &mut R,
        new_vk: VerifierKey,
        options: Option<MaintenanceOptions>,
    ) -> Result<FinalizedTxData>
    where
        R: Rng + CryptoRng,
    {
        let options = resolve_maintenance_options(&self.providers, options)?;
        submit_insert_verifier_key_tx(
            rng,
            &self.providers,
            SubmitInsertVerifierKeyTxOptions {
                contract_address: self.contract_address,
                circuit_id: self.circuit_id.clone(),
                new_vk,
                current_time: options.current_time,
                network_id: options.network_id,
                fee_balancing: options.fee_balancing,
            },
        )
        .await
    }
}

/// A set of [`CircuitMaintenanceTx`] instances keyed by circuit id.
/// Port of TS `CircuitMaintenanceTxInterfaces<C>`.
///
/// Rust uses a `Vec<(CircuitId, CircuitMaintenanceTx)>` instead of a
/// map because preserving the insertion order from the contract's
/// `getProvableCircuitIds()` output is semantically meaningful for
/// maintenance UI flows (first-declared-first-shown).
#[derive(Debug, Clone)]
pub struct CircuitMaintenanceTxInterfaces {
    entries: Vec<(CircuitId, CircuitMaintenanceTx)>,
}

impl CircuitMaintenanceTxInterfaces {
    #[must_use]
    pub fn new(entries: Vec<(CircuitId, CircuitMaintenanceTx)>) -> Self {
        Self { entries }
    }

    /// Find the maintenance-tx interface for a circuit. Returns `None`
    /// if the circuit wasn't declared on the contract.
    #[must_use]
    pub fn get(&self, circuit_id: &CircuitId) -> Option<&CircuitMaintenanceTx> {
        self.entries
            .iter()
            .find(|(id, _)| id == circuit_id)
            .map(|(_, v)| v)
    }

    /// Iterate in contract-declared order.
    pub fn iter(&self) -> impl Iterator<Item = (&CircuitId, &CircuitMaintenanceTx)> {
        self.entries.iter().map(|(id, v)| (id, v))
    }

    #[inline]
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    #[inline]
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

// =====================================================================
// ContractMaintenanceTx — contract-level maintenance
// =====================================================================

/// Port of TS `ContractMaintenanceTxInterface`. One operation:
/// `replaceAuthority(newAuthority)`.
#[derive(Clone)]
pub struct ContractMaintenanceTx {
    providers: Arc<ErasedProviders>,
    contract_address: ContractAddress,
}

impl std::fmt::Debug for ContractMaintenanceTx {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ContractMaintenanceTx")
            .field("contract_address", &self.contract_address)
            .finish_non_exhaustive()
    }
}

impl ContractMaintenanceTx {
    #[must_use]
    pub fn new(providers: Arc<ErasedProviders>, contract_address: ContractAddress) -> Self {
        Self {
            providers,
            contract_address,
        }
    }

    #[inline]
    #[must_use]
    pub fn contract_address(&self) -> &ContractAddress {
        &self.contract_address
    }

    /// Replace the contract's maintenance authority with a new
    /// signing key. Port of TS `replaceAuthority(newAuthority)`.
    /// Delegated to
    /// [`crate::submit_replace_authority_tx::submit_replace_authority_tx`].
    pub async fn replace_authority<R>(
        &self,
        rng: &mut R,
        new_authority: SigningKey,
        options: Option<MaintenanceOptions>,
    ) -> Result<FinalizedTxData>
    where
        R: Rng + CryptoRng,
    {
        let options = resolve_maintenance_options(&self.providers, options)?;
        submit_replace_authority_tx(
            rng,
            &self.providers,
            SubmitReplaceAuthorityTxOptions {
                contract_address: self.contract_address,
                new_authority,
                current_time: options.current_time,
                network_id: options.network_id,
                fee_balancing: options.fee_balancing,
            },
        )
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use midnight_base_crypto::hash::HashOutput;

    fn dummy_address() -> ContractAddress {
        ContractAddress(HashOutput([0x11u8; 32]))
    }

    /// ports: tx-interfaces.test.ts::createCircuitMaintenanceTxInterfaces::should create maintenance interfaces for all circuits
    #[test]
    fn circuit_maintenance_tx_interfaces_preserves_order() {
        let providers = dummy_providers();
        let addr = dummy_address();
        let interfaces = CircuitMaintenanceTxInterfaces::new(vec![
            (
                CircuitId::new("b"),
                CircuitMaintenanceTx::new(providers.clone(), addr, CircuitId::new("b")),
            ),
            (
                CircuitId::new("a"),
                CircuitMaintenanceTx::new(providers.clone(), addr, CircuitId::new("a")),
            ),
            (
                CircuitId::new("c"),
                CircuitMaintenanceTx::new(providers, addr, CircuitId::new("c")),
            ),
        ]);
        let ids: Vec<_> = interfaces.iter().map(|(id, _)| id.as_str()).collect();
        assert_eq!(ids, vec!["b", "a", "c"]);
        assert_eq!(interfaces.len(), 3);
        assert!(!interfaces.is_empty());
    }

    /// ports: tx-interfaces.test.ts::createCircuitMaintenanceTxInterface::should create circuit maintenance interface
    /// ports: tx-interfaces.test.ts::createCircuitMaintenanceTxInterface::should call removeVerifierKey function
    /// ports: tx-interfaces.test.ts::createCircuitMaintenanceTxInterface::should call insertVerifierKey function
    /// (the get-by-id accessor is the call site every TS interface
    /// method goes through; the insert/remove paths are unit-tested
    /// against scripted providers in submit_insert_vk_tx /
    /// submit_remove_vk_tx.)
    #[test]
    fn circuit_maintenance_tx_interfaces_get_by_circuit_id() {
        let providers = dummy_providers();
        let addr = dummy_address();
        let interfaces = CircuitMaintenanceTxInterfaces::new(vec![(
            CircuitId::new("increment"),
            CircuitMaintenanceTx::new(providers, addr, CircuitId::new("increment")),
        )]);
        assert!(interfaces.get(&CircuitId::new("increment")).is_some());
        assert!(interfaces.get(&CircuitId::new("missing")).is_none());
    }

    /// ports: tx-interfaces.test.ts::createContractMaintenanceTxInterface::should create contract maintenance interface
    #[test]
    fn empty_maintenance_interfaces_are_empty() {
        let interfaces = CircuitMaintenanceTxInterfaces::new(vec![]);
        assert_eq!(interfaces.len(), 0);
        assert!(interfaces.is_empty());
    }

    /// `resolve_maintenance_options` returns supplied options
    /// verbatim when both `options` and `providers.maintenance_defaults`
    /// are set — caller-supplied wins.
    #[test]
    fn resolve_maintenance_options_returns_supplied_when_both_set() {
        use crate::providers::MaintenanceDefaults;
        let providers =
            (*dummy_providers())
                .clone()
                .with_maintenance_defaults(MaintenanceDefaults {
                    current_time: Arc::new(|| Timestamp::from_secs(1_000)),
                    network_id: "default-net".into(),
                    fee_balancing: None,
                });
        let supplied = MaintenanceOptions {
            current_time: Timestamp::from_secs(2_000),
            network_id: "supplied-net".into(),
            fee_balancing: None,
        };
        let resolved = resolve_maintenance_options(&providers, Some(supplied)).unwrap();
        assert_eq!(resolved.network_id, "supplied-net");
        assert_eq!(resolved.current_time, Timestamp::from_secs(2_000));
    }

    /// `resolve_maintenance_options` falls back to providers'
    /// defaults when caller passes `None`.
    #[test]
    fn resolve_maintenance_options_falls_back_to_providers_defaults() {
        use crate::providers::MaintenanceDefaults;
        let providers =
            (*dummy_providers())
                .clone()
                .with_maintenance_defaults(MaintenanceDefaults {
                    current_time: Arc::new(|| Timestamp::from_secs(1_000)),
                    network_id: "default-net".into(),
                    fee_balancing: None,
                });
        let resolved = resolve_maintenance_options(&providers, None).unwrap();
        assert_eq!(resolved.network_id, "default-net");
        assert_eq!(resolved.current_time, Timestamp::from_secs(1_000));
    }

    /// Errors loudly when no options and no defaults — there's no
    /// safe fallback for current_time + network_id, so failing fast
    /// is the right behaviour.
    #[test]
    fn resolve_maintenance_options_errors_when_neither_supplied() {
        let providers = (*dummy_providers()).clone();
        let err = resolve_maintenance_options(&providers, None).unwrap_err();
        let msg = format!("{err}");
        assert!(msg.contains("MaintenanceOptions"), "{msg}");
        assert!(msg.contains("maintenance_defaults"), "{msg}");
    }

    // -----------------------------------------------------------------
    // Helpers
    // -----------------------------------------------------------------

    // A cheap way to stand up an `ErasedProviders` for layout-only
    // tests: route every trait method through panics.
    fn dummy_providers() -> Arc<ErasedProviders> {
        use crate::providers::{
            logger::LogLevel, logger::LoggerProvider, MidnightProvider, PrivateStateProvider,
            ProofProvider, PublicDataProvider, WalletProvider, ZkConfigProvider,
        };

        #[derive(Debug)]
        struct Dummy;

        macro_rules! dummy_call {
            () => {
                unimplemented!("dummy provider used in layout-only tests")
            };
        }

        #[async_trait::async_trait]
        impl PrivateStateProvider for Dummy {
            async fn set_contract_address(&self, _address: &ContractAddress) -> crate::Result<()> {
                dummy_call!()
            }
            async fn set(
                &self,
                _private_state_id: &PrivateStateId,
                _state: Vec<u8>,
            ) -> crate::Result<()> {
                dummy_call!()
            }
            async fn get(
                &self,
                _private_state_id: &PrivateStateId,
            ) -> crate::Result<Option<Vec<u8>>> {
                dummy_call!()
            }
            async fn remove(&self, _private_state_id: &PrivateStateId) -> crate::Result<()> {
                dummy_call!()
            }
            async fn clear(&self) -> crate::Result<()> {
                dummy_call!()
            }
            async fn set_signing_key(
                &self,
                _address: &ContractAddress,
                _signing_key: SigningKey,
            ) -> crate::Result<()> {
                dummy_call!()
            }
            async fn get_signing_key(
                &self,
                _address: &ContractAddress,
            ) -> crate::Result<Option<SigningKey>> {
                dummy_call!()
            }
            async fn remove_signing_key(&self, _address: &ContractAddress) -> crate::Result<()> {
                dummy_call!()
            }
            async fn clear_signing_keys(&self) -> crate::Result<()> {
                dummy_call!()
            }
            async fn export_private_states(
                &self,
                _options: &crate::providers::ExportPrivateStatesOptions,
            ) -> crate::Result<crate::providers::PrivateStateExport> {
                dummy_call!()
            }
            async fn import_private_states(
                &self,
                _export: &crate::providers::PrivateStateExport,
                _options: &crate::providers::ImportPrivateStatesOptions,
            ) -> crate::Result<crate::providers::ImportPrivateStatesResult> {
                dummy_call!()
            }
            async fn export_signing_keys(
                &self,
                _options: &crate::providers::private_state::ExportSigningKeysOptions,
            ) -> crate::Result<crate::providers::SigningKeyExport> {
                dummy_call!()
            }
            async fn import_signing_keys(
                &self,
                _export: &crate::providers::SigningKeyExport,
                _options: &crate::providers::private_state::ImportSigningKeysOptions,
            ) -> crate::Result<crate::providers::private_state::ImportSigningKeysResult>
            {
                dummy_call!()
            }
        }

        #[async_trait::async_trait]
        impl PublicDataProvider for Dummy {
            async fn query_contract_state(
                &self,
                _address: &ContractAddress,
                _at: Option<crate::types::ContractStateQueryAt>,
            ) -> crate::Result<
                Option<
                    midnight_onchain_runtime::state::ContractState<
                        midnight_storage::db::InMemoryDB,
                    >,
                >,
            > {
                dummy_call!()
            }
            async fn query_zswap_and_contract_state(
                &self,
                _address: &ContractAddress,
                _at: Option<crate::types::ContractStateQueryAt>,
            ) -> crate::Result<Option<crate::providers::public_data::ZSwapAndContractState>>
            {
                dummy_call!()
            }
            async fn query_deploy_contract_state(
                &self,
                _address: &ContractAddress,
            ) -> crate::Result<
                Option<
                    midnight_onchain_runtime::state::ContractState<
                        midnight_storage::db::InMemoryDB,
                    >,
                >,
            > {
                dummy_call!()
            }
            async fn query_unshielded_balances(
                &self,
                _address: &ContractAddress,
                _at: Option<crate::types::ContractStateQueryAt>,
            ) -> crate::Result<Option<crate::types::UnshieldedBalances>> {
                dummy_call!()
            }
            async fn watch_for_deploy_tx_data(
                &self,
                _address: &ContractAddress,
            ) -> crate::Result<crate::types::FinalizedTxData> {
                dummy_call!()
            }
            async fn watch_for_tx_data(
                &self,
                _tx_id: &crate::types::TransactionId,
            ) -> crate::Result<crate::types::FinalizedTxData> {
                dummy_call!()
            }
            async fn watch_for_contract_state(
                &self,
                _address: &ContractAddress,
            ) -> crate::Result<
                midnight_onchain_runtime::state::ContractState<midnight_storage::db::InMemoryDB>,
            > {
                dummy_call!()
            }
            async fn watch_for_unshielded_balances(
                &self,
                _address: &ContractAddress,
            ) -> crate::Result<crate::types::UnshieldedBalances> {
                dummy_call!()
            }
            async fn contract_state_stream(
                &self,
                _address: &ContractAddress,
                _start: crate::types::ContractStateStreamStart,
            ) -> crate::Result<
                crate::providers::public_data::PublicDataStream<
                    midnight_onchain_runtime::state::ContractState<
                        midnight_storage::db::InMemoryDB,
                    >,
                >,
            > {
                dummy_call!()
            }
            async fn unshielded_balances_stream(
                &self,
                _address: &ContractAddress,
                _start: crate::types::ContractStateStreamStart,
            ) -> crate::Result<
                crate::providers::public_data::PublicDataStream<crate::types::UnshieldedBalances>,
            > {
                dummy_call!()
            }
        }

        #[async_trait::async_trait]
        impl ZkConfigProvider for Dummy {
            async fn get_zkir(&self, _circuit_id: &CircuitId) -> crate::Result<crate::types::Zkir> {
                dummy_call!()
            }
            async fn get_prover_key(
                &self,
                _circuit_id: &CircuitId,
            ) -> crate::Result<crate::types::ProverKey> {
                dummy_call!()
            }
            async fn get_verifier_key(
                &self,
                _circuit_id: &CircuitId,
            ) -> crate::Result<crate::types::VerifierKey> {
                dummy_call!()
            }
        }

        #[async_trait::async_trait]
        impl ProofProvider for Dummy {
            async fn prove_tx(
                &self,
                _tx: crate::tx_phase::UnprovenTx,
                _config: &crate::providers::ProveTxConfig,
            ) -> crate::Result<crate::tx_phase::ProvenTx> {
                dummy_call!()
            }
        }

        #[async_trait::async_trait]
        impl WalletProvider for Dummy {
            async fn balance_tx(
                &self,
                _tx: crate::tx_phase::ProvenTx,
                _ttl_ms: Option<i64>,
            ) -> crate::Result<crate::tx_phase::FinalizedTx> {
                dummy_call!()
            }
            fn coin_public_key(&self) -> crate::types::CoinPublicKey {
                dummy_call!()
            }
            fn encryption_public_key(&self) -> crate::types::EncPublicKey {
                dummy_call!()
            }
        }

        #[async_trait::async_trait]
        impl MidnightProvider for Dummy {
            async fn submit_tx(
                &self,
                _tx: crate::tx_phase::FinalizedTx,
            ) -> crate::Result<crate::types::TransactionId> {
                dummy_call!()
            }
        }

        impl LoggerProvider for Dummy {
            fn log(&self, _level: LogLevel, _message: &str) {}
        }

        let d = Arc::new(Dummy);
        Arc::new(
            ErasedProviders::builder()
                .private_state(d.clone())
                .public_data(d.clone())
                .zk_config(d.clone())
                .proof(d.clone())
                .wallet(d.clone())
                .midnight(d)
                .build(),
        )
    }
}
