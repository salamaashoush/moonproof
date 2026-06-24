//! Sandbox-backed test runtime.
//!
//! Owns the bring-up of the docker harness, per-signer wallet
//! derivation + first-use funding from alice, the per-process
//! verifier-key cache, and the synthesis of [`moonproof_dapp::Session`]
//! + provider bundles consumed by [`moonproof_contracts::deploy_contract`]
//! + [`moonproof_contracts::ContractCalls::call`].
//!
//! ## Active optimizations
//!
//! - Skips the docker proof-server container — the in-process
//!   `ProverEngine` does the work. See
//!   `SandboxBuilder::without_proof_server()`.
//! - Warm-cache via `docker commit`: after the cold bring-up + alice
//!   funding + dust accrual, commits indexer + node containers to
//!   `moonproof-warm/{node,indexer}:<key>` tags. Subsequent sessions
//!   boot from those tags + skip dust wait. See
//!   `SandboxBuilder::try_warm_cache_auto()`.
//! - First-block poll at 500 ms — sub-second reaction once block
//!   production starts (block cadence itself is 6 s, hardcoded in
//!   midnight-node's runtime SLOT_DURATION).
//! - Per-signer wallet locks (this module): distinct signers'
//!   deploys/calls run in parallel; same-signer ops serialize for
//!   nonce ordering.
//!
//! Block production at 6 s SLOT_DURATION (Aura, hardcoded in
//! midnight-node `runtime/src/lib.rs:294`) is the floor of what's
//! achievable without forking the node runtime.

mod funding;
mod key_cache;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use anyhow::{anyhow, Context};
use async_trait::async_trait;
use moonproof_contracts::providers::ErasedProviders;
use moonproof_contracts::types::ContractAddress as MidnightContractAddress;
use moonproof_contracts::{
    deploy_contract, query_full, Contract as RuntimeContract, DeployOptions,
};
use moonproof_dapp::{NetworkConfig, NetworkId, Session, WalletSessionBuilder};
use moonproof_harness::sandbox::{Sandbox, SandboxBuilder};
use moonproof_runtime::runtime_ir::RuntimeValue;
use moonproof_runtime::IrExecutable;
use moonproof_wallet::{
    fetch_chain_parameters,
    session::{wait_for_dust_balance, WalletSession},
};
use parking_lot::RwLock;
use rand::rngs::OsRng;
use tokio::sync::{Mutex, OnceCell};

use crate::contract::Contract as TestContract;
use crate::deployed::ErasedHandle;
use crate::error::{Result, TestError};
use crate::signer::Signer;
use crate::types::{ContractState, InMemoryDB};

use self::funding::{derive_signer_wallet, fund_signer, FundedSigner};
use self::key_cache::VerifierKeyCache;

/// Marker fed into [`SandboxBuilder::try_warm_cache_auto`]. Combined
/// with the resolved spec's image refs to derive the actual cache
/// key. Bump when chain-config tweaks (genesis, env vars) change in
/// a way that would invalidate a snapshot — image-ref bumps
/// auto-invalidate without touching this constant.
const WARM_CACHE_MARKER: &str = "moonproof-test-v1-default-undeployed";

/// Backend runtime for sandbox-layer tests. Cheap to clone — internal
/// state is `Arc`-shared.
#[derive(Clone)]
pub(crate) struct SandboxRuntime {
    inner: Arc<RuntimeShared>,
}

struct RuntimeShared {
    bring_up: OnceCell<Arc<RuntimeInner>>,
    project_root: PathBuf,
    key_cache: VerifierKeyCache,
    /// Per-signer wallet lock. Acquired before any deploy/call from
    /// that signer so wallet UTXO state advances sequentially within
    /// the process. Replaces the old single global `chain_lock` —
    /// deploy/call ops from DISTINCT signers run in parallel
    /// (the chain itself serializes via tx ordering; the only intra-
    /// process concern is two builders racing on the same UTXO set).
    /// Funding (alice → bob) acquires alice's lock first, then bob's.
    signer_locks: parking_lot::RwLock<HashMap<u32, Arc<Mutex<()>>>>,
    /// Per-signer-derivation-index cached funded session. Index 0 ==
    /// genesis (alice); higher indices are funded from alice on first
    /// acquire.
    signer_sessions: RwLock<HashMap<u32, Arc<FundedSigner>>>,
}

