//! bollard-driven orchestrator for the local-dev harness.
//!
//! Connection priority (highest first):
//!   1. `MOONPROOF_DOCKER_HOST` env var (CI override)
//!   2. `DOCKER_HOST`            env var (Docker convention)
//!   3. The active docker CLI context (`DOCKER_CONTEXT`, else
//!      `currentContext` in `$DOCKER_CONFIG/config.json`) — where
//!      desktop Docker distributions register their socket
//!   4. Platform default — Unix socket on Linux/macOS, Named Pipe on
//!      Windows — via `Docker::connect_with_local_defaults`
//!
//! The orchestrator owns: pull, create, start, stop, remove, logs,
//! inspect. Health probes live in [`crate::health`].

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result};
use bollard::container::LogOutput;
use bollard::errors::Error as BollardError;
use bollard::models::{
    ContainerCreateBody, ContainerSummary, EndpointSettings, HostConfig, NetworkCreateRequest,
    NetworkingConfig, PortBinding,
};
use bollard::query_parameters::{
    CreateContainerOptionsBuilder, CreateImageOptionsBuilder, ListContainersOptionsBuilder,
    ListNetworksOptionsBuilder, LogsOptionsBuilder, RemoveContainerOptionsBuilder,
    StopContainerOptionsBuilder,
};
use bollard::Docker;
use futures::Stream;
use futures::StreamExt;
use sha2::{Digest, Sha256};

use super::spec::{HarnessService, HarnessSpec, PortMapping};

const DEFAULT_TIMEOUT_SECS: u64 = 120;

/// Connect to the Docker daemon honouring the documented env-var
/// override chain.
pub fn connect() -> Result<Docker> {
    let explicit = match std::env::var("MOONPROOF_DOCKER_HOST")
        .ok()
        .or_else(|| std::env::var("DOCKER_HOST").ok())
    {
        Some(host) => Some(host),
        None => active_context_host()?,
    };

    if let Some(host) = explicit {
        let path = strip_socket_scheme(&host).to_owned();
        Docker::connect_with_socket(&path, DEFAULT_TIMEOUT_SECS, bollard::API_DEFAULT_VERSION)
            .with_context(|| format!("connecting to docker socket at {path}"))
    } else {
        Docker::connect_with_local_defaults().context("connecting to docker via local defaults")
    }
}

/// The endpoint of the docker CLI's active context, or `None` when
/// that is the built-in `default` context, which stores no endpoint.
fn active_context_host() -> Result<Option<String>> {
    let Some(config_dir) = std::env::var_os("DOCKER_CONFIG")
        .map(PathBuf::from)
        .or_else(|| std::env::home_dir().map(|h| h.join(".docker")))
    else {
        return Ok(None);
    };
    context_host(&config_dir, std::env::var("DOCKER_CONTEXT").ok().as_deref())
}

/// Resolve a docker context's endpoint the way the docker CLI does:
/// `context` if given, else `currentContext` from `config.json`, read
/// from `contexts/meta/<sha256 of the name>/meta.json`. A named context
/// with no readable metadata is an error rather than a silent fall back
/// to the platform default, which would point at a different daemon.
fn context_host(config_dir: &Path, context: Option<&str>) -> Result<Option<String>> {
    let name = if let Some(name) = context {
        name.to_owned()
    } else {
        let path = config_dir.join("config.json");
        let raw = match std::fs::read(&path) {
            Ok(raw) => raw,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e).with_context(|| format!("reading {}", path.display())),
        };
        let config: serde_json::Value =
            serde_json::from_slice(&raw).with_context(|| format!("parsing {}", path.display()))?;
        match config
            .get("currentContext")
            .and_then(serde_json::Value::as_str)
        {
            Some(name) => name.to_owned(),
            None => return Ok(None),
        }
    };
    if name.is_empty() || name == "default" {
        return Ok(None);
    }
    let id = hex::encode(Sha256::digest(name.as_bytes()));
    let path = config_dir.join("contexts/meta").join(id).join("meta.json");
    let raw = std::fs::read(&path)
        .with_context(|| format!("docker context `{name}`: reading {}", path.display()))?;
    let meta: serde_json::Value = serde_json::from_slice(&raw)
        .with_context(|| format!("docker context `{name}`: parsing {}", path.display()))?;
    let host = meta
        .pointer("/Endpoints/docker/Host")
        .and_then(serde_json::Value::as_str)
        .with_context(|| format!("docker context `{name}` names no docker endpoint"))?;
    Ok(Some(host.to_owned()))
}

