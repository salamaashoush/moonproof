//! `moonproof doctor` — diagnose the local environment.

use anyhow::Result;
use serde::Serialize;

use crate::cli::{DoctorArea, DoctorArgs};
use crate::config::resolver;
use crate::output;
use crate::toolchain::paths as toolchain_paths;
use crate::wallet::paths as wallet_paths;
use moonproof_harness::{orchestrator, spec};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
enum Status {
    Ok,
    Warn,
    Fail,
}

#[derive(Debug, Clone, Serialize)]
struct CheckResult {
    area: String,
    name: String,
    status: Status,
    detail: String,
}

const PKG_VERSION: &str = env!("CARGO_PKG_VERSION");
const GIT_SHA: &str = env!("VERGEN_GIT_SHA");

pub fn run(args: &DoctorArgs) -> Result<()> {
    let mut results = Vec::new();
    let area = args.deep.unwrap_or(DoctorArea::All);

    if matches!(area, DoctorArea::All) {
        results.push(check_binary());
    }
    if matches!(area, DoctorArea::All | DoctorArea::Harness) {
        results.extend(check_docker());
        results.extend(check_harness().await_via_block_on());
    }
    if matches!(area, DoctorArea::All | DoctorArea::Toolchain) {
        results.push(check_compactc_active());
        results.extend(check_compactc_runs());
    }
    if matches!(area, DoctorArea::All | DoctorArea::Keychain) {
        results.push(check_keystores());
    }
    if matches!(area, DoctorArea::All) {
        results.push(check_config());
    }
    if matches!(area, DoctorArea::All | DoctorArea::Languages) {
        results.extend(check_languages());
    }

    if output::is_json(false) {
        print_json(&results)?;
    } else {
        print_human(&results);
    }

    let any_fail = results.iter().any(|r| r.status == Status::Fail);
    let any_warn = results.iter().any(|r| r.status == Status::Warn);
    if any_fail || (args.fail_on_warn && any_warn) {
        std::process::exit(1);
    }
    Ok(())
}

fn check_binary() -> CheckResult {
    CheckResult {
        area: "binary".to_owned(),
        name: "version".to_owned(),
        status: Status::Ok,
        detail: format!("moonproof {PKG_VERSION} (sha={GIT_SHA})"),
    }
}

fn check_docker() -> Vec<CheckResult> {
    match orchestrator::connect() {
        Ok(_docker) => vec![CheckResult {
            area: "docker".to_owned(),
            name: "socket".to_owned(),
            status: Status::Ok,
            detail: "bollard connected".to_owned(),
        }],
        // Only `moonproof dev` needs a container runtime; building,
        // testing and deploying to a remote network do not.
        Err(e) => vec![CheckResult {
            area: "docker".to_owned(),
            name: "socket".to_owned(),
            status: Status::Warn,
            detail: format!("no Docker / Podman socket ({e}); needed only for `moonproof dev`"),
        }],
    }
}

trait DocBlock {
    fn await_via_block_on(self) -> Vec<CheckResult>;
}

impl<F: std::future::Future<Output = Vec<CheckResult>>> DocBlock for F {
    fn await_via_block_on(self) -> Vec<CheckResult> {
        let rt = match tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
        {
            Ok(rt) => rt,
            Err(e) => {
                return vec![CheckResult {
                    area: "harness".to_owned(),
                    name: "tokio".to_owned(),
                    status: Status::Fail,
                    detail: format!("building runtime: {e}"),
                }];
            }
        };
        rt.block_on(self)
    }
}

async fn check_harness() -> Vec<CheckResult> {
    let Ok(docker) = orchestrator::connect() else {
        return Vec::new();
    };
    let spec = spec::default_spec();
    let summaries = match orchestrator::list_harness_containers(&docker, &spec).await {
        Ok(s) => s,
        Err(e) => {
            return vec![CheckResult {
                area: "harness".to_owned(),
                name: "list".to_owned(),
                status: Status::Fail,
                detail: format!("listing harness containers: {e}"),
            }];
        }
    };
    let mut out = Vec::new();
    for svc in &spec.services {
        let summary = summaries.iter().find(|c| {
            c.names.as_ref().is_some_and(|names| {
                names
                    .iter()
                    .any(|n| n == &format!("/{}", svc.container_name))
            })
        });
        let (status, detail) = match summary.and_then(|c| c.state.as_ref()) {
            Some(state) if state.to_string() == "running" => {
                (Status::Ok, format!("running ({})", svc.image_ref))
            }
            Some(state) => (
                Status::Warn,
                format!("present but not running: {state} ({})", svc.image_ref),
            ),
            None => (
                Status::Warn,
                "absent (run `moonproof dev start`)".to_owned(),
            ),
        };
        out.push(CheckResult {
            area: "harness".to_owned(),
            name: svc.container_name.clone(),
            status,
            detail,
        });
    }
    out
}

