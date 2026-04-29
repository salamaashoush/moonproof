//! Install / list / use / verify driver.

use std::fs;
use std::path::PathBuf;

use anyhow::{Context, Result};

use super::pins::ArtefactPin;
use super::{paths, pins, verify};

/// Download `pin`'s URL into the cache directory + return the cached
/// path. Re-uses an existing cached file when the sha256 matches so
/// re-runs don't re-fetch.
pub async fn download_to_cache(version: &str, pin: &ArtefactPin) -> Result<PathBuf> {
    let cache = paths::cache_dir()?;
    fs::create_dir_all(&cache).with_context(|| format!("creating {}", cache.display()))?;
    let target = cache.join(format!("compactc-{version}-installer"));

    if target.is_file() && pin.has_sha256() {
        let bytes = fs::read(&target).with_context(|| format!("reading {}", target.display()))?;
        if verify::verify_sha256(&bytes, &pin.sha256).is_ok() {
            tracing::info!(version, path = %target.display(), "cached installer matches pin sha256");
            return Ok(target);
        }
        tracing::warn!(
            version,
            "cached installer at {} doesn't match pinned sha256; re-downloading",
            target.display()
        );
    }

    let bytes = reqwest::get(&pin.url)
        .await
        .with_context(|| format!("GET {}", pin.url))?
        .error_for_status()
        .with_context(|| format!("HTTP error for {}", pin.url))?
        .bytes()
        .await
        .context("reading response body")?;

    if pin.has_sha256() {
        verify::verify_sha256(&bytes, &pin.sha256)
            .with_context(|| format!("verifying downloaded {} against pin sha256", pin.url))?;
    } else {
        tracing::warn!(
            version,
            "pin has no sha256; downloaded artefact NOT verified — populate the field in tools/upstream-pins.toml"
        );
    }
    if pin.has_signature() {
        verify::verify_minisign(&bytes, &pin.minisign)
            .with_context(|| format!("verifying minisign signature for {}", pin.url))?;
    } else {
        tracing::warn!(
            version,
            "pin has no minisign signature; install proceeding without supply-chain proof"
        );
    }

    fs::write(&target, &bytes).with_context(|| format!("writing {}", target.display()))?;
    Ok(target)
}

pub fn install(version: &str, from_source: Option<&str>, hash: Option<&str>) -> Result<()> {
    let pins = pins::load_embedded()?;

    let pin = if let Some(url) = from_source {
        let sha = hash
            .ok_or_else(|| anyhow::anyhow!("--from-source requires --hash <sha256>"))?
            .to_owned();
        ArtefactPin {
            url: url.to_owned(),
            sha256: sha,
            minisign: String::new(),
        }
    } else {
        pins.compactc
            .versions
            .get(version)
            .cloned()
            .ok_or_else(|| {
                anyhow::anyhow!(
                    "no pin entry for compactc {version} in tools/upstream-pins.toml; \
                     known versions: {}",
                    pins.compactc
                        .versions
                        .keys()
                        .cloned()
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            })?
    };

    let target_dir = paths::version_dir(version)?;
    fs::create_dir_all(&target_dir)
        .with_context(|| format!("creating {}", target_dir.display()))?;

    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .context("building tokio runtime")?;
    let cached = rt.block_on(download_to_cache(version, &pin))?;

    // The installer script handles the extraction; we just run it
    // with the target directory as PREFIX. Future iterations may
    // unpack tarballs directly to avoid the `bash` dependency.
    let status = std::process::Command::new("bash")
        .arg(&cached)
        .env("PREFIX", &target_dir)
        .status()
        .with_context(|| format!("running installer {}", cached.display()))?;
    if !status.success() {
        anyhow::bail!(
            "compactc installer for {version} failed (exit code {:?})",
            status.code()
        );
    }

    println!("installed compactc {version} into {}", target_dir.display());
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
        anyhow::bail!(
            "compactc {version} is not installed; run `moonproof toolchain install {version}` first"
        );
    }
    let active = paths::active_version_file()?;
    fs::create_dir_all(active.parent().unwrap())?;
    fs::write(&active, version).with_context(|| format!("writing {}", active.display()))?;
    println!("active compactc version: {version}");
    Ok(())
}

pub fn verify_all() -> Result<()> {
    let pins = pins::load_embedded()?;
    let dir = paths::versions_dir()?;
    if !dir.is_dir() {
        println!("(no compactc versions installed)");
        return Ok(());
    }
    let cache = paths::cache_dir()?;
    let mut all_ok = true;
    for entry in fs::read_dir(&dir).with_context(|| format!("reading {}", dir.display()))? {
        let entry = entry?;
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        let Some(pin) = pins.compactc.versions.get(&name) else {
            tracing::warn!(version = %name, "no pin entry; skipping verify");
            continue;
        };
        let cached = cache.join(format!("compactc-{name}-installer"));
        if !cached.is_file() {
            println!("{name} no cached installer to re-verify");
            continue;
        }
        let bytes = fs::read(&cached)?;
        match (pin.has_sha256(), pin.has_signature()) {
            (true, true) => {
                let sha_ok = verify::verify_sha256(&bytes, &pin.sha256).is_ok();
                let sig_ok = verify::verify_minisign(&bytes, &pin.minisign).is_ok();
                println!(
                    "{name} sha256={} minisign={}",
                    if sha_ok { "ok" } else { "MISMATCH" },
                    if sig_ok { "ok" } else { "INVALID" }
                );
                all_ok = all_ok && sha_ok && sig_ok;
            }
            (true, false) => {
                let sha_ok = verify::verify_sha256(&bytes, &pin.sha256).is_ok();
                println!(
                    "{name} sha256={} minisign=(unsigned)",
                    if sha_ok { "ok" } else { "MISMATCH" }
                );
                all_ok = all_ok && sha_ok;
            }
            (false, _) => {
                println!("{name} pin has no sha256 — skipping");
            }
        }
    }
    // Indexer-schema entries are pin-only (no installed payload to
    // re-verify on disk) — list them so `verify` reports the full
    // pin manifest's signing state in one place.
    for (version, pin) in &pins.indexer_schema {
        println!(
            "indexer-schema {version} sha256={} minisign={}",
            if pin.has_sha256() { "set" } else { "(unset)" },
            if pin.has_signature() {
                "set"
            } else {
                "(unset)"
            }
        );
    }
    if !all_ok {
        anyhow::bail!("one or more installed compactc versions failed verification");
    }
    Ok(())
}

fn read_active() -> Option<String> {
    let p = paths::active_version_file().ok()?;
    fs::read_to_string(p).ok().map(|s| s.trim().to_owned())
}
