//! `moonproof doctor` — diagnose the local environment.

use anyhow::Result;
use serde::Serialize;

use crate::cli::{DoctorArea, DoctorArgs};
use crate::config::resolver;
use crate::dev::{orchestrator, spec};
use crate::toolchain::{paths as toolchain_paths, pins};
use crate::wallet::paths as wallet_paths;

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

pub fn run(args: DoctorArgs) -> Result<()> {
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
        results.push(check_pin_signing());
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

    if args.json {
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
        Err(e) => vec![CheckResult {
            area: "docker".to_owned(),
            name: "socket".to_owned(),
            status: Status::Fail,
            detail: format!("could not reach Docker / Podman socket: {e}"),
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
    let docker = match orchestrator::connect() {
        Ok(d) => d,
        Err(_) => return Vec::new(),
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
            c.names
                .as_ref()
                .map(|names| {
                    names
                        .iter()
                        .any(|n| n == &format!("/{}", svc.container_name))
                })
                .unwrap_or(false)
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
        return CheckResult {
            area: "toolchain".to_owned(),
            name: "active-version".to_owned(),
            status: Status::Warn,
            detail: "no active compactc version selected; run `moonproof toolchain use <version>`"
                .to_owned(),
        };
    }
    let version = std::fs::read_to_string(&active_path)
        .map(|s| s.trim().to_owned())
        .unwrap_or_default();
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

fn check_pin_signing() -> CheckResult {
    let pins = match pins::load_embedded() {
        Ok(p) => p,
        Err(e) => return fail("toolchain", "pin-manifest", e.to_string()),
    };
    let mut signed = 0;
    let mut unsigned = 0;
    for pin in pins.compactc.versions.values() {
        if pin.has_signature() {
            signed += 1;
        } else {
            unsigned += 1;
        }
    }
    if unsigned == 0 && signed > 0 {
        CheckResult {
            area: "toolchain".to_owned(),
            name: "pin-signing".to_owned(),
            status: Status::Ok,
            detail: format!("{signed} compactc pin entries fully signed"),
        }
    } else {
        CheckResult {
            area: "toolchain".to_owned(),
            name: "pin-signing".to_owned(),
            status: Status::Warn,
            detail: format!(
                "{signed} signed, {unsigned} unsigned compactc pin entries; populate `minisign` in tools/upstream-pins.toml"
            ),
        }
    }
}

fn check_keystores() -> CheckResult {
    let project = wallet_paths::list_keystore_names(crate::cli::Scope::Project)
        .map(|v| v.len())
        .unwrap_or(0);
    let user = wallet_paths::list_keystore_names(crate::cli::Scope::User)
        .map(|v| v.len())
        .unwrap_or(0);
    CheckResult {
        area: "keystore".to_owned(),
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

fn check_languages() -> Vec<CheckResult> {
    // Init templates for v1: rust, typescript ship; the rest are
    // stubbed pending RFC 0001 + 0004.
    let supported = [
        ("rust", true),
        ("typescript", true),
        ("python", false),
        ("go", false),
        ("kotlin", false),
        ("swift", false),
        ("csharp", false),
    ];
    supported
        .iter()
        .map(|(name, ready)| CheckResult {
            area: "languages".to_owned(),
            name: (*name).to_owned(),
            status: if *ready { Status::Ok } else { Status::Warn },
            detail: if *ready {
                "init template ships in v1".to_owned()
            } else {
                "init template stubbed; lands with the multi-language FFI work".to_owned()
            },
        })
        .collect()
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
    for r in results {
        if r.area != current_area {
            println!("\n[{}]", r.area);
            current_area = &r.area;
        }
        let symbol = match r.status {
            Status::Ok => "✓",
            Status::Warn => "!",
            Status::Fail => "✗",
        };
        println!("  {symbol} {:<16} {}", r.name, r.detail);
    }
}

fn print_json(results: &[CheckResult]) -> Result<()> {
    println!("{}", serde_json::to_string_pretty(results)?);
    Ok(())
}