struct RuntimeInner {
    /// Held for Drop — bollard tears down the container set when the
    /// process exits. UUID-suffixed naming makes parallel test
    /// processes safe. `None` when the runtime is reusing an external
    /// sandbox supplied via env (the `moonproof test --integration`
    /// path); then teardown is the CLI's responsibility.
    #[allow(dead_code)]
    sandbox: Option<Sandbox>,
    network: NetworkConfig,
    /// Genesis-funded wallet (alice). Other signers are funded from
    /// this on first request.
    genesis_session: Arc<WalletSession>,
}

impl SandboxRuntime {
    /// Construct an idle runtime — no docker until the first
    /// `deploy` / `call` triggers `inner()`.
    pub fn new(project_root: PathBuf) -> Self {
        Self {
            inner: Arc::new(RuntimeShared {
                bring_up: OnceCell::new(),
                project_root,
                key_cache: VerifierKeyCache::default(),
                signer_locks: parking_lot::RwLock::new(HashMap::new()),
                signer_sessions: RwLock::new(HashMap::new()),
            }),
        }
    }

    /// Lazily bring up the shared sandbox + alice's wallet. Subsequent
    /// calls reuse the cached state.
    ///
    /// If the env vars `MOONPROOF_NODE_URL`, `MOONPROOF_INDEXER_URL`,
    /// `MOONPROOF_PROOF_SERVER_URL` are set, skips the docker spin-up
    /// and uses those endpoints instead. Lets `moonproof test
    /// --integration` spin one shared sandbox at the CLI layer + have
    /// every test process reuse it via env, instead of every process
    /// spawning its own.
    async fn inner(&self) -> Result<Arc<RuntimeInner>> {
        self.inner
            .bring_up
            .get_or_try_init(|| async {
                let (sandbox_holder, network, warm_started) = match external_sandbox_from_env() {
                    Some(net) => (None, net, false),
                    None => {
                        // Skip the docker proof-server container —
                        // moonproof-test uses an in-process prover
                        // (`InProcessProofProvider` via
                        // `moonproof_prover::ProverEngine`) for every
                        // call. The container is wasted weight: ~5 s
                        // start + ~200 MB RAM. `proof_server_url` on
                        // the network stays `None`; consumers fall
                        // back to in-process prover automatically.
                        //
                        // Warm-cache: after the first cold cycle
                        // (alice funding + dust accrual ~30 s), the
                        // sandbox commits its post-funding state to
                        // `moonproof-warm/{node,indexer}:<KEY>`.
                        // `try_warm_cache(KEY)` boots from those
                        // tags on subsequent runs — alice's wallet
                        // already has dust, no wait needed. NOTE:
                        // we don't use `with_in_memory_storage()`
                        // here because docker commit can't capture
                        // `:memory:` SQLite state.
                        let builder = SandboxBuilder::new()
                            .without_proof_server()
                            .try_warm_cache_auto(WARM_CACHE_MARKER);
                        let sandbox = Sandbox::start_with(builder)
                            .await
                            .context("starting docker sandbox")
                            .map_err(|e| TestError::SandboxSetup(format!("{e:#}")))?;
                        let warm = sandbox.was_warm_started();
                        let net = sandbox_network(&sandbox)
                            .map_err(|e| TestError::SandboxSetup(format!("{e:#}")))?;
                        (Some(sandbox), net, warm)
                    }
                };

                wait_for_indexer_block(&network.indexer_http)
                    .await
                    .map_err(|e| TestError::SandboxSetup(format!("{e:#}")))?;

                let (wallet_session, _initial) = WalletSessionBuilder::new()
                    .network(network.clone())
                    .genesis_test_wallet()
                    .build_and_sync()
                    .await
                    .context("derive genesis wallet + sync against sandbox")
                    .map_err(|e| TestError::SandboxSetup(format!("{e:#}")))?;

                // Warm path: alice's dust is already accrued (it's
                // baked into the warm-tagged image's filesystem
                // layer). Skip the 30 s wait. Cold path: do the wait
                // + after success commit the warm snapshot for
                // future runs.
                wait_for_dust_balance(&wallet_session, 1)
                    .await
                    .context("wait for dust to accrue on genesis wallet")
                    .map_err(|e| TestError::SandboxSetup(format!("{e:#}")))?;

                if !warm_started {
                    if let Some(s) = sandbox_holder.as_ref() {
                        // Best-effort warm commit. A failure here
                        // costs the next session 30 s; never abort
                        // the current bring-up over it.
                        if let Err(e) = s.commit_resolved_warm_snapshot().await {
                            tracing::warn!(
                                "warm-cache commit failed (subsequent runs will pay the full cold-start cost): {e:#}"
                            );
                        }
                    }
                }

                let genesis_session = Arc::new(wallet_session);

                // Pre-populate the signer cache with alice at index 0.
                self.inner.signer_sessions.write().insert(
                    0,
                    Arc::new(FundedSigner {
                        wallet: genesis_session.wallet.clone(),
                        session: genesis_session.clone(),
                    }),
                );

                Ok(Arc::new(RuntimeInner {
                    sandbox: sandbox_holder,
                    network,
                    genesis_session,
                }))
            })
            .await
            .cloned()
    }

