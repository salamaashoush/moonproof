//! Stateless sandbox harness — spin up an isolated Midnight stack
//! (node + indexer + proof-server) per test, with unique container
//! names, an isolated Docker network, and ephemeral host ports.
//!
//! ## Why this exists
//!
//! `moonproof dev start` is the developer-loop UX: you run it once,
//! you reuse it across many invocations. That's wrong for tests —
//! parallel runs collide on container names, port 6300 / 8088 / 9944
//! get blown away mid-run, and the harness leaks past the test
//! boundary.
//!
//! [`Sandbox::start`] is the test-loop UX: one async call per test,
//! a fresh isolated stack with no port conflicts, and automatic
//! teardown when the [`Sandbox`] handle drops.
//!
//! ## Example
//!
//! ```ignore
//! use moonproof_harness::sandbox::Sandbox;
//!
//! #[tokio::test]
//! async fn dapp_round_trip() {
//!     let sandbox = Sandbox::start().await.unwrap();
//!     let proof_url = sandbox.proof_server_url();      // e.g. http://127.0.0.1:49321
//!     let indexer_url = sandbox.indexer_http_url();    // e.g. http://127.0.0.1:49322
//!     // ... run dApp against these URLs ...
//! }   // sandbox drops here → containers + network removed
//! ```
//!
//! ## Conflict-freedom
//!
//! - Container names: defaults like `midnight-node` get suffixed with
//!   a fresh UUID v4 (e.g. `midnight-node-7c3...`). Two tests running
//!   concurrently never name-collide.
//! - Docker network: same UUID-suffixed naming.
//! - Host ports: each port mapping uses `host: 0`, which Docker
//!   resolves to an ephemeral port at start time. We then `inspect`
//!   each container to read back the assigned port.
//!
//! ## Cost
//!
//! Image pulls are cached by Docker, so a warm sandbox starts in a
//! few seconds. Cold-start (first run on a clean machine) waits on
//! the registry. Use [`SandboxBuilder::skip_pull`] to skip the pull
//! check when the caller has already populated images.

use std::time::Duration;

use anyhow::{anyhow, Context, Result};
use bollard::query_parameters::{ListContainersOptionsBuilder, RemoveContainerOptionsBuilder};
use bollard::Docker;
use futures::future::join_all;
use uuid::Uuid;

use crate::health;
use crate::orchestrator;
use crate::spec::{
    default_spec_with_overrides, HarnessSpec, PortMapping, ReadinessSignal, SpecOverrides,
};

/// Marker baked into every sandbox container/network name. Lets
/// [`cleanup_stale_sandboxes`] find leftovers from crashed tests
/// without removing user-owned `moonproof dev` containers.
pub const SANDBOX_PREFIX: &str = "moonproof-sandbox";

/// How long Drop waits for teardown before giving up. Bounded so a
/// hung Docker daemon doesn't block process exit indefinitely.
const DROP_TEARDOWN_TIMEOUT: Duration = Duration::from_secs(20);

/// Resolved host ports the sandbox is listening on. Each field is the
/// **assigned** port (Docker chose it because the spec used `host: 0`),
/// not the spec's request. Optional fields are `None` when the
/// corresponding service was disabled or shared.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SandboxPorts {
    pub node_rpc: Option<u16>,
    pub indexer_http: Option<u16>,
    pub proof_server_http: Option<u16>,
}

/// How the sandbox sources a proof server. Defaults to
/// [`ProofServerMode::Included`] — a dedicated proof-server container
/// starts inside this sandbox.
#[derive(Debug, Clone, Default)]
pub enum ProofServerMode {
    /// Start a dedicated proof-server container in this sandbox.
    /// Cleaned up on Drop alongside the rest of the stack.
    #[default]
    Included,
    /// Reuse an externally-managed proof server (e.g. one shared
    /// across many CI tests, or a long-lived `moonproof dev`-managed
    /// instance). The URL is returned by
    /// [`Sandbox::proof_server_url`] verbatim — no container starts
    /// inside this sandbox, and Drop doesn't touch it.
    Shared { url: String },
    /// Don't start a proof server. Use this when the dApp under test
    /// uses in-process proving (`localProvingProvider` /
    /// `LocalBackend`) and the proof-server container would be dead
    /// weight.
    Disabled,
}