fn strip_socket_scheme(host: &str) -> &str {
    host.strip_prefix("unix://")
        .or_else(|| host.strip_prefix("npipe://"))
        .unwrap_or(host)
}

/// Pull every image in the spec.
pub async fn pull_all(docker: &Docker, spec: &HarnessSpec) -> Result<()> {
    for svc in &spec.services {
        pull_one(docker, &svc.image_ref, svc.digest.as_deref()).await?;
    }
    Ok(())
}

/// Ensure a Docker bridge network named `spec.docker_network` exists.
/// Idempotent — returns Ok if the network already exists, creates it
/// otherwise. Other harness containers join this network so they can
/// resolve each other by their `key` alias (e.g. the indexer reaches
/// the node container via `ws://node:9944`).
pub async fn ensure_network(docker: &Docker, spec: &HarnessSpec) -> Result<()> {
    let filters: HashMap<String, Vec<String>> =
        [("name".to_owned(), vec![spec.docker_network.clone()])]
            .into_iter()
            .collect();
    let opts = ListNetworksOptionsBuilder::default()
        .filters(&filters)
        .build();
    let existing = docker
        .list_networks(Some(opts))
        .await
        .context("listing docker networks")?;
    if existing
        .iter()
        .any(|n| n.name.as_deref() == Some(spec.docker_network.as_str()))
    {
        return Ok(());
    }
    let req = NetworkCreateRequest {
        name: spec.docker_network.clone(),
        driver: Some("bridge".to_owned()),
        ..Default::default()
    };
    docker
        .create_network(req)
        .await
        .with_context(|| format!("creating docker network {}", spec.docker_network))?;
    Ok(())
}

async fn pull_one(docker: &Docker, image_ref: &str, expected_digest: Option<&str>) -> Result<()> {
    tracing::info!(image = %image_ref, "pulling");
    let opts = CreateImageOptionsBuilder::default()
        .from_image(image_ref)
        .build();
    let mut stream = docker.create_image(Some(opts), None, None);
    while let Some(item) = stream.next().await {
        let info = item.with_context(|| format!("pulling {image_ref}"))?;
        if let Some(status) = info.status {
            tracing::debug!(image = %image_ref, %status, "pull progress");
        }
    }
    if let Some(expected) = expected_digest {
        let inspected = docker
            .inspect_image(
                image_ref,
                None::<bollard::query_parameters::InspectImageOptions>,
            )
            .await
            .with_context(|| format!("inspecting pulled image {image_ref}"))?;
        let matched = inspected
            .repo_digests
            .as_ref()
            .is_some_and(|digests| digests.iter().any(|d| d.contains(expected)));
        if !matched {
            anyhow::bail!(
                "image {image_ref}: expected digest {expected} not present in repo digests \
                 reported by daemon; refusing to use unverified image"
            );
        }
    } else {
        tracing::warn!(
            image = %image_ref,
            "no digest pinned for image; supply-chain verification skipped"
        );
    }
    Ok(())
}

