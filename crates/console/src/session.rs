//! Per-REPL session state.
//!
//! Holds the network preset, unlocked keystore, derived wallet, and
//! the most recently synced [`FacadeState`]. Each is initialised
//! lazily on first use so a session that never touches a host fn
//! never pays the cost of unlocking a keystore or reaching the
//! indexer.
//!
//! The state is shared between every host function via `Arc<…>`. A
//! [`std::sync::Mutex`] guards the plain state and is never held across
//! an await; wallet initialisation, which prompts for the keystore
//! passphrase and connects to the node, is serialised by its own async
//! lock so two concurrent host fns cannot unlock twice.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, LazyLock, Mutex, PoisonError};

use anyhow::{anyhow, Context as _, Result};
use moonproof_ledger::coin_structure::contract::ContractAddress;
use moonproof_contracts::providers::ErasedProviders;
use moonproof_runtime::IrExecutable;
use rand::rngs::{OsRng, StdRng};
use rand::{RngCore, SeedableRng};

use crate::witnesses::DynamicWitnesses;
use moonproof_runtime_ir::ir::RuntimeIr;
use moonproof_session::wallet::{
    chain::{self, FacadeState, NetworkConfig, WalletSession},
    unlock::{self as ks_unlock, UnlockedKeystore},
};
use crate::ConsoleArgs;

/// State shared between host fns. Cheap to clone (`Arc`).
#[derive(Clone)]
pub struct ReplSession {
    inner: Arc<Inner>,
}

struct Inner {
    args: ConsoleArgs,
    state: Mutex<SessionState>,
    wallet_init: tokio::sync::Mutex<()>,
    /// Session RNG strategy. `Entropy` (the default) draws fresh
    /// randomness from `OsRng` for every new sub-RNG; `Seeded`
    /// derives every sub-RNG from a single user-provided seed so a
    /// script's tx hashes / addresses / nonces become reproducible
    /// across runs. Each `next_rng()` advances the parent RNG by one
    /// `u64` so spawned sub-RNGs are independent streams.
    rng: Mutex<RngMode>,
}

/// Bundle of submit-pipeline knobs derived from the live wallet +
/// indexer-synced state. Returned by [`ReplSession::submit_context`]
/// so deploy / call / maintenance host fns share one build path.
#[derive(Clone)]
pub struct SubmitContext {
    pub current_time: moonproof_ledger::base_crypto::time::Timestamp,
    pub network_id: String,
    pub fee_balancing: moonproof_contracts::FeeBalancingConfig,
}

/// Session-level RNG strategy. Switched at runtime via
/// [`ReplSession::seed_rng`] / [`ReplSession::reset_rng`]. Mutex
/// because both branches advance internal state (the seeded RNG
/// produces a new u64 per branch; entropy mode reads `OsRng`).
pub enum RngMode {
    Entropy,
    Seeded(Box<StdRng>),
}

#[derive(Default)]
struct SessionState {
    network: Option<NetworkConfig>,
    unlocked: Option<Arc<UnlockedKeystore>>,
    wallet_session: Option<Arc<WalletSession>>,
    synced: Option<FacadeState>,
    /// Loaded runtime IRs keyed by an opaque id the JS layer holds
    /// onto. The id is what `load()` returns inside the JS handle
    /// object; `deploy()` and `join()` look the IR up through the
    /// session rather than serialising it across the JS boundary.
    irs: HashMap<String, IrEntry>,
    /// Deployed contracts keyed by address-derived id. Each entry
    /// owns the cached executable + providers so repeat circuit
    /// calls don't rebuild the provider stack.
    deployed: HashMap<String, DeployedEntry>,
    /// Monotonic counter for opaque handle ids.
    next_id: u64,
}

/// Loaded IR plus the on-disk directory the verifier keys live in
/// (`<dir>/keys/<circuit>.{prover,verifier}`).
#[derive(Clone)]
pub struct IrEntry {
    pub ir: Arc<RuntimeIr>,
    pub contract_dir: PathBuf,
    pub name: String,
}