    /// Acquire the per-signer wallet lock. Created on demand the first
    /// time a signer is touched.
    fn signer_lock(&self, idx: u32) -> Arc<Mutex<()>> {
        if let Some(l) = self.inner.signer_locks.read().get(&idx).cloned() {
            return l;
        }
        let mut g = self.inner.signer_locks.write();
        g.entry(idx)
            .or_insert_with(|| Arc::new(Mutex::new(())))
            .clone()
    }

    /// Build (or fetch from cache) the funded `WalletSession` bound
    /// to `signer`. Index 0 == alice (genesis); higher indices are
    /// funded by transferring NIGHT from alice on first acquire.
    /// Caller must hold the per-signer lock for `signer`.
    async fn signer_session_locked(
        &self,
        signer: &Signer,
        inner: &RuntimeInner,
    ) -> Result<Arc<FundedSigner>> {
        let idx = signer.derivation_index();
        // Drop the read guard before awaiting — parking_lot's
        // RwLockReadGuard isn't Send, and holding it across `.await`
        // would poison the future's Send bound.
        let cached = self.inner.signer_sessions.read().get(&idx).cloned();
        if let Some(s) = cached {
            return Ok(s);
        }

        // Non-genesis signer requested for the first time — derive +
        // fund + register dust + wait for accrual. Funding mutates
        // alice's UTXO state, so acquire alice's lock too.
        let alice_lock = self.signer_lock(0);
        let _alice_guard = alice_lock.lock().await;
        let recipient_wallet = derive_signer_wallet(signer, &inner.network)
            .map_err(|e| TestError::SandboxSetup(format!("{e:#}")))?;
        fund_signer(&inner.genesis_session, &recipient_wallet)
            .await
            .with_context(|| {
                format!("fund non-genesis signer `{}`", signer.name())
            })
            .map_err(|e| TestError::SandboxSetup(format!("{e:#}")))?;

        let recipient_session = Arc::new(WalletSession {
            network: inner.network.clone(),
            wallet: recipient_wallet.clone(),
            node: inner.genesis_session.node.clone(),
        });
        let funded = Arc::new(FundedSigner {
            wallet: recipient_wallet,
            session: recipient_session,
        });
        self.inner
            .signer_sessions
            .write()
            .insert(idx, funded.clone());
        Ok(funded)
    }