/// Create + start every service in topological order over each
/// service's `depends_on` keys. Every container is attached to
/// `spec.docker_network` with its service `key` as a network alias
/// so peers resolve it by hostname. Errors with a diagnostic that
/// names the offending service if the dependency graph has a cycle
/// or references an unknown key.
///
/// A service is only started once every service it depends on has
/// passed its readiness probe, each probe bounded by
/// `dependency_timeout` — the indexer aborts its whole process if the
/// node hasn't produced block 1 by the time it connects.
pub async fn create_and_start_all(
    docker: &Docker,
    spec: &HarnessSpec,
    dependency_timeout: Duration,
) -> Result<()> {
    let order = topo_sort(spec)?;
    for svc in &order {
        for dep_key in &svc.depends_on {
            let dep = order
                .iter()
                .find(|s| s.key == *dep_key)
                .ok_or_else(|| anyhow::anyhow!("service {dep_key} disappeared during start"))?;
            crate::health::wait_for_signal(
                docker,
                &dep.container_name,
                &dep.readiness,
                dependency_timeout,
            )
            .await
            .with_context(|| format!("waiting for {dep_key} before starting {}", svc.key))?;
        }
        create_and_start(docker, &spec.docker_network, svc).await?;
    }
    Ok(())
}

/// Kahn's algorithm. Returns services in start order: a service
/// appears after every service named in its `depends_on`.
fn topo_sort(spec: &HarnessSpec) -> Result<Vec<&HarnessService>> {
    use std::collections::{HashMap, HashSet, VecDeque};

    let mut indegree: HashMap<&str, usize> = spec.services.iter().map(|s| (s.key, 0)).collect();
    let mut reverse_edges: HashMap<&str, Vec<&str>> = HashMap::new();
    for svc in &spec.services {
        for dep in &svc.depends_on {
            if spec.service(dep).is_none() {
                anyhow::bail!("service {} depends_on unknown service key {}", svc.key, dep);
            }
            *indegree.get_mut(svc.key).unwrap() += 1;
            reverse_edges.entry(*dep).or_default().push(svc.key);
        }
    }

    let mut queue: VecDeque<&str> = indegree
        .iter()
        .filter_map(|(k, &deg)| if deg == 0 { Some(*k) } else { None })
        .collect();
    let mut visited: HashSet<&str> = HashSet::new();
    let mut order: Vec<&HarnessService> = Vec::with_capacity(spec.services.len());

    while let Some(key) = queue.pop_front() {
        if !visited.insert(key) {
            continue;
        }
        let svc = spec
            .services
            .iter()
            .find(|s| s.key == key)
            .ok_or_else(|| anyhow::anyhow!("service {key} disappeared during topo sort"))?;
        order.push(svc);
        if let Some(downstream) = reverse_edges.get(key) {
            for next in downstream {
                let entry = indegree.get_mut(*next).unwrap();
                *entry = entry.saturating_sub(1);
                if *entry == 0 {
                    queue.push_back(*next);
                }
            }
        }
    }

    if order.len() != spec.services.len() {
        let unresolved: Vec<&str> = spec
            .services
            .iter()
            .map(|s| s.key)
            .filter(|k| !visited.contains(*k))
            .collect();
        anyhow::bail!("depends_on cycle detected; unresolved services: {unresolved:?}");
    }
    Ok(order)
}