/// Deployed contract handle. The JS layer holds the id; every
/// `c.<circuit>(...)` and `c.ledger.<field>` lookup re-enters Rust
/// through the host fn that resolves this entry. The executable
/// stores [`DynamicWitnesses`] so deploys with a JS-callback
/// witnesses bundle and deploys without witnesses share one type.
#[derive(Clone)]
pub struct DeployedEntry {
    pub address: ContractAddress,
    pub ir_id: String,
    pub executable: Arc<IrExecutable<DynamicWitnesses>>,
    pub providers: Arc<ErasedProviders>,
    /// What the contract's witnesses last left: each call starts from it
    /// and stores the private state the call produced.
    pub private_state: Arc<Mutex<moonproof_runtime_ir::RuntimeValue>>,
}

/// A transaction is built from its signer's coins as last synced, so two
/// built at once spend the same coins and one is rejected. Every session
/// in the process signing as one wallet on one network takes turns here,
/// each holding its turn from the sync a transaction is built on until
/// the chain has it.
static TURNS: LazyLock<Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>> = LazyLock::new(Mutex::default);

/// Keystores already unlocked in this process, by network and wallet:
/// every session signing as one wallet (a test worker each) shares one
/// unlock, so the password is asked once and the first unlock is waited
/// for rather than repeated.
type Unlocked = (Arc<UnlockedKeystore>, moonproof_wallet::Wallet);
static UNLOCKED: LazyLock<tokio::sync::Mutex<HashMap<String, Unlocked>>> = LazyLock::new(Default::default);

async fn unlock_once(net: &NetworkConfig, wallet_name: String) -> Result<Unlocked> {
    let mut unlocked = UNLOCKED.lock().await;
    let key = format!("{}/{wallet_name}", net.name);
    if let Some(found) = unlocked.get(&key) {
        return Ok(found.clone());
    }
    // The unlock may prompt on the terminal, and both it and the key
    // derivation are CPU-bound, so neither runs on the event loop.
    let derive_net = net.clone();
    let fresh = tokio::task::spawn_blocking(move || -> Result<Unlocked> {
        let keystore = ks_unlock::unlock_keystore(&wallet_name, false)
            .with_context(|| format!("unlocking wallet `{wallet_name}`"))?;
        let wallet = ks_unlock::with_seed_bytes(&keystore, |seed| chain::derive_wallet(seed, &derive_net))
            .context("deriving wallet from seed")?;
        Ok((Arc::new(keystore), wallet))
    })
    .await
    .context("keystore unlock task")??;
    unlocked.insert(key, fresh.clone());
    Ok(fresh)
}

async fn turn(signer: String) -> tokio::sync::OwnedMutexGuard<()> {
    let lock = Arc::clone(
        TURNS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .entry(signer)
            .or_default(),
    );
    lock.lock_owned().await
}

impl ReplSession {
    /// This session's wallet's turn to build and submit a transaction.
    pub async fn signing_turn(&self) -> Result<tokio::sync::OwnedMutexGuard<()>> {
        let network = self.ensure_network()?;
        Ok(turn(format!("{}/{}", network.name, self.wallet_name()?)).await)
    }

    /// The genesis wallet's turn, for a faucet transfer out of it.
    pub async fn genesis_turn(&self) -> Result<tokio::sync::OwnedMutexGuard<()>> {
        let network = self.ensure_network()?;
        Ok(turn(format!("{}/genesis", network.name)).await)
    }

    #[must_use]
    pub fn new(args: ConsoleArgs) -> Self {
        Self {
            inner: Arc::new(Inner {
                args,
                state: Mutex::new(SessionState::default()),
                wallet_init: tokio::sync::Mutex::new(()),
                rng: Mutex::new(RngMode::Entropy),
            }),
        }
    }

    /// Branch a fresh `StdRng` for one operation. In entropy mode
    /// each call samples `OsRng`; in seeded mode each call advances
    /// the parent RNG by one `u64` and re-seeds a child from it, so
    /// every spawned RNG is an independent stream but the order is
    /// deterministic given the parent seed.
    pub fn next_rng(&self) -> StdRng {
        let mut state = self.inner.rng.lock().unwrap();
        match &mut *state {
            RngMode::Entropy => StdRng::from_entropy(),
            RngMode::Seeded(rng) => StdRng::seed_from_u64(rng.next_u64()),
        }
    }

    /// Switch the session into seeded mode. Subsequent
    /// [`Self::next_rng`] calls derive deterministically from `seed`.
    pub fn seed_rng(&self, seed: u64) {
        *self.inner.rng.lock().unwrap() = RngMode::Seeded(Box::new(StdRng::seed_from_u64(seed)));
    }