    /// Build a fresh `Session` snapshot for one deploy or call against
    /// the given signer. The session captures the latest synced facade
    /// state at acquire time.
    async fn session_snapshot(
        &self,
        funded: &FundedSigner,
    ) -> Result<Session> {
        let synced = moonproof_wallet::session::sync_wallet_fresh(&funded.session)
            .await
            .context("re-sync wallet")
            .map_err(|e| TestError::WalletSync(format!("{e:#}")))?;
        let cloned = clone_wallet_session(&funded.session);
        Ok(Session::wrap(cloned, synced))
    }

    /// Resolve the per-contract artifacts directory.
    fn contract_dir(&self, contract_name: &str) -> PathBuf {
        self.inner.project_root.join("managed").join(contract_name)
    }

    /// Deploy a contract on the shared sandbox + return a typed
    /// erased handle the caller wraps in `Deployed<C>`.
    pub async fn deploy<C: TestContract>(
        &self,
        executable: Arc<IrExecutable<C::Witnesses>>,
        ctor_args: RuntimeValue,
        signer: &Signer,
    ) -> Result<(Arc<dyn ErasedHandle>, ContractState<InMemoryDB>)> {
        let inner = self.inner().await?;
        // Per-signer lock — distinct signers can deploy concurrently;
        // same signer's deploys serialize for nonce ordering.
        let lock = self.signer_lock(signer.derivation_index());
        let _guard = lock.lock().await;

        let funded = self.signer_session_locked(signer, &inner).await?;
        let session = self.session_snapshot(&funded).await?;
        let contract_dir = self.contract_dir(C::NAME);
        let providers = session
            .providers(&contract_dir)
            .with_context(|| format!("build providers for `{}`", C::NAME))
            .map_err(|e| TestError::Deploy {
                contract: C::NAME,
                source: e,
            })?;

        let keys = self
            .inner
            .key_cache
            .get_or_load(C::NAME, C::PROVABLE_CIRCUITS, &providers)
            .await?;

        let executable_with_keys = attach_verifier_keys::<C>(executable, &keys);

        let block_ts = session.synced().chain_tip_ts();
        let ttl = moonproof_dapp::ttl_from(block_ts);
        let fee_balancing = moonproof_dapp::FeeBalancingConfig::new(
            session.synced().dust.clone(),
            session.inner().wallet.dust_secret_key(),
            block_ts,
            ttl,
        );
        let deploy_options = DeployOptions {
            constructor_args: ctor_args,
            initial_private_state: RuntimeValue::Null,
            signing_key: None,
            additional_coin_enc_public_key_mappings: None,
            current_time: block_ts,
            network_id: inner.network.network_id.to_string(),
            persistent_state: None,
            fee_balancing: Some(fee_balancing),
            register_circuits: None,
        };

        let mut rng = OsRng;
        let contract = deploy_contract(
            &mut rng,
            executable_with_keys.clone(),
            providers.clone(),
            deploy_options,
        )
        .await
        .with_context(|| format!("deploy `{}`", C::NAME))
        .map_err(|e| TestError::Deploy {
            contract: C::NAME,
            source: e,
        })?;

        let address = *contract.contract_address();
        let initial_state = query_full(providers.as_ref(), &address)
            .await
            .with_context(|| format!("read initial state of `{}`", C::NAME))
            .map_err(|e| TestError::ReadState {
                address: format!("{address:?}"),
                source: e,
            })?;

        let handle: Arc<dyn ErasedHandle> = Arc::new(SandboxHandle::<C> {
            runtime: self.clone(),
            contract: Arc::new(contract),
            providers,
            address,
            _phantom: std::marker::PhantomData,
        });
        let _ = executable_with_keys;

        Ok((handle, initial_state))
    }
}

