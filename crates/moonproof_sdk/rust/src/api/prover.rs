//! ZK proving surface of the Moonproof Flutter SDK.
//!
//! Wraps `moonproof_prover::ProverEngine`. Bridges the byte-level
//! proving protocol (the same wire format the standalone proof-server
//! uses): callers hand in the tagged-serialized `ProofPreimageVersioned`
//! payload, the engine returns the tagged-serialized `ProofVersioned`.
//!
//! SRS files are fetched on demand from the Midnight S3 bucket and
//! cached at `~/.midnight/` (or `MIDNIGHT_DATA_DIR`).

use std::path::PathBuf;
use std::sync::Arc;

use flutter_rust_bridge::frb;
use moonproof_prover::{BuiltinResolver, KeyLocation, ProverEngine as InnerEngine, Resolver};

use crate::frb_generated::StreamSink;

/// Opaque handle to a process-local proving engine. Cheap to clone
/// (internally `Arc<ProverEngine>`); pass it around freely.
#[frb(opaque)]
pub struct ProverEngine {
    pub(crate) inner: Arc<InnerEngine>,
}

impl ProverEngine {
    /// Construct a proving engine with default settings — SRS files
    /// lazily fetched from the Midnight S3 bucket on first use,
    /// cached at the platform default data dir.
    #[frb]
    pub fn from_env() -> anyhow::Result<Self> {
        let inner = InnerEngine::from_env().map_err(|e| anyhow::anyhow!("init prover: {e}"))?;
        Ok(Self {
            inner: Arc::new(inner),
        })
    }

    /// Generate a proof for a tagged-serialized
    /// `Transaction<ProofPreimageMarker, _, _>` payload. Returns the
    /// tagged-serialized `Transaction<ProofMarker, _, _>` bytes.
    ///
    /// Wire format matches the official proof-server `/prove`
    /// endpoint. Pass the body as raw bytes; this is the wallet's
    /// transaction-level proving entry point.
    #[frb]
    pub async fn prove_tx_bytes(&self, payload: Vec<u8>) -> anyhow::Result<Vec<u8>> {
        self.inner
            .prove_tx_bytes(&payload)
            .await
            .map_err(|e| anyhow::anyhow!("prove_tx: {e}"))
    }

    /// Pre-fetch SRS for a given circuit size `k`. Useful for
    /// "downloading proving keys (one-time setup)" UX flows on first
    /// send: call this before the first `prove_tx_bytes` so the user
    /// sees progress instead of a stalled spinner.
    #[frb]
    pub async fn fetch_srs(&self, k: u8) -> anyhow::Result<()> {
        self.inner
            .fetch_srs(k)
            .await
            .map_err(|e| anyhow::anyhow!("fetch_srs(k={k}): {e}"))
    }
}

/// Parse a Compact ZKIR JSON document and return its circuit size
/// `k`. Auto-detects v2 vs v3. Synchronous — no I/O. Used by tooling
/// that wants to size SRS pre-fetch before the first prove call.
#[frb(sync)]
pub fn zkir_circuit_k(json: String) -> anyhow::Result<u8> {
    let (_, k) =
        InnerEngine::parse_and_analyze(&json).map_err(|e| anyhow::anyhow!("parse zkir: {e}"))?;
    Ok(k)
}

// ---------------------------------------------------------------------------
// Proving preparation — SRS / built-in key warm-up for the first send
// ---------------------------------------------------------------------------

