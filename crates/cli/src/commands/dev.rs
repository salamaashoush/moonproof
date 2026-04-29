//! `moonproof dev` subcommand handlers.

use std::time::Duration;

use anyhow::{Context, Result};
use bollard::container::LogOutput;
use bollard::Docker;
use futures::StreamExt;

use crate::cli::{
    DevArgs, DevCommand, DevLogsArgs, DevStartArgs, DevStatusArgs, DevStopArgs, DevSyncSchemaArgs,
};
use crate::dev::{compose_yaml, health, orchestrator, spec};

pub fn run(args: DevArgs) -> Result<()> {
    match args.command {
        DevCommand::Start(a) => run_async(start(a)),
        DevCommand::Stop(a) => run_async(stop(a)),
        DevCommand::Status(a) => run_async(status(a)),
        DevCommand::Reset => run_async(reset()),
        DevCommand::Logs(a) => run_async(logs(a)),
        DevCommand::Pull => run_async(pull()),
        DevCommand::ComposeYaml => emit_compose_yaml(),
        DevCommand::SyncSchema(a) => run_async(sync_schema(a)),
    }
}

fn run_async<F: std::future::Future<Output = Result<()>>>(fut: F) -> Result<()> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .context("building tokio runtime")?;
    rt.block_on(fut)
}

async fn start(args: DevStartArgs) -> Result<()> {
    let docker = orchestrator::connect()?;
    let spec = spec::default_spec();

    tracing::info!(network = %spec.docker_network, "ensuring docker network");
    orchestrator::ensure_network(&docker, &spec).await?;

    tracing::info!("pulling harness images");
    orchestrator::pull_all(&docker, &spec).await?;

    tracing::info!("creating + starting containers");
    orchestrator::create_and_start_all(&docker, &spec).await?;

    if args.no_wait {
        tracing::info!("--no-wait set; skipping readiness probes");
        return Ok(());
    }

    wait_for_ready(&docker, &spec).await?;

    if args.foreground {
        stream_aggregated_logs(&docker, &spec).await?;
    }
    Ok(())
}

async fn stop(args: DevStopArgs) -> Result<()> {
    let docker = orchestrator::connect()?;
    let spec = spec::default_spec();
    orchestrator::stop_and_remove_all(&docker, &spec, args.volumes).await
}

async fn status(args: DevStatusArgs) -> Result<()> {
    let docker = orchestrator::connect()?;
    let spec = spec::default_spec();
    let summaries = orchestrator::list_harness_containers(&docker, &spec).await?;

    if args.json {
        let payload = serde_json::json!({
            "chain_network_id": spec.network_id,
            "docker_network": spec.docker_network,
            "services": summaries.iter().map(|c| {
                serde_json::json!({
                    "names": c.names,
                    "state": c.state,
                    "status": c.status,
                    "image": c.image,
                })
            }).collect::<Vec<_>>(),
        });
        println!("{}", serde_json::to_string_pretty(&payload)?);
    } else {
        println!("chain network: {}", spec.network_id);
        println!("docker network: {}", spec.docker_network);
        for svc in &spec.services {
            let summary = summaries
                .iter()
                .find(|c| matches_name(c, &svc.container_name));
            let state = summary
                .and_then(|c| c.state.as_ref().map(ToString::to_string))
                .unwrap_or_else(|| "absent".to_owned());
            println!("{:<14} {state}", svc.container_name);
        }
    }

    let any_down = spec.services.iter().any(|svc| {
        let s = summaries
            .iter()
            .find(|c| matches_name(c, &svc.container_name));
        let running = s
            .and_then(|c| c.state.as_ref())
            .is_some_and(|state| state.to_string() == "running");
        !running
    });
    if any_down {
        std::process::exit(1);
    }
    Ok(())
}

fn matches_name(summary: &bollard::models::ContainerSummary, container_name: &str) -> bool {
    summary
        .names
        .as_ref()
        .map(|names| names.iter().any(|n| n == &format!("/{container_name}")))
        .unwrap_or(false)
}