/// Per-deployed-contract type-erased handle. Owns the typed
/// `Contract<W>` returned by `deploy_contract` so `call` reuses the
/// pre-wired `ContractCalls<W>` dispatcher.
struct SandboxHandle<C: TestContract> {
    runtime: SandboxRuntime,
    contract: Arc<RuntimeContract<C::Witnesses>>,
    providers: Arc<ErasedProviders>,
    address: MidnightContractAddress,
    _phantom: std::marker::PhantomData<fn() -> C>,
}

#[async_trait]
impl<C: TestContract> ErasedHandle for SandboxHandle<C> {
    fn address(&self) -> MidnightContractAddress {
        self.address
    }

    async fn call(
        &self,
        circuit: &str,
        args: RuntimeValue,
        signer: &Signer,
    ) -> ::anyhow::Result<RuntimeValue> {
        let inner = self.runtime.inner().await.map_err(|e| anyhow!("{e}"))?;
        // Per-signer lock — distinct signers' calls run in parallel;
        // same signer's calls serialize for nonce ordering.
        let lock = self.runtime.signer_lock(signer.derivation_index());
        let _guard = lock.lock().await;

        let funded = self
            .runtime
            .signer_session_locked(signer, &inner)
            .await
            .map_err(|e| anyhow!("{e}"))?;
        let session = self
            .runtime
            .session_snapshot(&funded)
            .await
            .map_err(|e| anyhow!("{e}"))?;
        let call_options = session.call_options();

        let mut rng = OsRng;
        let outcome = self
            .contract
            .calls()
            .call(&mut rng, circuit.to_owned(), args, call_options)
            .await
            .with_context(|| format!("call `{}::{}`", C::NAME, circuit))?;
        Ok(outcome.result.private.result)
    }

    async fn fetch_state(&self) -> ::anyhow::Result<ContractState<InMemoryDB>> {
        query_full(self.providers.as_ref(), &self.address)
            .await
            .with_context(|| format!("read state of `{}`", C::NAME))
    }

    async fn warp_to_secs(&self, _secs: u64) -> ::anyhow::Result<()> {
        Err(anyhow!(
            "warp_to_secs is not supported on the sandbox layer — the chain \
             produces blocks in real wall-clock time. Use the simulator layer \
             (`#[moonproof_test::test]`, the default) for time-dependent tests."
        ))
    }

    async fn snapshot(&self) -> ::anyhow::Result<crate::cheats::TestSnapshot> {
        Err(anyhow!(
            "snapshot is not supported on the sandbox layer — the chain has no \
             rewind primitive. Use the simulator layer for snapshot/revert tests."
        ))
    }

    async fn revert_to(
        &self,
        _snap: crate::cheats::TestSnapshot,
    ) -> ::anyhow::Result<()> {
        Err(anyhow!(
            "revert_to is not supported on the sandbox layer — the chain has no \
             rewind primitive."
        ))
    }
}

// =============================================================================
// helpers
// =============================================================================

/// Inspect the env for `MOONPROOF_{NODE,INDEXER,PROOF_SERVER}_URL`.
/// Returns `Some(NetworkConfig)` if all three are set — the test
/// runtime then reuses the external endpoints instead of spinning
/// its own docker sandbox. Used by `moonproof test --integration`,
/// which spins one sandbox at the CLI layer for the whole run.
fn external_sandbox_from_env() -> Option<NetworkConfig> {
    let node_url = std::env::var("MOONPROOF_NODE_URL").ok()?;
    let indexer_http = std::env::var("MOONPROOF_INDEXER_URL").ok()?;
    let proof_server = std::env::var("MOONPROOF_PROOF_SERVER_URL").ok();

    let node_ws = if let Some(rest) = node_url.strip_prefix("https://") {
        format!("wss://{rest}")
    } else if let Some(rest) = node_url.strip_prefix("http://") {
        format!("ws://{rest}")
    } else {
        node_url
    };

    Some(NetworkConfig {
        name: "external-sandbox".to_owned(),
        indexer_http,
        node_ws,
        proof_server_url: proof_server,
        proof_server_remote_url: None,
        network_id: NetworkId::Undeployed,
        chain_kind: "undeployed".to_owned(),
    })
}

