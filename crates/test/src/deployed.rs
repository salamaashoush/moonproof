//! Type-erased handle to a deployed contract + the user-facing
//! [`Deployed<C>`] wrapper.

use std::marker::PhantomData;
use std::sync::Arc;

use async_trait::async_trait;

use crate::cheats::{ExpectedRevert, TestSnapshot};
use crate::contract::Contract;
use crate::error::{Result, TestError};
use crate::signer::Signer;
use crate::types::{ContractAddress, ContractState, InMemoryDB, RuntimeValue};
use moonproof_runtime::IrExecutable;

/// Internal: type-erased per-contract operations the backend exposes.
/// Each backend (`SandboxBackend`, `SimulatorBackend`) constructs its
/// own concrete impl per deployed contract; the user's `Deployed<C>`
/// only ever sees the trait object.
///
/// `call` returns the circuit's typed return value as a
/// [`RuntimeValue`] — the codegen-emitted `impl_calls!` methods
/// `try_from(...)` it into the typed `R`.
#[async_trait]
pub(crate) trait ErasedHandle: Send + Sync {
    fn address(&self) -> ContractAddress;
    async fn call(
        &self,
        circuit: &str,
        args: RuntimeValue,
        signer: &Signer,
    ) -> ::anyhow::Result<RuntimeValue>;
    async fn fetch_state(&self) -> ::anyhow::Result<ContractState<InMemoryDB>>;
    /// Cheat: set the block timestamp for subsequent calls. Simulator
    /// backends actually advance the in-memory clock; sandbox returns
    /// an error (the chain produces blocks in real wall-clock time).
    async fn warp_to_secs(&self, secs: u64) -> ::anyhow::Result<()>;
    /// Cheat: capture the current backend state as an opaque
    /// snapshot. Simulator backends return a real handle; sandbox
    /// returns an error (the chain has no rewind primitive).
    async fn snapshot(&self) -> ::anyhow::Result<TestSnapshot>;
    /// Cheat: restore from a [`TestSnapshot`] previously returned by
    /// [`Self::snapshot`]. Errors if the snapshot was made against a
    /// different backend or contract.
    async fn revert_to(&self, snap: TestSnapshot) -> ::anyhow::Result<()>;
}

/// User-facing handle returned by [`crate::TestContext::deploy`].
/// Stores the latest on-chain state snapshot so [`Self::ledger`]
/// returns synchronously; mutated on every [`Self::call_named`] when
/// the call lands.
pub struct Deployed<C: Contract> {
    inner: Arc<dyn ErasedHandle>,
    executable: Arc<IrExecutable<C::Witnesses>>,
    state: ContractState<InMemoryDB>,
    active_signer: Signer,
    expect_revert_guard: Option<ExpectedRevert>,
    _phantom: PhantomData<fn() -> C>,
}

impl<C: Contract> Deployed<C> {
    #[cfg_attr(not(feature = "sandbox"), allow(dead_code))]
    pub(crate) fn new(
        inner: Arc<dyn ErasedHandle>,
        executable: Arc<IrExecutable<C::Witnesses>>,
        initial_state: ContractState<InMemoryDB>,
        signer: Signer,
    ) -> Self {
        Self {
            inner,
            executable,
            state: initial_state,
            active_signer: signer,
            expect_revert_guard: None,
            _phantom: PhantomData,
        }
    }

    /// Address this contract was deployed at.
    #[must_use]
    pub fn address(&self) -> ContractAddress {
        self.inner.address()
    }