/// Coarse-grained progress event surfaced by
/// [`prepare_native_send_proving`]. The wallet UI maps each `kind`
/// to a step in the "downloading proving keys" modal so first-send
/// latency is visible to the user instead of looking like a stall.
///
/// `kind` is one of:
///
/// - `"probing"` — initial probe; checking what already lives in the
///   on-disk cache.
/// - `"resolving"` — about to resolve `key_location`. Downloads the
///   matching prover/verifier/IR triple from the Midnight S3 bucket
///   if it isn't already cached.
/// - `"ready"` — all built-in keys are present locally; proving is
///   ready.
/// - `"failed"` — resolution failed for `key_location` with
///   `error`. The send flow falls back to lazy fetch during prove
///   (which surfaces the same error to the user).
///
/// Flattened struct (rather than a Rust enum) to avoid the freezed
/// codegen dep that flutter_rust_bridge requires for payload-bearing
/// Dart unions.
#[derive(Debug, Clone)]
pub struct ProvingPrepEvent {
    pub kind: String,
    pub key_location: Option<String>,
    pub error: Option<String>,
}

impl ProvingPrepEvent {
    fn probing() -> Self {
        Self {
            kind: "probing".to_owned(),
            key_location: None,
            error: None,
        }
    }
    fn resolving(loc: &str) -> Self {
        Self {
            kind: "resolving".to_owned(),
            key_location: Some(loc.to_owned()),
            error: None,
        }
    }
    fn ready() -> Self {
        Self {
            kind: "ready".to_owned(),
            key_location: None,
            error: None,
        }
    }
    fn failed(loc: &str, error: String) -> Self {
        Self {
            kind: "failed".to_owned(),
            key_location: Some(loc.to_owned()),
            error: Some(error),
        }
    }
}

/// Built-in ZSwap + Dust circuit key locations the wallet always
/// needs for a native NIGHT send. Exposed so the wallet app can
/// render a deterministic checklist.
#[frb(sync)]
#[must_use]
pub fn native_send_key_locations() -> Vec<String> {
    NATIVE_SEND_KEY_LOCATIONS
        .iter()
        .map(|s| (*s).to_owned())
        .collect()
}

const NATIVE_SEND_KEY_LOCATIONS: &[&str] = &[
    "midnight/zswap/spend",
    "midnight/zswap/output",
    "midnight/zswap/sign",
    "midnight/dust/spend",
];

/// Pre-warm the on-disk SRS / built-in proving-key cache for a
/// native NIGHT send. Emits a `ProvingPrepEvent` per step so the UI
/// can render a checklist; once `Ready` lands, the next call into
/// [`super::wallet::session_send_native`] proves without waiting on
/// the network.
///
/// Subsequent calls are cheap: the resolver hits the same on-disk
/// cache the actual prove path uses, so a cold cache makes one
/// download and every later prep hits the warm path immediately.
#[frb]
pub async fn prepare_native_send_proving(sink: StreamSink<ProvingPrepEvent>) -> anyhow::Result<()> {
    let _ = sink.add(ProvingPrepEvent::probing());
    let resolver = BuiltinResolver::new().map_err(|e| anyhow::anyhow!("init resolver: {e}"))?;
    for &loc in NATIVE_SEND_KEY_LOCATIONS {
        if sink.add(ProvingPrepEvent::resolving(loc)).is_err() {
            // Subscriber dropped — bail before we kick off the next
            // download.
            return Ok(());
        }
        if let Err(e) = resolver.resolve_key(KeyLocation(loc.into())).await {
            let _ = sink.add(ProvingPrepEvent::failed(loc, e.to_string()));
            return Ok(());
        }
    }
    let _ = sink.add(ProvingPrepEvent::ready());
    Ok(())
}

// ---------------------------------------------------------------------------
// Proving backend selection — Settings → Proving backend
// ---------------------------------------------------------------------------

/// Persisted proving-backend choice. Per-network — different
/// networks have different official remote proof-server URLs; the
/// user typically wants in-process on testnet but remote on
/// mainnet, etc.
///
/// `kind` selects:
/// - `"in_process"` — moonproof's unique in-process ProverEngine.
///   No proof server required. URL field ignored.
/// - `"local_proof_server"` — POST to a locally-running proof
///   server (default URL `http://127.0.0.1:6300`, the dev-loop
///   harness). URL field is the picker's current URL.
/// - `"remote_official"` — POST to the network operator's official
///   proof server. URL field is the network's preset
///   `proof_server_remote_url`.
/// - `"custom"` — POST to a user-entered URL.
///
/// `kind` is a flat string (rather than a Rust enum) so frb codegens
/// the Dart binding without needing freezed.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ProvingBackend {
    pub kind: String,
    pub url: Option<String>,
}

