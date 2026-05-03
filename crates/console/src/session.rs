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

use std::sync::{Arc, Mutex};

use anyhow::{anyhow, Context as _, Result};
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
}