fn check_compactc_active() -> CheckResult {
    let active_path = match toolchain_paths::active_version_file() {
        Ok(p) => p,
        Err(e) => return fail("toolchain", "active-version", e.to_string()),
    };
    if !active_path.is_file() {
        // No pinned version is fine while a compactc is reachable.
        return if moonproof_compactc_runner::resolve_compactc().is_some() {
            CheckResult {
                area: "toolchain".to_owned(),
                name: "active-version".to_owned(),
                status: Status::Ok,
                detail: "no version selected; the compactc on PATH is used".to_owned(),
            }
        } else {
            CheckResult {
                area: "toolchain".to_owned(),
                name: "active-version".to_owned(),
                status: Status::Warn,
                detail: "no compactc found; install one with `moonproof toolchain install`"
                    .to_owned(),
            }
        };
    }
    let version = std::fs::read_to_string(&active_path).map_or_default(|s| s.trim().to_owned());
    let install_dir = match toolchain_paths::version_dir(&version) {
        Ok(p) => p,
        Err(e) => return fail("toolchain", "active-version", e.to_string()),
    };
    if !install_dir.is_dir() {
        return CheckResult {
            area: "toolchain".to_owned(),
            name: "active-version".to_owned(),
            status: Status::Fail,
            detail: format!(
                "active version {version} marked but not installed at {}",
                install_dir.display()
            ),
        };
    }
    CheckResult {
        area: "toolchain".to_owned(),
        name: "active-version".to_owned(),
        status: Status::Ok,
        detail: format!("compactc {version}"),
    }
}

/// The resolved compactc starts, and `zkir-v3`, which generates proving
/// keys, sits beside it.
fn check_compactc_runs() -> Vec<CheckResult> {
    let Some(compactc) = moonproof_compactc_runner::resolve_compactc() else {
        return Vec::new();
    };
    let run = moonproof_compactc_runner::compactc_command(&compactc)
        .arg("--version")
        .output();
    let runs = match run {
        Ok(out) if out.status.success() => CheckResult {
            area: "toolchain".to_owned(),
            name: "compactc".to_owned(),
            status: Status::Ok,
            detail: format!(
                "{} ({})",
                String::from_utf8_lossy(&out.stdout).trim(),
                compactc.display()
            ),
        },
        Ok(out) => fail(
            "toolchain",
            "compactc",
            format!(
                "{} --version exited with {}: {}",
                compactc.display(),
                out.status,
                String::from_utf8_lossy(&out.stderr).trim()
            ),
        ),
        Err(e) => fail(
            "toolchain",
            "compactc",
            format!("{} does not start: {e}", compactc.display()),
        ),
    };
    let zkir = compactc
        .parent()
        .map(|d| d.join("zkir-v3"))
        .filter(|z| z.is_file());
    let keys = match zkir {
        Some(z) => CheckResult {
            area: "toolchain".to_owned(),
            name: "zkir".to_owned(),
            status: Status::Ok,
            detail: z.display().to_string(),
        },
        None => CheckResult {
            area: "toolchain".to_owned(),
            name: "zkir".to_owned(),
            status: Status::Warn,
            detail: "no zkir-v3 beside compactc: builds produce no proving keys; \
                     reinstall with `moonproof toolchain install --force`"
                .to_owned(),
        },
    };
    vec![runs, keys]
}

fn check_keystores() -> CheckResult {
    let project =
        wallet_paths::list_keystore_names(crate::cli::Scope::Project).map_or(0, |v| v.len());
    let user = wallet_paths::list_keystore_names(crate::cli::Scope::User).map_or(0, |v| v.len());
    CheckResult {
        area: "wallet".to_owned(),
        name: "count".to_owned(),
        status: Status::Ok,
        detail: format!("project={project} user={user}"),
    }
}