    /// Borrow the typed ledger view backed by the latest state
    /// snapshot. Cheap — just delegates to the codegen-emitted
    /// `ledger(state, executable)`.
    #[must_use]
    pub fn ledger(&self) -> C::Ledger<'_> {
        C::ledger(&self.state, self.executable.clone())
    }

    /// Override the signer for subsequent calls. Returns `&mut self`
    /// for chaining: `counter.with_signer(alice).increment().await`.
    pub fn with_signer(&mut self, signer: Signer) -> &mut Self {
        self.active_signer = signer;
        self
    }

    /// Active signer.
    #[must_use]
    pub fn signer(&self) -> &Signer {
        &self.active_signer
    }

    /// Arm the next call to assert that it must revert. Mirrors
    /// Foundry's `vm.expectRevert`. The guard is consumed on the next
    /// [`Self::call_named`] regardless of outcome.
    pub fn expect_revert(&mut self, matcher: ExpectedRevert) -> &mut Self {
        self.expect_revert_guard = Some(matcher);
        self
    }

    /// Cheat: set the block timestamp seen by subsequent calls.
    /// Affects circuits that read `tblock`. Simulator-only — the
    /// sandbox backend errors because chain time advances in real
    /// wall-clock as blocks are produced.
    pub async fn warp_to_secs(&self, secs: u64) -> Result<()> {
        self.inner
            .warp_to_secs(secs)
            .await
            .map_err(|source| TestError::Call {
                contract: C::NAME,
                circuit: "<warp>".to_owned(),
                source,
            })
    }

    /// Cheat: run `scenario` `cfg.runs` times, each iteration
    /// seeded deterministically from `cfg.base_seed`. Snapshots
    /// state once up front; reverts to the baseline before each
    /// iteration so iterations don't bleed state. Returns a
    /// [`crate::FuzzReport`] aggregating every iteration's outcome
    /// (errors do not stop the fuzz — every run executes so the
    /// report shows the full failure shape; reproduce a failing run
    /// via `outcome.seed`). Simulator-only.
    #[cfg(feature = "simulator")]
    pub async fn fuzz<F>(
        &mut self,
        cfg: crate::FuzzConfig,
        mut scenario: F,
    ) -> Result<crate::FuzzReport>
    where
        F: for<'a> FnMut(
            &'a mut Deployed<C>,
            &'a mut rand::rngs::StdRng,
        )
            -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<()>> + 'a>>,
    {
        use rand::SeedableRng;
        let baseline = self.snapshot().await?;
        let mut report = crate::FuzzReport {
            runs: cfg.runs,
            outcomes: Vec::with_capacity(cfg.runs),
        };
        for iteration in 0..cfg.runs {
            let seed = cfg.base_seed.wrapping_add(iteration as u64);
            let mut rng = rand::rngs::StdRng::seed_from_u64(seed);
            self.revert_to(baseline.clone()).await?;
            let outcome = scenario(self, &mut rng).await;
            report.outcomes.push(crate::FuzzOutcome {
                seed,
                iteration,
                error: outcome.err().map(|e| format!("{e}")),
            });
        }
        // Leave handle at baseline so post-fuzz code sees a clean
        // pre-iteration state.
        self.revert_to(baseline).await?;
        Ok(report)
    }

    /// Cheat: capture the current backend state as a [`TestSnapshot`].
    /// Pair with [`Self::revert_to`] to bracket a destructive
    /// subsequence. Simulator-only — sandbox errors.
    pub async fn snapshot(&self) -> Result<TestSnapshot> {
        self.inner
            .snapshot()
            .await
            .map_err(|source| TestError::Call {
                contract: C::NAME,
                circuit: "<snapshot>".to_owned(),
                source,
            })
    }

    /// Cheat: restore from a [`TestSnapshot`] previously returned by
    /// [`Self::snapshot`]. Re-fetches the cached state on success so
    /// subsequent [`Self::ledger`] calls see the restored shape.
    pub async fn revert_to(&mut self, snap: TestSnapshot) -> Result<()> {
        self.inner
            .revert_to(snap)
            .await
            .map_err(|source| TestError::Call {
                contract: C::NAME,
                circuit: "<revert_to>".to_owned(),
                source,
            })?;
        self.refresh().await
    }

    /// Re-fetch state from the backend. Useful when the test wants to
    /// observe state evolution without going through a call (e.g. an
    /// off-band tx submitted directly).
    pub async fn refresh(&mut self) -> Result<()> {
        let addr = self.address();
        let state = self
            .inner
            .fetch_state()
            .await
            .map_err(|source| TestError::ReadState {
                address: format!("{addr:?}"),
                source,
            })?;
        self.state = state;
        Ok(())
    }

    /// Type-erased circuit invocation — the bottom of the dispatch
    /// stack the codegen-emitted typed methods bottom out into. Most
    /// test code never names this directly; the codegen-emitted
    /// `counter.increment()` calls it under the hood.
    ///
    /// On success, updates the cached state snapshot and returns the
    /// circuit's typed return value as a [`RuntimeValue`]. Honours an
    /// armed [`Self::expect_revert`] guard — when the call errors
    /// matching the guard, returns `Ok(RuntimeValue::Null)`.
    pub async fn call_named(
        &mut self,
        circuit: &'static str,
        args: RuntimeValue,
    ) -> Result<RuntimeValue> {
        let guard = self.expect_revert_guard.take();
        let outcome = self.inner.call(circuit, args, &self.active_signer).await;

        match (outcome, guard) {
            (Ok(value), None) => {
                let addr = self.address();
                let new_state =
                    self.inner
                        .fetch_state()
                        .await
                        .map_err(|source| TestError::ReadState {
                            address: format!("{addr:?}"),
                            source,
                        })?;
                self.state = new_state;
                Ok(value)
            }
            (Ok(_), Some(matcher)) => Err(TestError::UnexpectedSuccess {
                matcher: matcher.to_string(),
            }),
            (Err(e), None) => Err(TestError::Call {
                contract: C::NAME,
                circuit: circuit.to_owned(),
                source: e,
            }),
            (Err(e), Some(matcher)) => {
                let actual = format!("{e:#}");
                if matcher.matches(&actual) {
                    Ok(RuntimeValue::Null)
                } else {
                    Err(TestError::RevertMismatch {
                        matcher: matcher.to_string(),
                        actual,
                    })
                }
            }
        }
    }
}