async fn reset() -> Result<()> {
    let docker = orchestrator::connect()?;
    let spec = spec::default_spec();
    orchestrator::stop_and_remove_all(&docker, &spec, true).await?;
    orchestrator::ensure_network(&docker, &spec).await?;
    orchestrator::pull_all(&docker, &spec).await?;
    orchestrator::create_and_start_all(&docker, &spec).await?;
    wait_for_ready(&docker, &spec).await?;
    Ok(())
}

async fn logs(args: DevLogsArgs) -> Result<()> {
    let docker = orchestrator::connect()?;
    let spec = spec::default_spec();
    if let Some(name) = &args.service {
        let svc = spec
            .services
            .iter()
            .find(|s| s.key == name || s.container_name == *name)
            .ok_or_else(|| anyhow::anyhow!("unknown service: {name}"))?;
        stream_one(
            &docker,
            &svc.container_name,
            args.follow,
            args.tail,
            args.since,
        )
        .await
    } else {
        stream_aggregated_logs(&docker, &spec).await
    }
}

async fn stream_one(
    docker: &Docker,
    container: &str,
    follow: bool,
    tail: usize,
    since: Option<Duration>,
) -> Result<()> {
    let mut s = orchestrator::tail_logs(docker, container, follow, tail, since);
    while let Some(item) = s.next().await {
        match item {
            Ok(chunk) => print!("{}", chunk_to_string(&chunk)),
            Err(e) => {
                tracing::warn!(%container, error = %e, "log stream error");
                break;
            }
        }
    }
    Ok(())
}

async fn stream_aggregated_logs(docker: &Docker, spec: &spec::HarnessSpec) -> Result<()> {
    let mut joinset = tokio::task::JoinSet::new();
    for svc in &spec.services {
        let docker = docker.clone();
        let name = svc.container_name.clone();
        joinset.spawn(async move {
            let mut s = orchestrator::tail_logs(&docker, &name, true, 50, None);
            while let Some(item) = s.next().await {
                match item {
                    Ok(chunk) => print!("[{name}] {}", chunk_to_string(&chunk)),
                    Err(_) => break,
                }
            }
        });
    }
    while joinset.join_next().await.is_some() {}
    Ok(())
}

fn chunk_to_string(chunk: &LogOutput) -> String {
    let bytes = match chunk {
        LogOutput::StdOut { message }
        | LogOutput::StdErr { message }
        | LogOutput::Console { message }
        | LogOutput::StdIn { message } => message.as_ref(),
    };
    String::from_utf8_lossy(bytes).to_string()
}

async fn wait_for_ready(docker: &Docker, spec: &spec::HarnessSpec) -> Result<()> {
    let deadline = Duration::from_secs(180);
    let mut joinset = tokio::task::JoinSet::new();
    for svc in &spec.services {
        let docker = docker.clone();
        let container = svc.container_name.clone();
        let key = svc.key.to_owned();
        let signal = svc.readiness.clone();
        joinset.spawn(async move {
            let result = match signal {
                spec::ReadinessSignal::HttpHealth(url) => {
                    health::wait_for_http_health(&url, deadline).await
                }
                spec::ReadinessSignal::LogPattern(pattern) => {
                    health::wait_for_log_pattern(&docker, &container, &pattern, deadline).await
                }
            };
            (key, result)
        });
    }
    while let Some(joined) = joinset.join_next().await {
        let (key, result) = joined?;
        result.with_context(|| format!("readiness probe for {key} failed"))?;
        tracing::info!(service = %key, "ready");
    }
    Ok(())
}

async fn pull() -> Result<()> {
    let docker = orchestrator::connect()?;
    let spec = spec::default_spec();
    orchestrator::pull_all(&docker, &spec).await
}

fn emit_compose_yaml() -> Result<()> {
    let spec = spec::default_spec();
    let yaml = compose_yaml::render(&spec).context("rendering compose yaml")?;
    println!("{yaml}");
    Ok(())
}

async fn sync_schema(_args: DevSyncSchemaArgs) -> Result<()> {
    anyhow::bail!(
        "`moonproof dev sync-schema` is not yet wired in this build; it lands together with the toolchain pinning slice"
    )
}