/// Per-service enable flags. Each service can be turned off
/// independently for tests that don't need it. Proof server uses
/// [`ProofServerMode`] instead of a bare `bool` so the "shared"
/// variant has a place to live.
#[derive(Debug, Clone)]
pub struct SandboxServices {
    pub node: bool,
    pub indexer: bool,
    pub proof_server: ProofServerMode,
}

impl Default for SandboxServices {
    fn default() -> Self {
        Self {
            node: true,
            indexer: true,
            proof_server: ProofServerMode::default(),
        }
    }
}

impl SandboxServices {
    /// Convenience preset for in-process-proving dApp tests:
    /// node + indexer, no proof server.
    #[must_use]
    pub fn no_proof_server() -> Self {
        Self {
            node: true,
            indexer: true,
            proof_server: ProofServerMode::Disabled,
        }
    }

    /// Convenience preset for tests that talk to an externally-managed
    /// proof server. `url` is returned by [`Sandbox::proof_server_url`].
    #[must_use]
    pub fn shared_proof_server(url: impl Into<String>) -> Self {
        Self {
            node: true,
            indexer: true,
            proof_server: ProofServerMode::Shared { url: url.into() },
        }
    }
}

/// Configuration for [`Sandbox::start_with`]. Defaults give a stack
/// with UUID-suffixed names, ephemeral ports, and all three services
/// (node + indexer + proof-server) running locally. Override
/// individual knobs as needed.
#[derive(Debug, Default, Clone)]
pub struct SandboxBuilder {
    overrides: SpecOverrides,
    services: SandboxServices,
    skip_pull: bool,
    readiness_timeout: Option<Duration>,
    /// When set, [`Sandbox::start_with`] tries to start each service
    /// from `moonproof-warm/<service>:<key>` instead of the stock
    /// image. Falls back to stock if the warm tag is absent.
    /// Pair with [`Sandbox::commit_warm_snapshot`] after first cold
    /// bring-up.
    ///
    /// Either an explicit `Explicit(key)` (caller pinned the cache
    /// id) or `Auto(marker)` (key derived in `start_with` from the
    /// resolved spec's image refs + marker via
    /// [`crate::warm_cache::derive_cache_key`]).
    try_warm_cache: Option<WarmCacheRequest>,
}

#[derive(Debug, Clone)]
enum WarmCacheRequest {
    Explicit(String),
    Auto(String),
}

impl SandboxBuilder {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Apply image overrides (tag, digest pinning, etc.) on top of the
    /// default harness spec.
    #[must_use]
    pub fn overrides(mut self, overrides: SpecOverrides) -> Self {
        self.overrides = overrides;
        self
    }

    /// Configure which services run inside this sandbox. See
    /// [`SandboxServices`] / [`ProofServerMode`].
    #[must_use]
    pub fn services(mut self, services: SandboxServices) -> Self {
        self.services = services;
        self
    }

    /// Convenience — disable the proof-server for this sandbox.
    /// Equivalent to `.services(SandboxServices::no_proof_server())`
    /// (preserves the default node + indexer state).
    #[must_use]
    pub fn without_proof_server(mut self) -> Self {
        self.services.proof_server = ProofServerMode::Disabled;
        self
    }

    /// Force the indexer to use in-memory SQLite for both its
    /// transaction store + ledger DB. Saves disk I/O + cleanup —
    /// state is gone when the container dies, which matches every
    /// test workflow's "fresh sandbox" expectation. Tradeoff:
    /// `moonproof dev` runs that survive restarts must NOT use this.
    #[must_use]
    pub fn with_in_memory_storage(mut self) -> Self {
        self.overrides.extra_env.indexer.extend([
            (
                "APP__INFRA__STORAGE__CNN_URL".to_owned(),
                "sqlite::memory:".to_owned(),
            ),
            (
                "APP__INFRA__LEDGER_DB__CNN_URL".to_owned(),
                "sqlite::memory:".to_owned(),
            ),
        ]);
        self
    }

    /// Convenience — point this sandbox at an externally-managed
    /// proof server. `url` is returned by
    /// [`Sandbox::proof_server_url`] verbatim.
    #[must_use]
    pub fn with_shared_proof_server(mut self, url: impl Into<String>) -> Self {
        self.services.proof_server = ProofServerMode::Shared { url: url.into() };
        self
    }

