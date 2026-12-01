//! `moonproof dev` subcommand handlers.

use std::time::Duration;

use anyhow::{Context, Result};
use bollard::container::LogOutput;
use bollard::Docker;
use futures::StreamExt;

use crate::cli::{DevArgs, DevCommand, DevLogsArgs, DevStartArgs, DevStatusArgs, DevStopArgs};
use crate::output;
use moonproof_harness::{health, orchestrator, spec};

const READINESS_TIMEOUT: Duration = Duration::from_secs(180);

pub fn run(args: DevArgs) -> Result<()> {
    match args.command {
        DevCommand::Start(a) => run_async(start(a)),
        DevCommand::Stop(a) => run_async(stop(a)),
        DevCommand::Status(a) => run_async(status(a)),
        DevCommand::Reset => run_async(reset()),
        DevCommand::Logs(a) => run_async(logs(a)),
    }
}

fn run_async<F: std::future::Future<Output = Result<()>>>(fut: F) -> Result<()> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .context("building tokio runtime")?;
    rt.block_on(fut)
}

/// Which ledger generation the harness should pin images for.
/// `--ledger` wins; otherwise follow the generation this binary was
/// built against, so `dev start` matches what the rest of the CLI can
/// actually talk to.
fn resolve_ledger(flag: Option<&str>) -> Result<spec::Ledger> {
    match flag {
        Some(raw) => raw.parse().map_err(|e: String| anyhow::anyhow!(e)),
        None => Ok(match moonproof_ledger::ERA {
            moonproof_ledger::LedgerEra::V8 => spec::Ledger::V8,
            moonproof_ledger::LedgerEra::V9 => spec::Ledger::V9,
        }),
    }
}

async fn start(args: DevStartArgs) -> Result<()> {
    let docker = orchestrator::connect()?;
    let ledger = resolve_ledger(args.ledger.as_deref())?;
    let mut spec = spec::default_spec_with_overrides(&spec::SpecOverrides {
        ledger,
        ..Default::default()
    });
    tracing::info!(ledger = ledger.as_str(), "harness ledger generation");
    if ledger.as_str() != moonproof_ledger::ERA.as_str() {
        output::warn(&format!(
            "starting a {} stack, but this binary was built against {} — `moonproof wallet` / `contract` commands will not talk to it",
            ledger.as_str(),
            moonproof_ledger::ERA,
        ));
    }

    if args.no_proof_server {
        spec.services.retain(|s| s.key != "proof-server");
        output::einfo(
            "--no-proof-server set; skipping Docker proof-server container (run `moonproof prove serve` or use `localProvingProvider`)",
        );
    }

    tracing::info!(network = %spec.docker_network, "ensuring docker network");
    orchestrator::ensure_network(&docker, &spec).await?;

    tracing::info!("pulling harness images");
    orchestrator::pull_all(&docker, &spec).await?;

    tracing::info!("creating + starting containers");
    orchestrator::create_and_start_all(&docker, &spec, READINESS_TIMEOUT).await?;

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

async fn status(_args: DevStatusArgs) -> Result<()> {
    let docker = orchestrator::connect()?;
    let spec = spec::default_spec();
    let summaries = orchestrator::list_harness_containers(&docker, &spec).await?;

    if output::is_json(false) {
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
        output::print_json(&payload)?;
    } else {
        let mut kv = output::Kv::new();
        kv.row("chain network", &spec.network_id);
        kv.row("docker network", &spec.docker_network);
        kv.print();
        println!();
        let mut table = output::Table::new(&["service", "state", "status", "image"]);
        for svc in &spec.services {
            let summary = summaries
                .iter()
                .find(|c| matches_name(c, &svc.container_name));
            let raw_state = summary
                .and_then(|c| c.state.as_ref().map(ToString::to_string))
                .unwrap_or_else(|| "absent".to_owned());
            let styled_state = match raw_state.as_str() {
                "running" => output::style::green(&raw_state),
                "absent" => output::style::dim(&raw_state),
                _ => output::style::yellow(&raw_state),
            };
            let status_txt = summary
                .and_then(|c| c.status.clone())
                .unwrap_or_else(|| "—".to_owned());
            table.row([
                svc.container_name.clone(),
                styled_state,
                status_txt,
                output::style::dim(&svc.image_ref),
            ]);
        }
        table.print();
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
        .is_some_and(|names| names.iter().any(|n| n == &format!("/{container_name}")))
}

async fn reset() -> Result<()> {
    let docker = orchestrator::connect()?;
    let spec = spec::default_spec();
    orchestrator::stop_and_remove_all(&docker, &spec, true).await?;
    orchestrator::ensure_network(&docker, &spec).await?;
    orchestrator::pull_all(&docker, &spec).await?;
    orchestrator::create_and_start_all(&docker, &spec, READINESS_TIMEOUT).await?;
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
    for (idx, svc) in spec.services.iter().enumerate() {
        let docker = docker.clone();
        let name = svc.container_name.clone();
        let tag = match idx % 3 {
            0 => output::style::cyan(&format!("[{name}]")),
            1 => output::style::magenta(&format!("[{name}]")),
            _ => output::style::green(&format!("[{name}]")),
        };
        joinset.spawn(async move {
            let mut s = orchestrator::tail_logs(&docker, &name, true, 50, None);
            while let Some(item) = s.next().await {
                match item {
                    Ok(chunk) => print!("{tag} {}", chunk_to_string(&chunk)),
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
    let mut joinset = tokio::task::JoinSet::new();
    for svc in &spec.services {
        let docker = docker.clone();
        let container = svc.container_name.clone();
        let key = svc.key.to_owned();
        let signal = svc.readiness.clone();
        joinset.spawn(async move {
            let result =
                health::wait_for_signal(&docker, &container, &signal, READINESS_TIMEOUT).await;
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
