//! Install / list / use / verify driver for compactc toolchains.
//!
//! Two release sources, both laid out under
//! `~/.compact/versions/<version>/<triple>/compactc` (the layout the
//! official `compact` tool uses, so installs interoperate):
//!
//! - **Upstream** (`LFDT-Minokawa/compact`): the official compiler.
//!   Its stock `contract/index.js` output is lifted into
//!   `runtime-ir.cbor` by moonproof — no extra tooling required.
//!   Ships per-platform `.zip` assets. The project moved to the Linux
//!   Foundation Decentralized Trust org after 0.31.1, which is where
//!   `midnightntwrk/compact` releases stop.
//! - **Fork** (`salamaashoush/compact`): the runtime-ir build that
//!   emits `runtime-ir.cbor` directly. Ships per-platform `.tar.gz`.
//!
//! Assets are discovered through the GitHub releases API (tag
//! `compactc-v<version>`, asset matched by platform substring), so a
//! bare `latest` and exact versions both resolve without hard-coding
//! asset filenames. `--from-url` bypasses discovery entirely.

use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};

use anyhow::{anyhow, bail, Context, Result};
use flate2::read::GzDecoder;
use tar::Archive;

use super::paths;

/// The compactc fork version moonproof pins by default when the fork
/// source is requested without an explicit version.
pub const DEFAULT_FORK_VERSION: &str = "0.36.1-runtime-ir.1";

/// Where a compactc release is fetched from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// The official Midnight compiler (`LFDT-Minokawa/compact`).
    Upstream,
    /// The runtime-ir fork (`salamaashoush/compact`).
    Fork,
}

impl Source {
    fn repo(self) -> &'static str {
        match self {
            Source::Upstream => "LFDT-Minokawa/compact",
            Source::Fork => "salamaashoush/compact",
        }
    }

    /// Infer the source from a version tag: the fork's versions carry a
    /// `-runtime-ir.N` pre-release suffix; everything else is upstream.
    #[must_use]
    pub fn infer(version: &str) -> Self {
        if version.contains("runtime-ir") {
            Source::Fork
        } else {
            Source::Upstream
        }
    }
}

const TARGET_TRIPLE: &str = if cfg!(target_os = "linux") && cfg!(target_arch = "x86_64") {
    "x86_64-unknown-linux-musl"
} else if cfg!(target_os = "linux") && cfg!(target_arch = "aarch64") {
    "aarch64-unknown-linux-musl"
} else if cfg!(target_os = "macos") && cfg!(target_arch = "aarch64") {
    "aarch64-apple-darwin"
} else if cfg!(target_os = "macos") && cfg!(target_arch = "x86_64") {
    "x86_64-apple-darwin"
} else if cfg!(target_os = "windows") && cfg!(target_arch = "x86_64") {
    "x86_64-pc-windows-msvc"
} else {
    "x86_64-unknown-linux-musl"
};

/// Substrings that identify this host's release asset. Covers both the
/// upstream naming (`aarch64-darwin`, `x86_64-unknown-linux`) and the
/// fork naming (`aarch64-macos`, `x86_64-linux`).
fn platform_substrings() -> &'static [&'static str] {
    if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        &["x86_64-unknown-linux", "x86_64-linux"]
    } else if cfg!(all(target_os = "linux", target_arch = "aarch64")) {
        &["aarch64-unknown-linux", "aarch64-linux"]
    } else if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        &["aarch64-darwin", "aarch64-apple-darwin", "aarch64-macos"]
    } else if cfg!(all(target_os = "macos", target_arch = "x86_64")) {
        &["x86_64-apple-darwin", "x86_64-darwin", "x86_64-macos"]
    } else if cfg!(all(target_os = "windows", target_arch = "x86_64")) {
        &["x86_64-pc-windows", "x86_64-windows"]
    } else {
        &["x86_64-unknown-linux", "x86_64-linux"]
    }
}