    /// Skip the image-pull pass. Useful when the caller has already
    /// populated images (e.g. CI cache warm-up step) and wants to
    /// shave a few seconds off cold-start.
    #[must_use]
    pub fn skip_pull(mut self, skip: bool) -> Self {
        self.skip_pull = skip;
        self
    }

    /// Try to start from a warm-cached image set with an
    /// **explicitly-supplied** cache key. Use [`Self::try_warm_cache_auto`]
    /// to derive the key automatically from the spec.
    #[must_use]
    pub fn try_warm_cache(mut self, cache_key: impl Into<String>) -> Self {
        self.try_warm_cache = Some(WarmCacheRequest::Explicit(cache_key.into()));
        self
    }

    /// Try to start from a warm-cached image set, deriving the cache
    /// key automatically from the resolved spec's image refs +
    /// `marker`. Bumps to either node/indexer image (tag or `@sha256`
    /// digest) auto-invalidate the cache. The marker lets callers
    /// segregate caches across chain-config flavours (e.g. distinct
    /// genesis files). See [`crate::warm_cache::derive_cache_key`].
    #[must_use]
    pub fn try_warm_cache_auto(mut self, marker: impl Into<String>) -> Self {
        self.try_warm_cache = Some(WarmCacheRequest::Auto(marker.into()));
        self
    }

    /// Override the per-service readiness deadline. Default 180s.
    #[must_use]
    pub fn readiness_timeout(mut self, dur: Duration) -> Self {
        self.readiness_timeout = Some(dur);
        self
    }
}

/// Live sandbox handle. Drop removes the containers + network unless
/// [`Sandbox::detach`] was called first.
#[derive(Debug)]
pub struct Sandbox {
    docker: Docker,
    spec: HarnessSpec,
    ports: SandboxPorts,
    /// Resolved proof-server URL. `None` only when
    /// [`ProofServerMode::Disabled`] was selected. For
    /// [`ProofServerMode::Shared`] this is the externally-supplied
    /// URL; for [`ProofServerMode::Included`] it's
    /// `http://127.0.0.1:<assigned>`.
    proof_server_url: Option<String>,
    keep: bool,
    /// True when the sandbox booted from a warm-cached image set
    /// (see [`SandboxBuilder::try_warm_cache`]). Callers can use
    /// this to skip cold-only steps (e.g. dust accrual wait) on the
    /// warm path.
    warm_started: bool,
    /// Cache key the warm-cache machinery resolved at start time
    /// (auto-derived or caller-explicit). `Some` whenever a warm
    /// cache request was made; `None` otherwise. The same key feeds
    /// [`Sandbox::commit_warm_snapshot`] post-bring-up so commit +
    /// next-start align.
    resolved_cache_key: Option<String>,
}

impl Sandbox {
    /// Spin up a fresh sandbox with default images + ephemeral ports.
    /// Equivalent to `Sandbox::start_with(SandboxBuilder::new()).await`.
    pub async fn start() -> Result<Self> {
        Self::start_with(SandboxBuilder::new()).await
    }

    /// Spin up a fresh sandbox using the supplied builder.
    pub async fn start_with(builder: SandboxBuilder) -> Result<Self> {
        let docker = orchestrator::connect()?;
        let mut spec = build_unique_spec(&builder.overrides, &builder.services);

        if spec.services.is_empty() {
            anyhow::bail!("sandbox needs at least one service enabled");
        }

        // Warm-cache lookup — swap stock `image_ref` for warm tags
        // when present. Skips the pull pass too (warm images live
        // locally; pulling them from a registry would fail). Cache
        // key is either caller-explicit or auto-derived from the
        // spec's image refs.
        let resolved_cache_key = builder.try_warm_cache.as_ref().map(|req| match req {
            WarmCacheRequest::Explicit(k) => k.clone(),
            WarmCacheRequest::Auto(marker) => {
                crate::warm_cache::derive_cache_key(&spec, marker)
            }
        });
        let warm_started = if let Some(cache_key) = resolved_cache_key.as_deref() {
            if crate::warm_cache::has_warm_images(&docker, cache_key)
                .await
                .unwrap_or(false)
            {
                for svc in spec.services.iter_mut() {
                    if crate::warm_cache::WARM_SERVICE_KEYS.contains(&svc.key) {
                        svc.image_ref =
                            crate::warm_cache::warm_image_ref(svc.key, cache_key);
                        // Warm images come from local cache, never
                        // need digest verification — the cache key
                        // already pins the content.
                        svc.digest = None;
                    }
                }
                true
            } else {
                false
            }
        } else {
            false
        };

        if !builder.skip_pull && !warm_started {
            orchestrator::pull_all(&docker, &spec)
                .await
                .context("sandbox pull")?;
        }
        orchestrator::ensure_network(&docker, &spec)
            .await
            .context("sandbox network")?;
        orchestrator::create_and_start_all(&docker, &spec)
            .await
            .context("sandbox start")?;

        let deadline = builder
            .readiness_timeout
            .unwrap_or(Duration::from_secs(180));
        await_readiness(&docker, &spec, deadline).await?;

        let ports = resolve_ports(&docker, &spec).await?;
        let proof_server_url = match &builder.services.proof_server {
            ProofServerMode::Included => ports
                .proof_server_http
                .map(|p| format!("http://127.0.0.1:{p}")),
            ProofServerMode::Shared { url } => Some(url.clone()),
            ProofServerMode::Disabled => None,
        };
        Ok(Self {
            docker,
            spec,
            ports,
            proof_server_url,
            keep: false,
            warm_started,
            resolved_cache_key,
        })
    }