impl Default for ProvingBackend {
    fn default() -> Self {
        Self {
            kind: "in_process".to_owned(),
            url: None,
        }
    }
}

impl ProvingBackend {
    /// Resolve to the wallet-session crate's [`ProvingBackend`]
    /// enum that `submit_signed_recipe_with_backend` accepts.
    /// `in_process` (and unrecognised kinds) → InProcess. Any HTTP
    /// kind → HttpServer with the chosen URL; missing URL falls
    /// back to InProcess.
    pub(crate) fn to_session(&self) -> moonproof_wallet::session::ProvingBackend {
        match self.kind.as_str() {
            "local_proof_server" | "remote_official" | "custom" => match self.url.as_ref() {
                Some(url) if !url.is_empty() => {
                    moonproof_wallet::session::ProvingBackend::HttpServer {
                        base_url: url.clone(),
                    }
                }
                _ => moonproof_wallet::session::ProvingBackend::InProcess,
            },
            _ => moonproof_wallet::session::ProvingBackend::InProcess,
        }
    }
}

const PROVING_BACKEND_FILENAME: &str = "proving-backend.json";

/// All backend choices keyed by network id (or `"_default"` for
/// users who haven't differentiated per-network).
#[frb(ignore)]
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
struct BackendStore {
    #[serde(default)]
    by_network: std::collections::BTreeMap<String, ProvingBackend>,
}

fn read_store(data_dir: Option<String>) -> anyhow::Result<BackendStore> {
    let path = backend_path(data_dir)?;
    if !path.exists() {
        return Ok(BackendStore::default());
    }
    let bytes =
        std::fs::read(&path).map_err(|e| anyhow::anyhow!("read {}: {e}", path.display()))?;
    let store: BackendStore = serde_json::from_slice(&bytes).unwrap_or_default();
    Ok(store)
}

fn write_store(store: &BackendStore, data_dir: Option<String>) -> anyhow::Result<()> {
    let path = backend_path(data_dir)?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| anyhow::anyhow!("create_dir_all {}: {e}", parent.display()))?;
    }
    let bytes = serde_json::to_vec_pretty(store)
        .map_err(|e| anyhow::anyhow!("serialize proving backend store: {e}"))?;
    std::fs::write(&path, &bytes).map_err(|e| anyhow::anyhow!("write {}: {e}", path.display()))?;
    Ok(())
}

/// Read the persisted proving-backend choice for `network_id`.
/// Falls back to default (in-process) when the network has no
/// stored override.
#[frb]
pub fn read_proving_backend(
    network_id: String,
    data_dir: Option<String>,
) -> anyhow::Result<ProvingBackend> {
    let store = read_store(data_dir)?;
    Ok(store
        .by_network
        .get(&network_id)
        .cloned()
        .unwrap_or_default())
}

/// Persist `backend` for `network_id`. Other networks' choices are
/// preserved.
#[frb]
pub fn write_proving_backend(
    network_id: String,
    backend: ProvingBackend,
    data_dir: Option<String>,
) -> anyhow::Result<()> {
    let mut store = read_store(data_dir.clone()).unwrap_or_default();
    store.by_network.insert(network_id, backend);
    write_store(&store, data_dir)
}

fn backend_path(data_dir: Option<String>) -> anyhow::Result<PathBuf> {
    let base = match data_dir {
        Some(s) => PathBuf::from(s),
        None => dirs::config_dir()
            .map(|p| p.join("moonproof").join("keystores"))
            .ok_or_else(|| anyhow::anyhow!("could not resolve a default config dir"))?,
    };
    Ok(base.join(PROVING_BACKEND_FILENAME))
}