async fn create_and_start(
    docker: &Docker,
    docker_network: &str,
    svc: &HarnessService,
) -> Result<()> {
    // Idempotent start: if a container with this name already exists,
    // start it (no-op if already running). The image-pin mismatch
    // case is reported and refused — the caller should `dev stop` +
    // restart to pick up a new pin.
    if let Some(existing) = inspect_by_name(docker, &svc.container_name).await? {
        // The top-level `image` field is the resolved image-id sha;
        // the original `image:tag` reference the container was
        // created with lives on `Config.Image`. Compare against that.
        let existing_image_ref = existing
            .config
            .as_ref()
            .and_then(|c| c.image.clone())
            .unwrap_or_default();
        if !existing_image_ref.is_empty() && existing_image_ref != svc.image_ref {
            tracing::warn!(
                container = %svc.container_name,
                existing = %existing_image_ref,
                wanted = %svc.image_ref,
                "container exists with a different image pin; leaving it as-is. \
                 Run `moonproof dev stop` first to recreate against the new pin"
            );
        }
        let state = existing
            .state
            .as_ref()
            .and_then(|s| s.status.as_ref().map(ToString::to_string))
            .unwrap_or_default();
        if state != "running" {
            docker
                .start_container(
                    &svc.container_name,
                    None::<bollard::query_parameters::StartContainerOptions>,
                )
                .await
                .with_context(|| format!("starting existing container {}", svc.container_name))?;
        }
        return Ok(());
    }

    let exposed_ports = svc
        .ports
        .iter()
        .map(|p| format!("{}/tcp", p.container))
        .collect::<Vec<_>>();
    let port_bindings = build_port_bindings(&svc.ports);
    let env = svc
        .env
        .iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>();

    let host_config = HostConfig {
        port_bindings: Some(port_bindings),
        ..Default::default()
    };

    let endpoints: HashMap<String, EndpointSettings> = [(
        docker_network.to_owned(),
        EndpointSettings {
            aliases: Some(vec![svc.key.to_owned()]),
            ..Default::default()
        },
    )]
    .into_iter()
    .collect();
    let networking_config = NetworkingConfig {
        endpoints_config: Some(endpoints),
    };

    let body = ContainerCreateBody {
        image: Some(svc.image_ref.clone()),
        cmd: if svc.command.is_empty() {
            None
        } else {
            Some(svc.command.clone())
        },
        env: Some(env),
        exposed_ports: Some(exposed_ports),
        host_config: Some(host_config),
        networking_config: Some(networking_config),
        ..Default::default()
    };

    let opts = CreateContainerOptionsBuilder::default()
        .name(&svc.container_name)
        .build();
    docker
        .create_container(Some(opts), body)
        .await
        .with_context(|| format!("creating container {}", svc.container_name))?;
    docker
        .start_container(
            &svc.container_name,
            None::<bollard::query_parameters::StartContainerOptions>,
        )
        .await
        .with_context(|| format!("starting container {}", svc.container_name))?;
    Ok(())
}

/// Look up a container by name. Returns `None` on 404, `Err` on any
/// other failure. Pub so the [`crate::sandbox`] module can read back
/// host-port assignments after a stack starts.
pub async fn inspect_by_name(
    docker: &Docker,
    name: &str,
) -> Result<Option<bollard::models::ContainerInspectResponse>> {
    match docker.inspect_container(name, None).await {
        Ok(info) => Ok(Some(info)),
        Err(BollardError::DockerResponseServerError {
            status_code: 404, ..
        }) => Ok(None),
        Err(e) => Err(anyhow::anyhow!(e).context(format!("inspecting container {name}"))),
    }
}

fn build_port_bindings(ports: &[PortMapping]) -> HashMap<String, Option<Vec<PortBinding>>> {
    ports
        .iter()
        .map(|p| {
            (
                format!("{}/tcp", p.container),
                Some(vec![PortBinding {
                    host_ip: Some("127.0.0.1".to_owned()),
                    host_port: Some(p.host.to_string()),
                }]),
            )
        })
        .collect()
}

/// Stop + remove every service in reverse topological order so each
/// service is gone before its dependencies. With
/// `drop_volumes = true`, the Docker network is also removed (so the
/// next `start` builds a fresh network with no stale state).
pub async fn stop_and_remove_all(
    docker: &Docker,
    spec: &HarnessSpec,
    drop_volumes: bool,
) -> Result<()> {
    let mut order = topo_sort(spec)?;
    order.reverse();
    for svc in order {
        stop_and_remove(docker, &svc.container_name, drop_volumes).await?;
    }
    if drop_volumes {
        // Best-effort: a network with active endpoints can't be
        // removed; we already stopped + removed the containers above.
        let _ = docker.remove_network(&spec.docker_network).await;
    }
    Ok(())
}