    /// Cache key the warm-cache machinery resolved at start time.
    /// `Some` whenever [`SandboxBuilder::try_warm_cache`] or
    /// [`SandboxBuilder::try_warm_cache_auto`] was passed; `None`
    /// otherwise. Pass to [`Self::commit_warm_snapshot`] (or just
    /// call [`Self::commit_resolved_warm_snapshot`]) so the commit
    /// goes to the same key the next start will look up.
    #[must_use]
    pub fn resolved_cache_key(&self) -> Option<&str> {
        self.resolved_cache_key.as_deref()
    }

    /// Convenience: commit using the cache key the start resolved.
    /// No-op when no cache request was made.
    pub async fn commit_resolved_warm_snapshot(&self) -> Result<()> {
        if let Some(key) = &self.resolved_cache_key {
            self.commit_warm_snapshot(key).await?;
        }
        Ok(())
    }

    /// True when this sandbox booted from a warm-cached image set
    /// (`SandboxBuilder::try_warm_cache(...)` matched). Use it to
    /// skip cold-only steps in callers (e.g. dust accrual wait,
    /// initial chain-warm-up wait).
    #[must_use]
    pub fn was_warm_started(&self) -> bool {
        self.warm_started
    }

    /// Commit the running indexer + node containers to a warm image
    /// set tagged with `cache_key`. Subsequent
    /// `Sandbox::start_with(SandboxBuilder::new().try_warm_cache(cache_key))`
    /// boots from these tagged images, skipping the cold-start work
    /// already baked in (block production warm-up + alice's dust
    /// accrual).
    pub async fn commit_warm_snapshot(&self, cache_key: &str) -> Result<()> {
        crate::warm_cache::commit_warm_images(&self.docker, &self.spec, cache_key).await
    }

    /// URL the node's RPC endpoint is listening on. `None` if the
    /// node service was disabled.
    #[must_use]
    pub fn node_rpc_url(&self) -> Option<String> {
        self.ports
            .node_rpc
            .map(|p| format!("http://127.0.0.1:{p}"))
    }

    /// URL the indexer's HTTP endpoint is listening on. `None` if the
    /// indexer service was disabled.
    #[must_use]
    pub fn indexer_http_url(&self) -> Option<String> {
        self.ports
            .indexer_http
            .map(|p| format!("http://127.0.0.1:{p}"))
    }

    /// URL the proof server is listening on. `None` if the proof
    /// server is disabled (in-process proving). For shared mode,
    /// returns the URL the caller supplied via
    /// [`SandboxBuilder::with_shared_proof_server`] verbatim.
    #[must_use]
    pub fn proof_server_url(&self) -> Option<&str> {
        self.proof_server_url.as_deref()
    }

    /// Resolved host ports.
    #[must_use]
    pub fn ports(&self) -> SandboxPorts {
        self.ports
    }

    /// Underlying spec — exposes container names, network name, etc.
    /// for tests that need to drive the orchestrator directly.
    #[must_use]
    pub fn spec(&self) -> &HarnessSpec {
        &self.spec
    }

    /// Underlying Docker handle. Pub so callers can run advanced ops
    /// (e.g. exec into a container, tail logs) without re-connecting.
    #[must_use]
    pub fn docker(&self) -> &Docker {
        &self.docker
    }

