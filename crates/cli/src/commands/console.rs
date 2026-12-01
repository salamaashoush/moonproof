//! `moonproof console` and `moonproof run`.
//!
//! `moonproof console` opens an interactive Bun/Node REPL with the
//! `moonproof` module's exports bound as globals.
//!
//! `moonproof run <target>` executes scripts across every supported
//! language (`.ts`, `.js`, `.py`, `.go`, `.rb`, `.swift`, `.cs`, `.kt`,
//! `.kts`, `.rs`) or a `[scripts.<name>]` entry declared in
//! `moonproof.toml`, exporting the same session environment contract
//! (`MOONPROOF_PROJECT_ROOT`, `MOONPROOF_NETWORK`, `MOONPROOF_CHAIN`,
//! `MOONPROOF_WALLET`) to every runtime.

use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{bail, Context as _, Result};

use crate::cli::{ConsoleArgs, RunArgs};
use crate::config::resolver::resolve;

/// Open the console on Bun or Node: a REPL with the `moonproof` module's
/// exports as globals, on the session's network and wallet.
pub fn run(args: &ConsoleArgs) -> Result<()> {
    let runtime = crate::js::Runtime::find(args.runtime.as_deref())?;
    let history = match &args.history_path {
        Some(path) => path.clone(),
        None => dirs::config_dir()
            .ok_or_else(|| anyhow::anyhow!("no config directory for the console history"))?
            .join("moonproof")
            .join("repl_history"),
    };
    if let Some(parent) = history.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("creating {}", parent.display()))?;
    }
    crate::output::banner(
        "moonproof console",
        Some(&format!("v{}", env!("CARGO_PKG_VERSION"))),
    );
    let mut command = runtime.console(&history)?;
    let project_root = resolve_project_root();
    pass_session(
        &mut command,
        project_root.as_deref(),
        args.network.as_deref(),
        args.wallet.as_deref(),
    );
    exit_with(
        command
            .status()
            .context("starting the JavaScript runtime")?,
        "JavaScript runtime",
    )
}

fn resolve_project_root() -> Option<PathBuf> {
    resolve()
        .ok()
        .and_then(|cfg| cfg.project_path)
        .and_then(|p| p.parent().map(Path::to_path_buf))
}

fn pass_session(
    command: &mut Command,
    project_root: Option<&Path>,
    network: Option<&str>,
    wallet: Option<&str>,
) {
    if let Some(root) = project_root {
        command.env("MOONPROOF_PROJECT_ROOT", root);
    }
    if let Some(network) = network {
        command.env("MOONPROOF_NETWORK", network);
        command.env("MOONPROOF_CHAIN", network);
    }
    if let Some(wallet) = wallet {
        command.env("MOONPROOF_WALLET", wallet);
    }
}