/// Install a compactc toolchain.
///
/// `version` is an exact tag (`0.31.0`, `0.34.100-runtime-ir.1`) or
/// `latest`. `source` forces the release origin; when `None` it is
/// inferred from the version. `from_url` skips GitHub discovery and
/// downloads the given archive directly.
pub fn install(
    version: &str,
    source: Option<Source>,
    from_url: Option<&str>,
    force: bool,
) -> Result<()> {
    let source = source.unwrap_or_else(|| Source::infer(version));

    let (resolved_version, url, asset_name) = match from_url {
        Some(u) => (version.to_owned(), u.to_owned(), u.to_owned()),
        None => resolve_asset(source, version)?,
    };

    let version_dir = paths::version_dir(&resolved_version)?;

    // Idempotent: an existing install (possibly from the official
    // `compact` tool — same `~/.compact/versions/<v>/<triple>/` layout)
    // is reused unless `--force`. Re-extracting would also fail on the
    // read-only binaries the toolchain ships.
    if let Some(bin) = find_compactc(&version_dir) {
        if !force {
            println!(
                "compactc {resolved_version} already installed at {}",
                bin.display()
            );
            println!("select with `moonproof toolchain use {resolved_version}` (or pass --force to reinstall)");
            return Ok(());
        }
        fs::remove_dir_all(&version_dir)
            .with_context(|| format!("removing {} for --force reinstall", version_dir.display()))?;
    }

    fs::create_dir_all(&version_dir)
        .with_context(|| format!("creating {}", version_dir.display()))?;

    println!("downloading {url}");
    let bytes = download(&url)?;

    if is_zip(&asset_name) {
        // Upstream zips are flat — unpack into the triple subdir so the
        // result matches the fork's `<triple>/compactc` layout.
        let triple_dir = version_dir.join(TARGET_TRIPLE);
        fs::create_dir_all(&triple_dir)?;
        extract_zip(&bytes, &triple_dir)?;
    } else {
        // Fork tarballs already contain the `<triple>/` directory.
        extract_tar_gz(&bytes, &version_dir)?;
    }

    let installed = find_compactc(&version_dir).ok_or_else(|| {
        anyhow!(
            "archive unpacked but no `compactc` binary found under {} — check the asset \
             contents at {url}",
            version_dir.display()
        )
    })?;
    ensure_executable(&installed)?;

    println!(
        "installed compactc {resolved_version} ({}) into {} (binary: {})",
        source.repo(),
        version_dir.display(),
        installed.display(),
    );
    println!("select with `moonproof toolchain use {resolved_version}`, then add it to PATH:");
    println!(
        "  export PATH=\"{}:$PATH\"",
        installed.parent().unwrap().display()
    );
    Ok(())
}

/// Resolve `(version, download_url, asset_name)` via the GitHub releases
/// API for `source`. `version == "latest"` picks the newest published
/// `compactc-v*` release; otherwise the exact tag is fetched.
fn resolve_asset(source: Source, version: &str) -> Result<(String, String, String)> {
    let repo = source.repo();
    let release = if version.eq_ignore_ascii_case("latest") {
        let list = github_json(&format!(
            "https://api.github.com/repos/{repo}/releases?per_page=100"
        ))?;
        list.as_array()
            .and_then(|rs| {
                rs.iter()
                    .find(|r| {
                        r["tag_name"]
                            .as_str()
                            .is_some_and(|t| t.starts_with("compactc-v"))
                    })
                    .cloned()
            })
            .ok_or_else(|| anyhow!("no `compactc-v*` release found in {repo}"))?
    } else {
        github_json(&format!(
            "https://api.github.com/repos/{repo}/releases/tags/compactc-v{version}"
        ))
        .with_context(|| format!("looking up compactc {version} in {repo}"))?
    };

    let tag = release["tag_name"].as_str().unwrap_or_default();
    let resolved_version = tag.strip_prefix("compactc-v").unwrap_or(version).to_owned();

    let subs = platform_substrings();
    let assets = release["assets"]
        .as_array()
        .ok_or_else(|| anyhow!("release {tag} in {repo} carries no assets"))?;
    let asset = assets
        .iter()
        .find(|a| {
            let name = a["name"].as_str().unwrap_or_default();
            (is_zip(name) || is_tar_gz(name)) && subs.iter().any(|s| name.contains(s))
        })
        .ok_or_else(|| {
            anyhow!("release {tag} in {repo} has no asset for this platform (looked for {subs:?})")
        })?;

    let name = asset["name"].as_str().unwrap_or_default().to_owned();
    let url = asset["browser_download_url"]
        .as_str()
        .ok_or_else(|| anyhow!("asset {name} has no download URL"))?
        .to_owned();
    Ok((resolved_version, url, name))
}

fn is_zip(name: &str) -> bool {
    Path::new(name).extension().is_some_and(|ext| ext == "zip")
}

fn is_tar_gz(name: &str) -> bool {
    name.ends_with(".tar.gz") || Path::new(name).extension().is_some_and(|ext| ext == "tgz")
}