    /// Detach the sandbox so containers persist past `Drop`. Use only
    /// for debugging — the caller is responsible for manual cleanup
    /// (`docker rm -f <container>` or `moonproof dev stop`).
    pub fn detach(mut self) {
        self.keep = true;
        // Forget so Drop doesn't run.
        let docker = std::mem::replace(&mut self.docker, fake_docker());
        let spec = std::mem::replace(&mut self.spec, fake_spec());
        std::mem::forget(self);
        drop(docker);
        drop(spec);
    }

    /// Stop and remove the sandbox immediately. Returns once Docker
    /// confirms the containers are gone. Calling this is optional —
    /// `Drop` does the same on a best-effort basis — but the explicit
    /// form propagates errors instead of swallowing them.
    pub async fn shutdown(mut self) -> Result<()> {
        let res = orchestrator::stop_and_remove_all(&self.docker, &self.spec, true).await;
        self.keep = true; // suppress Drop's redundant teardown
        res
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        if self.keep {
            return;
        }
        // Async teardown without needing a tokio context: spawn a
        // dedicated thread with its own current-thread runtime, and
        // join it so the process doesn't exit while containers are
        // still around. Bounded by `DROP_TEARDOWN_TIMEOUT` so a hung
        // Docker daemon can't block exit indefinitely.
        let docker = self.docker.clone();
        let spec = self.spec.clone();
        let handle = std::thread::spawn(move || {
            let Ok(rt) = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            else {
                return;
            };
            let _ = rt.block_on(async {
                tokio::time::timeout(
                    DROP_TEARDOWN_TIMEOUT,
                    orchestrator::stop_and_remove_all(&docker, &spec, true),
                )
                .await
            });
        });
        // Best-effort join. If the teardown thread overruns, the
        // OS reclaims it on process exit; we don't want to block the
        // calling thread past the Drop budget either.
        let _ = handle.join();
    }
}

// ---------------------------------------------------------------------------
// Internal helpers
// ---------------------------------------------------------------------------

/// Build a spec where every container_name + the docker_network are
/// prefixed with [`SANDBOX_PREFIX`] and suffixed with a fresh UUID,
/// and every PortMapping's `host` is `0` so Docker assigns ephemeral
/// ports. Filters services per `services` config — disabled services
/// drop out of the spec entirely (no container created), and the
/// `Shared` proof-server mode also drops the local proof-server
/// container.
///
/// The dual prefix-and-suffix scheme means:
/// - Two parallel sandboxes never collide (unique UUID suffix).
/// - [`cleanup_stale_sandboxes`] can find leftovers from crashed
///   tests by prefix, without touching user-owned `moonproof dev`
///   containers.
fn build_unique_spec(overrides: &SpecOverrides, services: &SandboxServices) -> HarnessSpec {
    let suffix = Uuid::new_v4().simple().to_string();
    let suffix = &suffix[..12]; // first 12 hex chars — collision-resistant enough
    let mut spec = default_spec_with_overrides(overrides);
    spec.docker_network = format!("{SANDBOX_PREFIX}-net-{suffix}");
    let want_proof = matches!(services.proof_server, ProofServerMode::Included);
    spec.services.retain(|s| match s.key {
        "node" => services.node,
        "indexer" => services.indexer,
        "proof-server" => want_proof,
        _ => true,
    });
    // Strip dependencies on services that no longer exist (so topo
    // sort + readiness don't dangle).
    let kept: std::collections::HashSet<&'static str> =
        spec.services.iter().map(|s| s.key).collect();
    for svc in &mut spec.services {
        svc.container_name = format!("{SANDBOX_PREFIX}-{}-{suffix}", svc.key);
        svc.depends_on.retain(|d| kept.contains(d));
        svc.ports = svc
            .ports
            .iter()
            .map(|p| PortMapping {
                host: 0,
                container: p.container,
            })
            .collect();
    }
    spec
}