fn check_config() -> CheckResult {
    let resolved = match resolver::resolve() {
        Ok(r) => r,
        Err(e) => return fail("config", "resolve", e.to_string()),
    };
    CheckResult {
        area: "config".to_owned(),
        name: "layers".to_owned(),
        status: Status::Ok,
        detail: format!(
            "project_layer={} user_layer={}",
            if resolved.project_layer.is_some() {
                "yes"
            } else {
                "no"
            },
            if resolved.user_layer.is_some() {
                "yes"
            } else {
                "no"
            }
        ),
    }
}

/// Every `moonproof init` language, with the toolchain command its
/// scaffold builds with. A missing toolchain is a warning: the project
/// can still be scaffolded, just not built here.
fn check_languages() -> Vec<CheckResult> {
    let toolchains: [(&str, &[&str]); 8] = [
        ("rust", &["cargo"]),
        ("typescript", &["bun", "node"]),
        ("python", &["python3"]),
        ("go", &["go"]),
        ("kotlin", &["gradle"]),
        ("swift", &["swift"]),
        ("csharp", &["dotnet"]),
        ("ruby", &["ruby"]),
    ];
    toolchains
        .iter()
        .map(|(name, commands)| {
            let found = commands
                .iter()
                .find_map(|cmd| tool_version(cmd).map(|v| (*cmd, v)));
            CheckResult {
                area: "languages".to_owned(),
                name: (*name).to_owned(),
                status: if found.is_some() {
                    Status::Ok
                } else {
                    Status::Warn
                },
                detail: match found {
                    Some((cmd, version)) => format!("{cmd}: {version}"),
                    None => format!("{} not found on PATH", commands.join(" or ")),
                },
            }
        })
        .collect()
}

/// The first informative line `<cmd> --version` (or `go version`) prints.
fn tool_version(cmd: &str) -> Option<String> {
    let flag = if cmd == "go" { "version" } else { "--version" };
    let out = std::process::Command::new(cmd).arg(flag).output().ok()?;
    if !out.status.success() {
        return None;
    }
    let text = if out.stdout.is_empty() {
        out.stderr
    } else {
        out.stdout
    };
    String::from_utf8_lossy(&text)
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty() && !l.chars().all(|c| c == '-' || c == '='))
        .map(ToOwned::to_owned)
}

fn fail(area: &str, name: &str, detail: String) -> CheckResult {
    CheckResult {
        area: area.to_owned(),
        name: name.to_owned(),
        status: Status::Fail,
        detail,
    }
}

fn print_human(results: &[CheckResult]) {
    let mut current_area = "";
    let mut ok_count = 0usize;
    let mut warn_count = 0usize;
    let mut fail_count = 0usize;
    let name_width = results
        .iter()
        .map(|r| r.name.len())
        .max()
        .unwrap_or(16)
        .max(16);

    for r in results {
        if r.area != current_area {
            if !current_area.is_empty() {
                println!();
            }
            println!("{}", output::style::bold(&r.area));
            current_area = &r.area;
        }
        let symbol = match r.status {
            Status::Ok => {
                ok_count += 1;
                output::badge::ok()
            }
            Status::Warn => {
                warn_count += 1;
                output::badge::warn()
            }
            Status::Fail => {
                fail_count += 1;
                output::badge::fail()
            }
        };
        let detail = match r.status {
            Status::Ok => r.detail.clone(),
            Status::Warn => output::style::yellow(&r.detail),
            Status::Fail => output::style::red(&r.detail),
        };
        println!("  {symbol} {:<name_width$}  {detail}", r.name);
    }
    println!();
    println!(
        "{}  {}, {}, {}",
        output::style::dim("summary:"),
        output::style::green(&format!("{ok_count} ok")),
        if warn_count > 0 {
            output::style::yellow(&format!("{warn_count} warn"))
        } else {
            output::style::dim("0 warn")
        },
        if fail_count > 0 {
            output::style::red(&format!("{fail_count} fail"))
        } else {
            output::style::dim("0 fail")
        },
    );
}

fn print_json(results: &[CheckResult]) -> Result<()> {
    output::print_json(results)
}
