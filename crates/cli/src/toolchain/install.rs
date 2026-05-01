//! Install / list / use / verify driver.
//!
//! Default flow: download a compactc release tarball from the
//! `salamaashoush/compact` fork (which emits `runtime-ir.cbor`),
//! extract into `~/.compact/versions/<version>/<triple>/`.
//!
//! The tarball is self-contained — it bundles `compactc` +
//! `compactc.bin` + `zkir` + `zkir-v3` (matches upstream's layout).
//! No external runtime dependency; the binary is statically linked.

use std::fs;
use std::path::Path;

use anyhow::{bail, Context, Result};
use flate2::read::GzDecoder;
use tar::Archive;

use super::paths;

/// The compactc fork moonproof targets by default — the patched build
/// that emits `runtime-ir.cbor` next to the existing artifacts.
pub const DEFAULT_FORK_VERSION: &str = "0.31.101-runtime-ir.1";

const TARGET_TRIPLE: &str = if cfg!(target_os = "linux") && cfg!(target_arch = "x86_64") {
    "x86_64-unknown-linux-musl"
} else if cfg!(target_os = "linux") && cfg!(target_arch = "aarch64") {
    "aarch64-unknown-linux-musl"
} else if cfg!(target_os = "macos") && cfg!(target_arch = "x86_64") {
    "x86_64-apple-darwin"
} else if cfg!(target_os = "macos") && cfg!(target_arch = "aarch64") {
    "aarch64-apple-darwin"
} else if cfg!(target_os = "windows") && cfg!(target_arch = "x86_64") {
    "x86_64-pc-windows-msvc"
} else {
    // Fallback — install will still work as long as the release ships
    // a directory under this name.
    "x86_64-unknown-linux-musl"
};

pub fn install(version: &str, from_url: Option<&str>) -> Result<()> {
    let url = match from_url {
        Some(u) => u.to_owned(),
        None => default_release_url(version),
    };
    let target_dir = paths::version_dir(version)?;
    fs::create_dir_all(&target_dir)
        .with_context(|| format!("creating {}", target_dir.display()))?;

    println!("downloading {url}");
    let bytes = download(&url)?;
    extract(&bytes, &target_dir)?;

    let installed = target_dir.join(TARGET_TRIPLE).join("compactc");
    if !installed.exists() {
        bail!(
            "extracted tarball did not produce {} — check the release contents at {}",
            installed.display(),
            url,
        );
    }

    println!(
        "installed compactc {version} into {} (binary: {})",
        target_dir.display(),
        installed.display(),
    );
    println!("select with `moonproof toolchain use {version}`, then add the install dir to PATH:",);
    println!(
        "  export PATH=\"{}:$PATH\"",
        installed.parent().unwrap().display()
    );
    Ok(())
}

fn default_release_url(version: &str) -> String {
    // Linux x86_64 is the only artifact the fork ships today; other
    // triples land here as a fall-through to the same asset and will
    // 404 until the fork's release workflow grows matrix coverage.
    // The repeated arm is intentional — keeping linux-x86_64 listed
    // explicitly documents that it's the supported triple, not a
    // typo of the wildcard.
    #[allow(clippy::match_same_arms)]
    let asset = match TARGET_TRIPLE {
        "x86_64-unknown-linux-musl" => "compactc-payload-x86_64-linux.tar.gz",
        "aarch64-unknown-linux-musl" => "compactc-payload-aarch64-linux.tar.gz",
        "x86_64-apple-darwin" => "compactc-payload-x86_64-macos.tar.gz",
        "aarch64-apple-darwin" => "compactc-payload-aarch64-macos.tar.gz",
        _ => "compactc-payload-x86_64-linux.tar.gz",
    };
    format!(
        "https://github.com/salamaashoush/compact/releases/download/compactc-v{version}/{asset}"
    )
}

fn download(url: &str) -> Result<Vec<u8>> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .context("building tokio runtime")?;
    rt.block_on(async {
        let bytes = reqwest::get(url)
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

fn extract(bytes: &[u8], target_dir: &Path) -> Result<()> {
    let dec = GzDecoder::new(bytes);
    let mut archive = Archive::new(dec);
    archive
        .unpack(target_dir)
        .with_context(|| format!("extracting tarball into {}", target_dir.display()))?;
    Ok(())
}

pub fn list() -> Result<()> {
    let active = read_active().unwrap_or_default();
    let dir = paths::versions_dir()?;
    if !dir.is_dir() {
        println!("(no compactc versions installed)");
        return Ok(());
    }
    let mut entries = Vec::new();
    for entry in fs::read_dir(&dir).with_context(|| format!("reading {}", dir.display()))? {
        let entry = entry?;
        if entry.file_type()?.is_dir() {
            if let Some(name) = entry.file_name().to_str() {
                entries.push(name.to_owned());
            }
        }
    }
    entries.sort();
    if entries.is_empty() {
        println!("(no compactc versions installed)");
        return Ok(());
    }
    for v in entries {
        let marker = if v == active { "*" } else { " " };
        println!("{marker} {v}");
    }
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
    println!("active compactc version: {version}");
    Ok(())
}

/// Walk every installed version and check the binary actually runs.
pub fn verify_all() -> Result<()> {
    let dir = paths::versions_dir()?;
    if !dir.is_dir() {
        println!("(no compactc versions installed)");
        return Ok(());
    }
    let mut all_ok = true;
    for entry in fs::read_dir(&dir).with_context(|| format!("reading {}", dir.display()))? {
        let entry = entry?;
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        let bin = entry.path().join(TARGET_TRIPLE).join("compactc");
        if !bin.is_file() {
            println!("{name} compactc missing at {}", bin.display());
            all_ok = false;
            continue;
        }
        let out = std::process::Command::new(&bin).arg("--version").output();
        match out {
            Ok(o) if o.status.success() => {
                let v = String::from_utf8_lossy(&o.stdout).trim().to_owned();
                println!("{name} ok ({v})");
            }
            Ok(o) => {
                println!("{name} run failed: status {}", o.status);
                all_ok = false;
            }
            Err(e) => {
                println!("{name} run failed: {e}");
                all_ok = false;
            }
        }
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
    fn default_release_url_format() {
        let url = default_release_url("0.31.101-runtime-ir.1");
        assert!(url.contains("salamaashoush/compact"));
        assert!(url.contains("compactc-v0.31.101-runtime-ir.1"));
        assert!(
            url.ends_with(".tar.gz"),
            "URL must point at a tarball: {url}"
        );
    }

    #[test]
    fn target_triple_resolved_at_compile_time() {
        // Just assert it's non-empty so the const expression doesn't
        // collapse to "" via a typo in a future cfg arm.
        assert!(!TARGET_TRIPLE.is_empty());
    }
}