/// Remove every container whose name starts with [`SANDBOX_PREFIX`]
/// and every Docker network with the same prefix. Use at the start
/// of a CI job to clean up leftovers from a previously-aborted run,
/// or on demand to recover after a panic that bypassed `Drop`.
///
/// Idempotent — safe to call multiple times. Returns the count of
/// containers + networks removed.
pub async fn cleanup_stale_sandboxes(docker: &Docker) -> Result<StaleCleanupReport> {
    let mut removed_containers = 0usize;
    let list_opts = ListContainersOptionsBuilder::default().all(true).build();
    let containers = docker
        .list_containers(Some(list_opts))
        .await
        .context("listing containers for stale-sandbox cleanup")?;

    let prefix_match = format!("/{SANDBOX_PREFIX}-");
    let to_remove: Vec<String> = containers
        .iter()
        .filter_map(|c| c.names.as_ref())
        .flat_map(|names| names.iter().cloned())
        .filter(|n| n.starts_with(&prefix_match))
        .map(|n| n.trim_start_matches('/').to_owned())
        .collect();

    let remove_opts = RemoveContainerOptionsBuilder::default()
        .force(true)
        .v(true)
        .build();
    let removals = to_remove.iter().map(|name| {
        let opts = remove_opts.clone();
        async move {
            // best effort — a container we just listed may have been
            // removed by a concurrent cleanup since
            let _ = docker.remove_container(name, Some(opts)).await;
        }
    });
    join_all(removals).await;
    removed_containers += to_remove.len();

    let mut removed_networks = 0usize;
    let networks = docker
        .list_networks(None)
        .await
        .context("listing networks for stale-sandbox cleanup")?;
    let net_prefix = format!("{SANDBOX_PREFIX}-net-");
    for net in networks {
        if let Some(name) = net.name.as_deref() {
            if name.starts_with(&net_prefix) {
                let _ = docker.remove_network(name).await;
                removed_networks += 1;
            }
        }
    }

    Ok(StaleCleanupReport {
        removed_containers,
        removed_networks,
    })
}

/// Result of [`cleanup_stale_sandboxes`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StaleCleanupReport {
    pub removed_containers: usize,
    pub removed_networks: usize,
}

/// Run readiness probes for each service in parallel, error if any
/// service misses its deadline.
async fn await_readiness(docker: &Docker, spec: &HarnessSpec, deadline: Duration) -> Result<()> {
    let mut joinset = tokio::task::JoinSet::new();
    for svc in &spec.services {
        let docker = docker.clone();
        let container = svc.container_name.clone();
        let key = svc.key.to_owned();
        let signal = svc.readiness.clone();
        joinset.spawn(async move {
            let result = match signal {
                ReadinessSignal::HttpHealth(url) => health::wait_for_http_health(&url, deadline).await,
                ReadinessSignal::LogPattern(pattern) => {
                    health::wait_for_log_pattern(&docker, &container, &pattern, deadline).await
                }
            };
            (key, result)
        });
    }
    while let Some(joined) = joinset.join_next().await {
        let (key, result) = joined.context("joining readiness task")?;
        result.with_context(|| format!("readiness probe for {key} failed"))?;
    }
    Ok(())
}

/// Inspect every running container and read back the assigned
/// ephemeral host ports. Returns `None` for services that aren't in
/// the spec (disabled by [`SandboxServices`]).
async fn resolve_ports(docker: &Docker, spec: &HarnessSpec) -> Result<SandboxPorts> {
    let node = read_assigned_port_opt(docker, spec, "node").await?;
    let indexer = read_assigned_port_opt(docker, spec, "indexer").await?;
    let proof = read_assigned_port_opt(docker, spec, "proof-server").await?;
    Ok(SandboxPorts {
        node_rpc: node,
        indexer_http: indexer,
        proof_server_http: proof,
    })
}

async fn read_assigned_port_opt(
    docker: &Docker,
    spec: &HarnessSpec,
    key: &str,
) -> Result<Option<u16>> {
    if spec.service(key).is_none() {
        return Ok(None);
    }
    Ok(Some(read_assigned_port(docker, spec, key).await?))
}

