//! `moonproof watch` — re-run a command on file changes.
//!
//! Top-level wrapper that complements `moonproof codegen --watch`
//! and `moonproof test --watch` with a generic "re-run anything"
//! verb. Defaults to `moonproof build && moonproof test` so a fresh
//! `moonproof watch` in a project re-runs the inner loop on every
//! save without flag-juggling.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc::channel;
use std::time::Instant;

use anyhow::{bail, Context, Result};
use notify::{EventKind, RecursiveMode, Watcher};

use crate::cli::WatchArgs;
use crate::config::resolver::resolve;
use crate::output;

pub fn run(args: &WatchArgs) -> Result<()> {
    let cfg = resolve()?;
    let project_root = cfg.project_root()?;

    let cmd_str = command_to_run(args);
    output::banner("moonproof watch", Some(&cmd_str));
    let _ = invoke(&cmd_str, &project_root);

    let (tx, rx) = channel();
    let mut watcher =
        notify::recommended_watcher(move |res: notify::Result<notify::Event>| match res {
            Ok(ev) => {
                let _ = tx.send(ev);
            }
            Err(e) => output::fail(&format!("watch error: {e}")),
        })?;

    let watch_paths: Vec<PathBuf> = vec![
        project_root.join("src"),
        project_root.join("tests"),
        project_root.join("contracts"),
        project_root.join("managed"),
        project_root.join("Cargo.toml"),
        project_root.join("moonproof.toml"),
    ]
    .into_iter()
    .filter(|p| p.exists())
    .collect();

    if watch_paths.is_empty() {
        bail!(
            "nothing to watch under {} — no src/, tests/, contracts/, or zk/",
            project_root.display()
        );
    }
    for p in &watch_paths {
        watcher
            .watch(p, RecursiveMode::Recursive)
            .with_context(|| format!("watching {}", p.display()))?;
    }
    output::hint(&format!(
        "watching {} path(s) — press Ctrl-C to exit",
        watch_paths.len()
    ));

    let debounce = args.debounce;
    while let Ok(ev) = rx.recv() {
        if !is_relevant(&ev, &args.filter) {
            continue;
        }
        let deadline = Instant::now() + debounce;
        while let Some(_extra) = wait_for_event(&rx, deadline) {}
        println!();
        output::rule();
        output::info(&format!(
            "change detected {} {}",
            output::badge::arrow(),
            output::style::cmd(&cmd_str)
        ));
        if let Err(e) = invoke(&cmd_str, &project_root) {
            output::fail(&format!("watch command failed: {e:#}"));
        }
    }
    Ok(())
}

fn command_to_run(args: &WatchArgs) -> String {
    if args.command.is_empty() {
        return "moonproof build && moonproof test".to_owned();
    }
    args.command.join(" ")
}

fn invoke(cmd_str: &str, project_root: &Path) -> Result<()> {
    let status = Command::new("sh")
        .current_dir(project_root)
        .arg("-c")
        .arg(cmd_str)
        .status()
        .with_context(|| format!("spawning `{cmd_str}`"))?;
    if !status.success() {
        bail!("command failed (exit {})", status.code().unwrap_or(-1));
    }
    Ok(())
}

fn is_relevant(ev: &notify::Event, filters: &[String]) -> bool {
    if !matches!(
        ev.kind,
        EventKind::Create(_) | EventKind::Modify(_) | EventKind::Remove(_)
    ) {
        return false;
    }
    if filters.is_empty() {
        return ev.paths.iter().any(|p| {
            let s = p.to_string_lossy();
            s.ends_with(".rs")
                || s.ends_with(".compact")
                || s.ends_with("Cargo.toml")
                || s.ends_with("moonproof.toml")
                || s.ends_with("runtime-ir.cbor")
                || s.ends_with("manifest.toml")
        });
    }
    ev.paths.iter().any(|p| {
        let s = p.to_string_lossy();
        filters.iter().any(|f| s.contains(f.as_str()))
    })
}

fn wait_for_event(
    rx: &std::sync::mpsc::Receiver<notify::Event>,
    deadline: Instant,
) -> Option<notify::Event> {
    let now = Instant::now();
    if now >= deadline {
        return None;
    }
    rx.recv_timeout(deadline - now).ok()
}