async fn stop_and_remove(docker: &Docker, name: &str, drop_volumes: bool) -> Result<()> {
    let stop_opts = StopContainerOptionsBuilder::default().t(10).build();
    let _ = docker.stop_container(name, Some(stop_opts)).await;
    let remove_opts = RemoveContainerOptionsBuilder::default()
        .force(true)
        .v(drop_volumes)
        .build();
    let _ = docker.remove_container(name, Some(remove_opts)).await;
    Ok(())
}

/// List the harness containers that are currently visible to the
/// daemon (regardless of state). Used by `dev status`.
pub async fn list_harness_containers(
    docker: &Docker,
    spec: &HarnessSpec,
) -> Result<Vec<ContainerSummary>> {
    let mut wanted_names = Vec::new();
    for svc in &spec.services {
        wanted_names.push(format!("/{}", svc.container_name));
    }
    let mut filters: HashMap<String, Vec<String>> = HashMap::new();
    filters.insert("name".to_owned(), wanted_names);
    let opts = ListContainersOptionsBuilder::default()
        .all(true)
        .filters(&filters)
        .build();
    let summaries = docker
        .list_containers(Some(opts))
        .await
        .context("listing containers")?;
    Ok(summaries)
}

/// Tail logs for one container.
pub fn tail_logs(
    docker: &Docker,
    container: &str,
    follow: bool,
    tail: usize,
    since: Option<Duration>,
) -> impl Stream<Item = Result<LogOutput, BollardError>> + use<> {
    let mut builder = LogsOptionsBuilder::default()
        .stdout(true)
        .stderr(true)
        .follow(follow)
        .tail(&tail.to_string());
    if let Some(d) = since {
        let secs: i64 = i64::try_from(d.as_secs()).unwrap_or(i64::MAX);
        let unix_now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX));
        let cutoff_i32: i32 = i32::try_from(unix_now.saturating_sub(secs)).unwrap_or(i32::MAX);
        builder = builder.since(cutoff_i32);
    }
    let opts = builder.build();
    docker.logs(container, Some(opts))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::spec::{default_spec, HarnessService, ReadinessSignal};

    fn synthetic(key: &'static str, depends_on: Vec<&'static str>) -> HarnessService {
        HarnessService {
            key,
            container_name: format!("midnight-{key}"),
            image_ref: format!("img:{key}"),
            digest: None,
            command: vec![],
            ports: vec![],
            env: vec![],
            depends_on,
            readiness: ReadinessSignal::LogPattern(".".to_owned()),
        }
    }

    fn write_context(config_dir: &Path, name: &str, host: &str) {
        let id = hex::encode(Sha256::digest(name.as_bytes()));
        let dir = config_dir.join("contexts/meta").join(id);
        std::fs::create_dir_all(&dir).unwrap();
        let meta = serde_json::json!({
            "Name": name,
            "Endpoints": { "docker": { "Host": host } },
        });
        std::fs::write(dir.join("meta.json"), meta.to_string()).unwrap();
    }

    #[test]
    fn context_host_follows_current_context() {
        let dir = tempfile::tempdir().unwrap();
        write_context(dir.path(), "colima", "unix:///tmp/colima.sock");
        std::fs::write(
            dir.path().join("config.json"),
            r#"{"currentContext":"colima"}"#,
        )
        .unwrap();
        assert_eq!(
            context_host(dir.path(), None).unwrap().as_deref(),
            Some("unix:///tmp/colima.sock")
        );
    }

    #[test]
    fn context_host_prefers_the_named_context() {
        let dir = tempfile::tempdir().unwrap();
        write_context(dir.path(), "colima", "unix:///tmp/colima.sock");
        write_context(dir.path(), "orbstack", "unix:///tmp/orb.sock");
        std::fs::write(
            dir.path().join("config.json"),
            r#"{"currentContext":"colima"}"#,
        )
        .unwrap();
        assert_eq!(
            context_host(dir.path(), Some("orbstack"))
                .unwrap()
                .as_deref(),
            Some("unix:///tmp/orb.sock")
        );
    }

    #[test]
    fn context_host_is_none_for_the_default_context_or_no_config() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(context_host(dir.path(), None).unwrap(), None);
        std::fs::write(
            dir.path().join("config.json"),
            r#"{"currentContext":"default"}"#,
        )
        .unwrap();
        assert_eq!(context_host(dir.path(), None).unwrap(), None);
        std::fs::write(dir.path().join("config.json"), "{}").unwrap();
        assert_eq!(context_host(dir.path(), None).unwrap(), None);
    }

    #[test]
    fn context_host_refuses_a_context_without_metadata() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("config.json"),
            r#"{"currentContext":"gone"}"#,
        )
        .unwrap();
        assert!(context_host(dir.path(), None).is_err());
    }

    #[test]
    fn topo_sort_returns_default_spec_in_dependency_order() {
        let spec = default_spec();
        let order = topo_sort(&spec).unwrap();
        let keys: Vec<&str> = order.iter().map(|s| s.key).collect();
        let node_idx = keys.iter().position(|k| *k == "node").unwrap();
        let indexer_idx = keys.iter().position(|k| *k == "indexer").unwrap();
        assert!(node_idx < indexer_idx);
    }

    #[test]
    fn topo_sort_detects_unknown_depends_on_target() {
        let spec = HarnessSpec {
            network_id: "x".to_owned(),
            docker_network: "x".to_owned(),
            services: vec![synthetic("a", vec!["nope"])],
        };
        let r = topo_sort(&spec);
        let err = r.expect_err("unknown dep should fail");
        assert!(format!("{err}").contains("unknown service key"));
    }

    #[test]
    fn topo_sort_detects_cycle() {
        // a -> b -> a
        let spec = HarnessSpec {
            network_id: "x".to_owned(),
            docker_network: "x".to_owned(),
            services: vec![synthetic("a", vec!["b"]), synthetic("b", vec!["a"])],
        };
        let r = topo_sort(&spec);
        let err = r.expect_err("cycle should fail");
        assert!(format!("{err}").contains("cycle"));
    }

    #[test]
    fn topo_sort_reverses_for_shutdown_correctness() {
        // Verify start order != input order: define services in
        // reverse-dep order and check topo_sort still puts the leaf
        // first.
        let spec = HarnessSpec {
            network_id: "x".to_owned(),
            docker_network: "x".to_owned(),
            services: vec![
                synthetic("dependent", vec!["root"]),
                synthetic("root", vec![]),
            ],
        };
        let order = topo_sort(&spec).unwrap();
        assert_eq!(order[0].key, "root");
        assert_eq!(order[1].key, "dependent");
    }

    #[test]
    fn strip_socket_scheme_drops_unix_prefix() {
        assert_eq!(
            strip_socket_scheme("unix:///var/run/docker.sock"),
            "/var/run/docker.sock"
        );
        assert_eq!(
            strip_socket_scheme("/var/run/docker.sock"),
            "/var/run/docker.sock"
        );
        assert_eq!(
            strip_socket_scheme("npipe:////./pipe/docker_engine"),
            "//./pipe/docker_engine"
        );
    }

    #[test]
    fn build_port_bindings_targets_loopback() {
        let ports = vec![PortMapping {
            host: 9944,
            container: 9944,
        }];
        let map = build_port_bindings(&ports);
        let bindings = map.get("9944/tcp").unwrap().as_ref().unwrap();
        assert_eq!(bindings[0].host_ip.as_deref(), Some("127.0.0.1"));
        assert_eq!(bindings[0].host_port.as_deref(), Some("9944"));
    }
}