async fn read_assigned_port(docker: &Docker, spec: &HarnessSpec, key: &str) -> Result<u16> {
    let svc = spec
        .service(key)
        .ok_or_else(|| anyhow!("sandbox spec missing service {key}"))?;
    let info = orchestrator::inspect_by_name(docker, &svc.container_name)
        .await?
        .ok_or_else(|| anyhow!("container {} not found post-start", svc.container_name))?;
    let port_map = info
        .network_settings
        .as_ref()
        .and_then(|ns| ns.ports.as_ref())
        .ok_or_else(|| anyhow!("container {} has no port map", svc.container_name))?;

    let want = svc
        .ports
        .first()
        .map(|p| p.container)
        .ok_or_else(|| anyhow!("service {key} has no port mapping"))?;
    let key_str = format!("{want}/tcp");

    let bindings = port_map
        .get(&key_str)
        .and_then(|opt| opt.as_ref())
        .ok_or_else(|| anyhow!("container {} not bound on {want}/tcp", svc.container_name))?;
    let assigned = bindings
        .iter()
        .find_map(|b| b.host_port.as_ref())
        .ok_or_else(|| anyhow!("container {} {want}/tcp has no HostPort", svc.container_name))?;
    assigned
        .parse::<u16>()
        .with_context(|| format!("parsing assigned port {assigned}"))
}

// `Drop` needs to take ownership of `docker` + `spec` for a teardown
// thread. `detach` swaps in these dummies before `mem::forget` — they
// must be cheap to construct since detach is the success path.
fn fake_docker() -> Docker {
    // `connect_with_local_defaults` is the cheapest way to mint a
    // Docker handle without actually round-tripping. The handle isn't
    // used after detach (we mem::forget it).
    Docker::connect_with_local_defaults().expect("local docker handle for fake")
}

fn fake_spec() -> HarnessSpec {
    HarnessSpec {
        network_id: String::new(),
        docker_network: String::new(),
        services: Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn build_unique_spec_mangles_names() {
        let spec_a = build_unique_spec(&SpecOverrides::default(), &SandboxServices::default());
        let spec_b = build_unique_spec(&SpecOverrides::default(), &SandboxServices::default());
        assert_ne!(spec_a.docker_network, spec_b.docker_network);
        for svc_a in &spec_a.services {
            let svc_b = spec_b.service(svc_a.key).expect("service exists in both");
            assert_ne!(svc_a.container_name, svc_b.container_name);
        }
    }

    #[test]
    fn build_unique_spec_assigns_ephemeral_host_ports() {
        let spec = build_unique_spec(&SpecOverrides::default(), &SandboxServices::default());
        for svc in &spec.services {
            for p in &svc.ports {
                assert_eq!(
                    p.host, 0,
                    "service {} should request ephemeral host port",
                    svc.key
                );
            }
        }
    }

    #[test]
    fn build_unique_spec_keeps_default_service_keys() {
        let spec = build_unique_spec(&SpecOverrides::default(), &SandboxServices::default());
        let keys: Vec<&'static str> = spec.services.iter().map(|s| s.key).collect();
        assert!(keys.contains(&"node"));
        assert!(keys.contains(&"indexer"));
        assert!(keys.contains(&"proof-server"));
    }

    #[test]
    fn build_unique_spec_drops_proof_server_when_disabled() {
        let spec = build_unique_spec(
            &SpecOverrides::default(),
            &SandboxServices::no_proof_server(),
        );
        let keys: Vec<&'static str> = spec.services.iter().map(|s| s.key).collect();
        assert!(keys.contains(&"node"));
        assert!(keys.contains(&"indexer"));
        assert!(!keys.contains(&"proof-server"));
    }

    #[test]
    fn build_unique_spec_drops_proof_server_when_shared() {
        let spec = build_unique_spec(
            &SpecOverrides::default(),
            &SandboxServices::shared_proof_server("http://shared:6300"),
        );
        let keys: Vec<&'static str> = spec.services.iter().map(|s| s.key).collect();
        assert!(!keys.contains(&"proof-server"));
    }

    #[test]
    fn build_unique_spec_drops_dependencies_on_disabled_services() {
        // Disable node — indexer's depends_on=[node] should drop.
        let services = SandboxServices {
            node: false,
            indexer: true,
            proof_server: ProofServerMode::Disabled,
        };
        let spec = build_unique_spec(&SpecOverrides::default(), &services);
        let indexer = spec.service("indexer").expect("indexer kept");
        assert!(
            indexer.depends_on.is_empty(),
            "indexer should not depend on missing node, got {:?}",
            indexer.depends_on
        );
    }

    #[test]
    fn sandbox_prefix_is_stable() {
        // Downstream tooling (CI cleanup steps, etc.) may grep for
        // this prefix to find leftover sandboxes. Don't change
        // without a release note.
        assert_eq!(SANDBOX_PREFIX, "moonproof-sandbox");
    }
}