/// Find `compactc` directly under `version_dir` or one level deep
/// (`<triple>/compactc`) — works for both the upstream and fork layouts.
fn find_compactc(version_dir: &Path) -> Option<PathBuf> {
    let direct = version_dir.join("compactc");
    if direct.is_file() {
        return Some(direct);
    }
    for entry in fs::read_dir(version_dir).ok()? {
        let cand = entry.ok()?.path().join("compactc");
        if cand.is_file() {
            return Some(cand);
        }
    }
    None
}

#[cfg(unix)]
fn ensure_executable(bin: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let mut perm = fs::metadata(bin)
        .with_context(|| format!("stat {}", bin.display()))?
        .permissions();
    perm.set_mode(perm.mode() | 0o755);
    fs::set_permissions(bin, perm).with_context(|| format!("chmod +x {}", bin.display()))
}

#[cfg(not(unix))]
#[allow(clippy::unnecessary_wraps)]
fn ensure_executable(_bin: &Path) -> Result<()> {
    Ok(())
}

fn github_json(url: &str) -> Result<serde_json::Value> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .context("building tokio runtime")?;
    rt.block_on(async {
        let client = reqwest::Client::builder()
            .user_agent("moonproof-toolchain")
            .build()
            .context("building HTTP client")?;
        let mut req = client
            .get(url)
            .header("Accept", "application/vnd.github+json");
        if let Ok(token) = std::env::var("GITHUB_TOKEN") {
            req = req.header("Authorization", format!("Bearer {token}"));
        }
        let resp = req
            .send()
            .await
            .with_context(|| format!("GET {url}"))?
            .error_for_status()
            .with_context(|| format!("GitHub API error for {url}"))?;
        resp.json::<serde_json::Value>()
            .await
            .context("parsing GitHub API response")
    })
}

fn download(url: &str) -> Result<Vec<u8>> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .context("building tokio runtime")?;
    rt.block_on(async {
        let client = reqwest::Client::builder()
            .user_agent("moonproof-toolchain")
            .build()
            .context("building HTTP client")?;
        let bytes = client
            .get(url)
            .send()
            .await
            .with_context(|| format!("GET {url}"))?
            .error_for_status()
            .with_context(|| format!("HTTP error for {url}"))?
            .bytes()
            .await
            .context("reading response body")?;
        Ok::<Vec<u8>, anyhow::Error>(bytes.to_vec())
    })
}

fn extract_tar_gz(bytes: &[u8], target_dir: &Path) -> Result<()> {
    let dec = GzDecoder::new(bytes);
    let mut archive = Archive::new(dec);
    archive
        .unpack(target_dir)
        .with_context(|| format!("extracting tarball into {}", target_dir.display()))?;
    Ok(())
}

fn extract_zip(bytes: &[u8], target_dir: &Path) -> Result<()> {
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).context("opening zip archive")?;
    archive
        .extract(target_dir)
        .with_context(|| format!("extracting zip into {}", target_dir.display()))?;
    Ok(())
}

pub fn list() -> Result<()> {
    let active = read_active().unwrap_or_default();
    let dir = paths::versions_dir()?;
    let json = crate::output::is_json(false);
    let mut entries = Vec::new();
    if dir.is_dir() {
        for entry in fs::read_dir(&dir).with_context(|| format!("reading {}", dir.display()))? {
            let entry = entry?;
            if entry.file_type()?.is_dir() {
                if let Some(name) = entry.file_name().to_str() {
                    entries.push(name.to_owned());
                }
            }
        }
    }
    entries.sort();
    if json {
        let items: Vec<_> = entries
            .iter()
            .map(|v| {
                serde_json::json!({
                    "version": v,
                    "active": *v == active,
                    "source": if Source::infer(v) == Source::Fork { "fork" } else { "upstream" },
                })
            })
            .collect();
        crate::output::print_json(&items)?;
        return Ok(());
    }
    if entries.is_empty() {
        crate::output::hint("(no compactc versions installed)");
        return Ok(());
    }
    let mut table = crate::output::Table::new(&["", "version", "source"]);
    for v in entries {
        let is_active = v == active;
        let marker = if is_active {
            crate::output::style::green("*")
        } else {
            " ".to_owned()
        };
        let label = if is_active {
            crate::output::style::bold(&v)
        } else {
            v.clone()
        };
        let kind = if Source::infer(&v) == Source::Fork {
            "fork"
        } else {
            "upstream"
        };
        table.row([marker, label, crate::output::style::dim(kind)]);
    }
    table.print();
    Ok(())
}

