//! Per-REPL session state.
//!
//! Holds the network preset, unlocked keystore, derived wallet, and
//! the most recently synced [`FacadeState`]. Each is initialised
//! lazily on first use so a session that never touches a host fn
//! never pays the cost of unlocking a keystore or reaching the
//! indexer.
//!
//! The state is shared between every host function via `Arc<…>`. A
//! single [`std::sync::Mutex`] guards mutations: host fns are called
//! from the REPL's eval thread and never from a tokio worker, so
//! contention is naturally serialised.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use anyhow::{anyhow, Context as _, Result};
use midnight_coin_structure::contract::ContractAddress;
use moonproof_runtime::providers::ErasedProviders;
use moonproof_runtime::{IrExecutable, NoWitnesses};
use moonproof_runtime_ir::ir::RuntimeIr;
use moonproof_session::wallet::{
    chain::{self, FacadeState, NetworkConfig, WalletSession},
    unlock::{self as ks_unlock, UnlockedKeystore},
};
use tokio::runtime::Handle;

use crate::ConsoleArgs;

/// State shared between host fns. Cheap to clone (`Arc`).
#[derive(Clone)]
pub struct ReplSession {
    inner: Arc<Inner>,
}

struct Inner {
    args: ConsoleArgs,
    runtime: Handle,
    state: Mutex<SessionState>,
}

#[derive(Default)]
struct SessionState {
    network: Option<NetworkConfig>,
    unlocked: Option<UnlockedKeystore>,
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
/// through the host fn that resolves this entry.
#[derive(Clone)]
pub struct DeployedEntry {
    pub address: ContractAddress,
    pub ir_id: String,
    pub executable: Arc<IrExecutable<NoWitnesses>>,
    pub providers: Arc<ErasedProviders>,
}

impl ReplSession {
    /// Construct a session bound to the parent tokio runtime. The
    /// runtime handle is used by host fns to drive async work
    /// (`connect_node`, `sync_wallet`, …) without exposing the
    /// runtime to JS.
    #[must_use]
    pub fn new(args: ConsoleArgs, runtime: Handle) -> Self {
        Self {
            inner: Arc::new(Inner {
                args,
                runtime,
                state: Mutex::new(SessionState::default()),
            }),
        }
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
        chain::assert_not_mainnet(&net).context("mainnet refusal")?;
        st.network = Some(net.clone());
        Ok(net)
    }

    /// Unlock the keystore named by `--wallet` (or the configured
    /// default), prompting the user when no OS-keychain entry is
    /// available. Returns a shared handle so host fns can read the
    /// session fields without re-deriving the wallet on every call.
    pub fn ensure_wallet(&self) -> Result<Arc<WalletSession>> {
        if let Some(ws) = self.inner.state.lock().unwrap().wallet_session.clone() {
            return Ok(ws);
        }
        let net = self.ensure_network()?;
        let wallet_name = self
            .inner
            .args
            .wallet
            .clone()
            .ok_or_else(|| anyhow!("no --wallet given; pass `--wallet <keystore-name>`"))?;
        let unlocked = ks_unlock::unlock_keystore(&wallet_name, false)
            .with_context(|| format!("unlocking keystore `{wallet_name}`"))?;
        let wallet = ks_unlock::with_seed_bytes(&unlocked, |seed| {
            chain::derive_wallet(seed, &net)
        })
        .context("deriving wallet from seed")?;
        let node = self
            .inner
            .runtime
            .block_on(chain::connect_node(&net))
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
    pub fn refresh_sync(&self) -> Result<FacadeState> {
        let session = self.ensure_wallet()?;
        let synced = self
            .inner
            .runtime
            .block_on(chain::sync_wallet(&session))
            .context("syncing wallet against indexer")?;
        self.inner.state.lock().unwrap().synced = Some(synced.clone());
        Ok(synced)
    }

    /// Cached sync — runs [`refresh_sync`](Self::refresh_sync) only
    /// when no prior snapshot is available.
    pub fn ensure_synced(&self) -> Result<FacadeState> {
        if let Some(s) = self.inner.state.lock().unwrap().synced.clone() {
            return Ok(s);
        }
        self.refresh_sync()
    }

    /// Borrow the parent tokio runtime handle. Used by host fns
    /// that need to drive their own async work outside the cached
    /// session helpers.
    pub fn runtime(&self) -> &Handle {
        &self.inner.runtime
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
        Ok(ks_unlock::with_seed_bytes(unlocked, f))
    }

    /// Switch the active network preset. Drops the cached wallet,
    /// node connection, and synced facade so the next host-fn call
    /// re-derives them under the new preset. Loaded IRs and
    /// deployed-contract registries persist across the switch — the
    /// caller can re-use them against the new chain by calling
    /// `join(ir, addr)` with the address on that network.
    pub fn use_network(&self, name: &str) -> Result<NetworkConfig> {
        let net = chain::resolve_network(Some(name)).context("resolving network preset")?;
        chain::assert_not_mainnet(&net).context("mainnet refusal")?;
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
}

fn next_id(counter: &mut u64) -> u64 {
    let id = *counter;
    *counter = counter.checked_add(1).unwrap_or(0);
    id
}