fn exit_with(status: std::process::ExitStatus, label: &str) -> Result<()> {
    match status.code() {
        Some(0) => Ok(()),
        Some(code) => std::process::exit(code),
        None => bail!("the {label} was ended by a signal"),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ScriptKind {
    Js,
    Python,
    Go,
    Ruby,
    Swift,
    CSharp,
    Kotlin,
    Rust,
    Dart,
}

fn detect_script_kind(path: &Path) -> Option<ScriptKind> {
    match path.extension().and_then(|e| e.to_str()) {
        Some("ts" | "tsx" | "mts" | "cts" | "js" | "jsx" | "mjs" | "cjs") => Some(ScriptKind::Js),
        Some("py") => Some(ScriptKind::Python),
        Some("go") => Some(ScriptKind::Go),
        Some("rb") => Some(ScriptKind::Ruby),
        Some("swift") => Some(ScriptKind::Swift),
        Some("cs" | "csproj") => Some(ScriptKind::CSharp),
        Some("kt" | "kts") => Some(ScriptKind::Kotlin),
        Some("rs") => Some(ScriptKind::Rust),
        Some("dart") => Some(ScriptKind::Dart),
        _ => None,
    }
}

fn has_program(program: &str) -> bool {
    Command::new(program)
        .arg("--version")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

/// Run a script in any supported language or a named `[scripts.<name>]`
/// entry from `moonproof.toml`. Exits with the script's status.
pub fn run_file(args: &RunArgs) -> Result<()> {
    let resolved = resolve().ok();
    let project_root = resolved
        .as_ref()
        .and_then(|c| c.project_path.as_deref())
        .and_then(Path::parent)
        .map(Path::to_path_buf);

    // 1. Named `[scripts.<name>]` entry when target isn't an existing file.
    if !args.file.exists() {
        if let Some(name) = args.file.to_str().filter(|s| !s.contains('/')) {
            if let Some(script) = resolved
                .as_ref()
                .and_then(|c| c.merged.scripts.get(name))
                .cloned()
            {
                let mut cmd = Command::new("sh");
                if let Some(root) = &project_root {
                    cmd.current_dir(root);
                }
                cmd.arg("-c").arg(script);
                if !args.args.is_empty() {
                    cmd.arg("--").args(&args.args);
                }
                pass_session(
                    &mut cmd,
                    project_root.as_deref(),
                    args.network.as_deref(),
                    args.wallet.as_deref(),
                );
                return exit_with(
                    cmd.status()
                        .with_context(|| format!("running `[scripts.{name}]`"))?,
                    "script",
                );
            }
        }
    }

    let kind = detect_script_kind(&args.file).unwrap_or(ScriptKind::Js);
    let (mut cmd, label) = build_script_command(kind, args, project_root.as_deref())?;
    pass_session(
        &mut cmd,
        project_root.as_deref(),
        args.network.as_deref(),
        args.wallet.as_deref(),
    );
    exit_with(
        cmd.status()
            .with_context(|| format!("starting the {label}"))?,
        label,
    )
}

fn build_script_command(
    kind: ScriptKind,
    args: &RunArgs,
    project_root: Option<&Path>,
) -> Result<(Command, &'static str)> {
    Ok(match kind {
        ScriptKind::Js => {
            let runtime = crate::js::Runtime::find(args.runtime.as_deref())?;
            let cmd = runtime.script(&args.file, &args.args)?;
            (cmd, "JavaScript runtime")
        }
        ScriptKind::Python => {
            let py = if has_program("python3") {
                "python3"
            } else {
                "python"
            };
            let mut cmd = Command::new(py);
            cmd.arg(&args.file).args(&args.args);
            (cmd, "Python interpreter")
        }
        ScriptKind::Go => {
            let mut cmd = Command::new("go");
            cmd.arg("run").arg(&args.file).args(&args.args);
            (cmd, "Go toolchain")
        }
        ScriptKind::Ruby => {
            let use_bundle = project_root.is_some_and(|r| r.join("Gemfile.lock").is_file())
                && has_program("bundle");
            let mut cmd = if use_bundle {
                let mut b = Command::new("bundle");
                b.args(["exec", "ruby"]);
                b
            } else {
                Command::new("ruby")
            };
            cmd.arg(&args.file).args(&args.args);
            (cmd, "Ruby interpreter")
        }
        ScriptKind::Swift => {
            let mut cmd = Command::new("swift");
            if project_root.is_some_and(|r| r.join("Package.swift").is_file())
                && args.file.starts_with("Sources")
            {
                cmd.arg("run");
                if !args.args.is_empty() {
                    cmd.arg("--").args(&args.args);
                }
            } else {
                cmd.arg(&args.file).args(&args.args);
            }
            (cmd, "Swift toolchain")
        }
        ScriptKind::CSharp => {
            let mut cmd = Command::new("dotnet");
            cmd.arg("run");
            if args.file.extension().and_then(|e| e.to_str()) == Some("csproj") {
                cmd.arg("--project").arg(&args.file);
            }
            if !args.args.is_empty() {
                cmd.arg("--").args(&args.args);
            }
            (cmd, ".NET SDK")
        }
        ScriptKind::Kotlin => build_kotlin_command(args, project_root),
        ScriptKind::Rust => build_rust_command(args),
        ScriptKind::Dart => {
            let mut cmd = Command::new("dart");
            cmd.arg("run").arg(&args.file).args(&args.args);
            (cmd, "Dart SDK")
        }
    })
}

fn build_kotlin_command(args: &RunArgs, project_root: Option<&Path>) -> (Command, &'static str) {
    let is_kts = args.file.extension().and_then(|e| e.to_str()) == Some("kts");
    let has_gradle = project_root.is_some_and(|r| r.join("build.gradle.kts").is_file());
    if !is_kts && has_gradle {
        let mut cmd = if project_root.is_some_and(|r| r.join("gradlew").is_file()) {
            Command::new(project_root.unwrap().join("gradlew"))
        } else {
            Command::new("gradle")
        };
        cmd.arg("run");
        if !args.args.is_empty() {
            cmd.arg(format!("--args={}", args.args.join(" ")));
        }
        (cmd, "Gradle")
    } else {
        let mut cmd = Command::new("kotlin");
        cmd.arg(&args.file).args(&args.args);
        (cmd, "Kotlin runtime")
    }
}

fn build_rust_command(args: &RunArgs) -> (Command, &'static str) {
    let mut cmd = Command::new("cargo");
    cmd.arg("run");
    let stem = args
        .file
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("main");
    if args.file.components().any(|c| c.as_os_str() == "examples") {
        cmd.args(["--example", stem]);
    } else if args.file.components().any(|c| c.as_os_str() == "bin") {
        cmd.args(["--bin", stem]);
    }
    if !args.args.is_empty() {
        cmd.arg("--").args(&args.args);
    }
    (cmd, "Cargo")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_script_kind_for_all_supported_languages() {
        assert_eq!(
            detect_script_kind(Path::new("scripts/deploy.ts")),
            Some(ScriptKind::Js)
        );
        assert_eq!(
            detect_script_kind(Path::new("scripts/deploy.mjs")),
            Some(ScriptKind::Js)
        );
        assert_eq!(
            detect_script_kind(Path::new("scripts/simulate.py")),
            Some(ScriptKind::Python)
        );
        assert_eq!(
            detect_script_kind(Path::new("scripts/simulate.go")),
            Some(ScriptKind::Go)
        );
        assert_eq!(
            detect_script_kind(Path::new("scripts/simulate.rb")),
            Some(ScriptKind::Ruby)
        );
        assert_eq!(
            detect_script_kind(Path::new("Sources/main.swift")),
            Some(ScriptKind::Swift)
        );
        assert_eq!(
            detect_script_kind(Path::new("Program.cs")),
            Some(ScriptKind::CSharp)
        );
        assert_eq!(
            detect_script_kind(Path::new("src/main/kotlin/Main.kt")),
            Some(ScriptKind::Kotlin)
        );
        assert_eq!(
            detect_script_kind(Path::new("examples/simulate.rs")),
            Some(ScriptKind::Rust)
        );
        assert_eq!(detect_script_kind(Path::new("README.md")), None);
    }
}