fn sandbox_network(sandbox: &Sandbox) -> ::anyhow::Result<NetworkConfig> {
    let indexer_http = sandbox
        .indexer_http_url()
        .map(|u| format!("{u}/api/v4/graphql"))
        .ok_or_else(|| anyhow!("sandbox started without indexer service"))?;
    let node_http = sandbox
        .node_rpc_url()
        .ok_or_else(|| anyhow!("sandbox started without node service"))?;
    let node_ws = if let Some(rest) = node_http.strip_prefix("https://") {
        format!("wss://{rest}")
    } else if let Some(rest) = node_http.strip_prefix("http://") {
        format!("ws://{rest}")
    } else {
        node_http
    };
    Ok(NetworkConfig {
        name: "sandbox".to_owned(),
        indexer_http,
        node_ws,
        proof_server_url: sandbox.proof_server_url().map(ToOwned::to_owned),
        proof_server_remote_url: None,
        network_id: NetworkId::Undeployed,
        chain_kind: "undeployed".to_owned(),
    })
}

async fn wait_for_indexer_block(indexer_url: &str) -> ::anyhow::Result<()> {
    use std::time::{Duration, Instant};
    // Block production cadence is ~6 s (Aura SLOT_DURATION). Polling
    // at 500 ms means the worst-case reaction lag is sub-second after
    // the first block actually lands. Going faster than 500 ms hits
    // the indexer with redundant queries during the cold-start
    // window without any speedup payoff.
    const POLL_INTERVAL: Duration = Duration::from_millis(500);
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        if fetch_chain_parameters(indexer_url).await.is_ok() {
            return Ok(());
        }
        if Instant::now() >= deadline {
            anyhow::bail!("indexer never indexed a block within 60s");
        }
        tokio::time::sleep(POLL_INTERVAL).await;
    }
}

fn attach_verifier_keys<C: TestContract>(
    executable: Arc<IrExecutable<C::Witnesses>>,
    keys: &Arc<std::collections::HashMap<String, moonproof_contracts::types::VerifierKey>>,
) -> Arc<IrExecutable<C::Witnesses>>
where
    C::Witnesses: Clone,
{
    let mut exec = (*executable).clone();
    exec.set_verifier_keys(
        keys.iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect(),
    );
    Arc::new(exec)
}

/// Bridge `WalletSession` → owned clone. The struct doesn't currently
/// derive `Clone`; this function shallow-clones the relevant fields.
fn clone_wallet_session(src: &WalletSession) -> WalletSession {
    WalletSession {
        network: src.network.clone(),
        wallet: src.wallet.clone(),
        node: src.node.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn contract_dir_resolves_under_managed() {
        let r = SandboxRuntime::new(PathBuf::from("/tmp/proj"));
        assert_eq!(
            r.contract_dir("counter"),
            PathBuf::from("/tmp/proj/managed/counter")
        );
    }

    #[test]
    fn signer_seed_is_deterministic_per_name() {
        let reg = crate::signer::SignerRegistry::with_defaults();
        let bob1 = reg.get("bob");
        let bob2 = reg.get("bob");
        assert_eq!(funding::signer_seed(&bob1), funding::signer_seed(&bob2));
    }

    #[test]
    fn signer_seeds_differ_across_names() {
        let reg = crate::signer::SignerRegistry::with_defaults();
        assert_ne!(
            funding::signer_seed(&reg.get("bob")),
            funding::signer_seed(&reg.get("charlie"))
        );
    }
}