    /// Restore entropy mode (default). Useful for scripts that want
    /// to mix deterministic setup with non-deterministic execution.
    pub fn reset_rng(&self) {
        *self.inner.rng.lock().unwrap() = RngMode::Entropy;
    }

    /// True when the session is in seeded RNG mode. Surfaced to JS
    /// so scripts can branch on whether reproducibility is in
    /// effect.
    pub fn rng_seeded(&self) -> bool {
        matches!(*self.inner.rng.lock().unwrap(), RngMode::Seeded(_))
    }

    /// Pull `n` bytes from the session RNG. In entropy mode this
    /// reads `OsRng`; in seeded mode, the parent RNG.
    pub fn rng_bytes(&self, n: usize) -> Vec<u8> {
        let mut out = vec![0u8; n];
        let mut state = self.inner.rng.lock().unwrap();
        match &mut *state {
            RngMode::Entropy => OsRng.fill_bytes(&mut out),
            RngMode::Seeded(rng) => rng.fill_bytes(&mut out),
        }
        out
    }

    /// Build the chain-time + network-id + dust fee-balancing tuple
    /// every submit-pipeline (deploy / call / maintenance) needs.
    /// Forces a fresh sync against the indexer so the chain-tip
    /// timestamp + dust state are up-to-date. Centralized here so
    /// host fns don't duplicate the build pattern.
    pub async fn submit_context(&self) -> Result<SubmitContext> {
        let session = self.ensure_wallet().await?;
        let synced = self.refresh_sync().await?;
        let dust_sk = session.wallet.dust_secret_key();
        let block_ts = synced.chain_tip_ts();
        let ttl = chain::ttl_from(block_ts);
        let fee_balancing = moonproof_contracts::FeeBalancingConfig::from_synced(&synced, dust_sk, ttl);
        Ok(SubmitContext {
            current_time: block_ts,
            network_id: session.network.network_id.to_string(),
            fee_balancing,
        })
    }

    /// Resolve the network preset (lazy). Cached after the first
    /// successful call so repeat invocations are free.
    pub fn ensure_network(&self) -> Result<NetworkConfig> {
        let mut st = self.inner.state.lock().unwrap();
        if let Some(net) = st.network.clone() {
            return Ok(net);
        }
        let net = chain::resolve_network(self.inner.args.network.as_deref())
            .context("resolving network preset")?;
        // Console is interactive — host every irreversible op behind
        // the standard mainnet confirmation. The console wraps a long-
        // running session; the prompt fires once per network resolve.
        moonproof_session::wallet::confirm::confirm_irreversible_op(
            &net,
            "open interactive console against mainnet",
        )?;
        st.network = Some(net.clone());
        Ok(net)
    }

    /// Unlock the keystore named by `--wallet` (or the configured
    /// default), prompting the user when no OS-keychain entry is
    /// available. Returns a shared handle so host fns can read the
    /// session fields without re-deriving the wallet on every call.
    /// The wallet the session signs with: `--wallet`, else the
    /// configuration's `[wallet] default_wallet`.
    pub fn wallet_name(&self) -> Result<String> {
        if let Some(name) = &self.inner.args.wallet {
            return Ok(name.clone());
        }
        moonproof_config::resolver::resolve()
            .ok()
            .and_then(|cfg| cfg.merged.wallet.and_then(|w| w.default_wallet))
            .ok_or_else(|| anyhow!("no wallet to sign with: pass `--wallet <name>` or set `[wallet] default_wallet`"))
    }

    pub async fn ensure_wallet(&self) -> Result<Arc<WalletSession>> {
        let _init = self.inner.wallet_init.lock().await;
        let cached = self.inner.state.lock().unwrap().wallet_session.clone();
        if let Some(ws) = cached {
            return Ok(ws);
        }
        let net = self.ensure_network()?;
        let wallet_name = self.wallet_name()?;
        let (unlocked, wallet) = unlock_once(&net, wallet_name).await?;
        let node = chain::connect_node(&net)
            .await
            .context("connecting to node")?;
        let session = Arc::new(WalletSession {
            network: net,
            wallet,
            node,
        });
        let mut st = self.inner.state.lock().unwrap();
        st.unlocked = Some(unlocked);
        st.wallet_session = Some(session.clone());
        Ok(session)
    }

