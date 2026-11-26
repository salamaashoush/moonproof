//! Simulator-backed test runtime — layer 2.
//!
//! Wraps [`moonproof_simulator::CircuitSimulator`] per deployed
//! contract. No docker, no proving, no network. Each test gets its
//! own simulator instance per contract; state mutates in place on
//! every call.
//!
//! Trade-offs vs [`crate::sandbox::SandboxRuntime`]:
//! - Layer-2 only — does NOT exercise tx assembly, fee balancing,
//!   indexer roundtrip, or proof generation. Use the sandbox layer
//!   for "is this contract really deployable".
//! - Multi-signer maps signer derivation indices to distinct
//!   `CoinPublicKey`s via a deterministic byte pattern. Good enough
//!   for circuits that branch on caller identity; not a real BIP44
//!   derivation.
//! - `expect_revert` rolls the simulator back to the pre-call
//!   snapshot on a matching revert (already implemented in
//!   `CircuitSimulator::expect_revert`).

use std::marker::PhantomData;
use std::sync::Arc;

use anyhow::{anyhow, Context};
use async_trait::async_trait;
use moonproof_contracts::types::ContractAddress as MidnightContractAddress;
use moonproof_runtime::runtime_ir::RuntimeValue;
use moonproof_runtime::IrExecutable;
use moonproof_simulator::CircuitSimulator;
use tokio::sync::Mutex;

use crate::contract::Contract as TestContract;
use crate::deployed::ErasedHandle;
use crate::error::{Result, TestError};
use crate::signer::Signer;
use crate::types::{ContractState, InMemoryDB};

/// Layer-2 backend runtime. Stateless at the runtime level — each
/// deploy spawns a fresh `CircuitSimulator`.
#[derive(Clone, Default)]
pub(crate) struct SimulatorRuntime;

impl SimulatorRuntime {
    pub fn new() -> Self {
        Self
    }

    pub async fn deploy<C: TestContract>(
        &self,
        executable: Arc<IrExecutable<C::Witnesses>>,
        ctor_args: RuntimeValue,
        signer: &Signer,
    ) -> Result<(Arc<dyn ErasedHandle>, ContractState<InMemoryDB>)>
    where
        C::Witnesses: Clone,
    {
        let sim = CircuitSimulator::deploy(executable.clone(), ctor_args)
            .await
            .with_context(|| format!("simulator deploy `{}`", C::NAME))
            .map_err(|e| TestError::Deploy {
                contract: C::NAME,
                source: e,
            })?;
        let sim = sim.with_coin_public_key(coin_pk_for_signer(signer));

        let address = *sim.contract_address();
        let initial_state = sim.contract_state().clone();

        let handle: Arc<dyn ErasedHandle> = Arc::new(SimulatorHandle::<C> {
            sim: Arc::new(Mutex::new(sim)),
            address,
            _phantom: PhantomData,
        });
        Ok((handle, initial_state))
    }
}

struct SimulatorHandle<C: TestContract> {
    sim: Arc<Mutex<CircuitSimulator<C::Witnesses>>>,
    address: MidnightContractAddress,
    _phantom: PhantomData<fn() -> C>,
}

#[async_trait]
impl<C: TestContract> ErasedHandle for SimulatorHandle<C> {
    fn address(&self) -> MidnightContractAddress {
        self.address
    }

    async fn call(
        &self,
        circuit: &str,
        args: RuntimeValue,
        signer: &Signer,
    ) -> ::anyhow::Result<RuntimeValue> {
        let mut sim = self.sim.lock().await;
        sim.prank(coin_pk_for_signer(signer));
        let outcome = sim
            .call(circuit, args)
            .await
            .map_err(|e| anyhow!("simulator call `{}::{circuit}`: {e}", C::NAME))?;
        Ok(outcome.result)
    }

    async fn fetch_state(&self) -> ::anyhow::Result<ContractState<InMemoryDB>> {
        Ok(self.sim.lock().await.contract_state().clone())
    }

    async fn warp_to_secs(&self, secs: u64) -> ::anyhow::Result<()> {
        let ts = moonproof_ledger::base_crypto::time::Timestamp::from_secs(secs);
        self.sim.lock().await.warp(ts);
        Ok(())
    }

    async fn snapshot(&self) -> ::anyhow::Result<crate::cheats::TestSnapshot> {
        let snap = self.sim.lock().await.snapshot();
        Ok(crate::cheats::TestSnapshot::new("simulator", snap))
    }

    async fn revert_to(
        &self,
        snap: crate::cheats::TestSnapshot,
    ) -> ::anyhow::Result<()> {
        let inner = snap
            .downcast::<moonproof_simulator::cheats::Snapshot>()
            .ok_or_else(|| {
                anyhow!(
                    "revert_to: snapshot was taken on backend `{}`, can't restore it on the simulator backend",
                    snap.label()
                )
            })?;
        self.sim.lock().await.revert_to(inner.clone());
        Ok(())
    }
}

/// Derive a deterministic `CoinPublicKey` from a signer's HD
/// derivation index. Real BIP44 derivation lands when the simulator
/// gains real key plumbing; for now this just gives circuits that
/// branch on caller identity distinct values per signer.
fn coin_pk_for_signer(signer: &Signer) -> moonproof_contracts::types::CoinPublicKey {
    let idx = signer.derivation_index();
    let mut bytes = [0u8; 32];
    bytes[0] = 0xa0u8.saturating_add(idx.to_le_bytes()[0]);
    moonproof_contracts::types::CoinPublicKey(bytes)
}