pub fn use_version(version: &str) -> Result<()> {
    let dir = paths::version_dir(version)?;
    if !dir.is_dir() {
        bail!(
            "compactc {version} is not installed; run `moonproof toolchain install {version}` first"
        );
    }
    let active = paths::active_version_file()?;
    fs::create_dir_all(active.parent().unwrap())?;
    fs::write(&active, version).with_context(|| format!("writing {}", active.display()))?;
    if crate::output::is_json(false) {
        crate::output::print_json(&serde_json::json!({ "active_version": version }))?;
    } else {
        crate::output::success(&format!(
            "active compactc version set to {}",
            crate::output::style::bold_cyan(version)
        ));
    }
    Ok(())
}

/// Walk every installed version and check the binary actually runs.
pub fn verify_all() -> Result<()> {
    let dir = paths::versions_dir()?;
    if !dir.is_dir() {
        if crate::output::is_json(false) {
            crate::output::print_json(&serde_json::json!({ "versions": [], "ok": true }))?;
        } else {
            crate::output::hint("no compactc versions installed");
        }
        return Ok(());
    }
    let mut all_ok = true;
    let mut table = crate::output::Table::new(&["version", "status", "details"]).with_rule();
    let mut json_rows = Vec::new();
    for entry in fs::read_dir(&dir).with_context(|| format!("reading {}", dir.display()))? {
        let entry = entry?;
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        let Some(bin) = find_compactc(&entry.path()) else {
            table.row([
                crate::output::style::bold(&name),
                crate::output::style::tag_fail("MISSING"),
                crate::output::style::dim(&format!("under {}", entry.path().display())),
            ]);
            json_rows.push(serde_json::json!({ "name": name, "ok": false, "error": "compactc binary missing" }));
            all_ok = false;
            continue;
        };
        let out = std::process::Command::new(&bin).arg("--version").output();
        match out {
            Ok(o) if o.status.success() => {
                let v = String::from_utf8_lossy(&o.stdout).trim().to_owned();
                table.row([
                    crate::output::style::bold(&name),
                    crate::output::style::tag_ok("OK"),
                    crate::output::style::dim(&v),
                ]);
                json_rows.push(serde_json::json!({ "name": name, "ok": true, "version": v }));
            }
            Ok(o) => {
                let msg = format!("exit status {}", o.status);
                table.row([
                    crate::output::style::bold(&name),
                    crate::output::style::tag_fail("FAIL"),
                    crate::output::style::red(&msg),
                ]);
                json_rows.push(serde_json::json!({ "name": name, "ok": false, "error": msg }));
                all_ok = false;
            }
            Err(e) => {
                let msg = e.to_string();
                table.row([
                    crate::output::style::bold(&name),
                    crate::output::style::tag_fail("FAIL"),
                    crate::output::style::red(&msg),
                ]);
                json_rows.push(serde_json::json!({ "name": name, "ok": false, "error": msg }));
                all_ok = false;
            }
        }
    }
    if crate::output::is_json(false) {
        crate::output::print_json(&serde_json::json!({ "ok": all_ok, "versions": json_rows }))?;
    } else {
        table.print();
    }
    if !all_ok {
        bail!("one or more installed compactc versions failed verification");
    }
    Ok(())
}

fn read_active() -> Option<String> {
    let p = paths::active_version_file().ok()?;
    fs::read_to_string(p).ok().map(|s| s.trim().to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn source_inferred_from_version() {
        assert_eq!(Source::infer("0.31.0"), Source::Upstream);
        assert_eq!(Source::infer("0.32.0-runtime-ir.1"), Source::Fork);
        assert_eq!(Source::infer("latest"), Source::Upstream);
    }

    #[test]
    fn source_repos() {
        assert_eq!(Source::Upstream.repo(), "LFDT-Minokawa/compact");
        assert_eq!(Source::Fork.repo(), "salamaashoush/compact");
    }

    #[test]
    fn archive_kind_detection() {
        assert!(is_zip("compact-x86_64-unknown-linux.zip"));
        assert!(is_tar_gz("compactc-payload-x86_64-linux.tar.gz"));
        assert!(!is_zip("foo.tar.gz"));
    }

    #[test]
    fn target_triple_resolved_at_compile_time() {
        assert_ne!(TARGET_TRIPLE, "");
    }
}