    /// Drive a fresh sync against the indexer. Updates the cached
    /// snapshot and returns the new state.
    pub async fn refresh_sync(&self) -> Result<FacadeState> {
        let session = self.ensure_wallet().await?;
        let synced = chain::sync_wallet(&session)
            .await
            .context("syncing wallet against indexer")?;
        self.inner.state.lock().unwrap().synced = Some(synced.clone());
        Ok(synced)
    }

    /// Drop the cached sync, so the next read syncs again. Called after
    /// every submission: the cache predates the transaction's spends.
    pub fn forget_sync(&self) {
        self.inner.state.lock().unwrap().synced = None;
    }

    /// Cached sync — runs [`refresh_sync`](Self::refresh_sync) only
    /// when no prior snapshot is available.
    pub async fn ensure_synced(&self) -> Result<FacadeState> {
        let cached = self.inner.state.lock().unwrap().synced.clone();
        if let Some(s) = cached {
            return Ok(s);
        }
        self.refresh_sync().await
    }

    /// Borrow the unlocked seed bytes long enough to derive a key
    /// or sign a payload. Errors when no wallet has been unlocked
    /// yet — callers should hit `ensure_wallet()` first to trigger
    /// the unlock prompt.
    pub fn with_seed_bytes<R>(&self, f: impl FnOnce(&[u8]) -> R) -> Result<R> {
        let st = self.inner.state.lock().unwrap();
        let unlocked = st
            .unlocked
            .as_ref()
            .ok_or_else(|| anyhow!("no wallet unlocked yet (call wallet.address / wallet.balance first)"))?;
        Ok(ks_unlock::with_seed_bytes(unlocked.as_ref(), f))
    }

    /// Switch the active network preset. Drops the cached wallet,
    /// node connection, and synced facade so the next host-fn call
    /// re-derives them under the new preset. Loaded IRs and
    /// deployed-contract registries persist across the switch — the
    /// caller can re-use them against the new chain by calling
    /// `join(ir, addr)` with the address on that network.
    pub fn use_network(&self, name: &str) -> Result<NetworkConfig> {
        let net = chain::resolve_network(Some(name)).context("resolving network preset")?;
        moonproof_session::wallet::confirm::confirm_irreversible_op(
            &net,
            "switch console session to mainnet",
        )?;
        let mut st = self.inner.state.lock().unwrap();
        st.network = Some(net.clone());
        st.wallet_session = None;
        st.synced = None;
        Ok(net)
    }

    /// Register a freshly loaded IR. Returns the opaque id the JS
    /// `load()` call surfaces to the caller.
    pub fn register_ir(&self, name: String, contract_dir: PathBuf, ir: Arc<RuntimeIr>) -> String {
        let mut st = self.inner.state.lock().unwrap();
        let id = format!("ir-{}", next_id(&mut st.next_id));
        st.irs.insert(
            id.clone(),
            IrEntry {
                ir,
                contract_dir,
                name,
            },
        );
        id
    }

    /// Look up a previously registered IR by id.
    pub fn ir(&self, id: &str) -> Option<IrEntry> {
        self.inner.state.lock().unwrap().irs.get(id).cloned()
    }

    /// Register a freshly deployed (or joined) contract. Returns
    /// the opaque id the JS deployed-contract handle carries.
    pub fn register_deployed(&self, entry: DeployedEntry) -> String {
        let mut st = self.inner.state.lock().unwrap();
        let id = format!("dc-{}", next_id(&mut st.next_id));
        st.deployed.insert(id.clone(), entry);
        id
    }

    /// Look up a deployed contract by id.
    pub fn deployed(&self, id: &str) -> Option<DeployedEntry> {
        self.inner.state.lock().unwrap().deployed.get(id).cloned()
    }

    /// Borrow any registered deployed contract. Used by `scopedTx`
    /// to pluck a provider stack — every deployed entry shares the
    /// same wallet/network bundle, so any one suffices for scope
    /// merging.
    pub fn any_deployed(&self) -> Option<DeployedEntry> {
        self.inner
            .state
            .lock()
            .unwrap()
            .deployed
            .values()
            .next()
            .cloned()
    }
}

fn next_id(counter: &mut u64) -> u64 {
    let id = *counter;
    *counter = counter.checked_add(1).unwrap_or(0);
    id
}
