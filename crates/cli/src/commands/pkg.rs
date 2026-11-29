//! `moonproof pkg` — manage Compact library dependencies (`moonproof.toml`
//! `[dependencies]`, `moonproof.lock`, `.moonproof/deps/`, and `COMPACT_PATH`).

use std::path::{Path, PathBuf};

use anyhow::{anyhow, bail, Context, Result};
use moonproof_config::paths::{deps_dir, lockfile_path};
use moonproof_config::schema::DependencySpec;

use crate::cli::{
    PkgAddArgs, PkgArgs, PkgCommand, PkgInstallArgs, PkgListArgs, PkgPathArgs, PkgRemoveArgs,
    PkgVerifyArgs,
};
use crate::config::resolver::resolve;
use crate::pkg::{
    install_dependencies, remove_dependency_from_manifest, validate_spec, verify_installed,
    write_dependency_to_manifest, Lockfile,
};

pub fn run(args: PkgArgs) -> Result<()> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .context("building tokio runtime")?;
    rt.block_on(run_async(args))
}

async fn run_async(args: PkgArgs) -> Result<()> {
    match args.command {
        PkgCommand::Install(a) => cmd_install(&a).await,
        PkgCommand::Add(a) => cmd_add(&a).await,
        PkgCommand::Remove(a) => cmd_remove(&a).await,
        PkgCommand::List(a) => cmd_list(&a),
        PkgCommand::Verify(a) => cmd_verify(&a),
        PkgCommand::Path(a) => cmd_path(&a),
    }
}

fn require_project() -> Result<(PathBuf, PathBuf, crate::config::resolver::ResolvedConfig)> {
    let cfg = resolve()?;
    let manifest_path = cfg.project_path.clone().ok_or_else(|| {
        anyhow!("no moonproof.toml found in the current directory or its parents")
    })?;
    let project_root = manifest_path
        .parent()
        .map(Path::to_path_buf)
        .ok_or_else(|| anyhow!("invalid moonproof.toml path"))?;
    Ok((project_root, manifest_path, cfg))
}

async fn cmd_install(args: &PkgInstallArgs) -> Result<()> {
    let (project_root, _, cfg) = require_project()?;
    let report = install_dependencies(&project_root, &cfg.merged.dependencies, args.locked).await?;

    if crate::output::is_json(args.json) {
        crate::output::print_json(&report)?;
        return Ok(());
    }

    if report.lockfile.packages.is_empty() {
        println!("No Compact dependencies declared in [dependencies] of moonproof.toml.");
        return Ok(());
    }

    for (name, pkg) in &report.lockfile.packages {
        let rev = pkg.resolved_rev.as_deref().unwrap_or("-");
        println!(
            "  installed {name} ({}, rev {}, {} .compact file(s), sha256 {}..)",
            pkg.source,
            &rev[..rev.len().min(12)],
            pkg.compact_files,
            &pkg.sha256[..12.min(pkg.sha256.len())]
        );
    }
    for warn in &report.pragma_warnings {
        eprintln!(
            "warning: `{}` ({}) declares `pragma language_version {}`, incompatible with active compactc {}",
            warn.package, warn.file, warn.constraint, warn.compiler_version
        );
    }
    println!(
        "Materialized {} package(s) into {}",
        report.lockfile.packages.len(),
        deps_dir(&project_root).display()
    );
    Ok(())
}

async fn cmd_add(args: &PkgAddArgs) -> Result<()> {
    let (project_root, manifest_path, _) = require_project()?;
    let spec = DependencySpec {
        path: args.path.clone(),
        git: args.git.clone(),
        tag: args.tag.clone(),
        branch: args.branch.clone(),
        rev: args.rev.clone(),
        npm: args.npm.clone(),
        version: args.version.clone(),
        registry: args.registry.clone(),
        subdir: args.subdir.clone(),
    };
    validate_spec(&args.name, &spec)?;
    write_dependency_to_manifest(&manifest_path, &args.name, &spec)?;

    // Reload resolved config so install sees the newly added dependency.
    let updated = crate::config::resolver::resolve_from(&project_root)?;
    let report = install_dependencies(&project_root, &updated.merged.dependencies, false).await?;

    if crate::output::is_json(args.json) {
        crate::output::print_json(&serde_json::json!({
            "added": args.name,
            "package": report.lockfile.packages.get(&args.name),
            "pragmaWarnings": report.pragma_warnings,
        }))?;
        return Ok(());
    }

    if let Some(pkg) = report.lockfile.packages.get(&args.name) {
        println!(
            "Added `{}` ({}, {} .compact file(s), sha256 {}..)",
            args.name,
            pkg.source,
            pkg.compact_files,
            &pkg.sha256[..12.min(pkg.sha256.len())]
        );
    }
    for warn in &report.pragma_warnings {
        eprintln!(
            "warning: `{}` ({}) declares `pragma language_version {}`, incompatible with active compactc {}",
            warn.package, warn.file, warn.constraint, warn.compiler_version
        );
    }
    Ok(())
}

async fn cmd_remove(args: &PkgRemoveArgs) -> Result<()> {
    let (project_root, manifest_path, _) = require_project()?;
    let removed = remove_dependency_from_manifest(&manifest_path, &args.name)?;
    if !removed {
        bail!(
            "dependency `{}` is not declared in [dependencies] of {}",
            args.name,
            manifest_path.display()
        );
    }

    let updated = crate::config::resolver::resolve_from(&project_root)?;
    let report = install_dependencies(&project_root, &updated.merged.dependencies, false).await?;

    if crate::output::is_json(args.json) {
        crate::output::print_json(&serde_json::json!({
            "removed": args.name,
            "remaining": report.lockfile.packages.len(),
        }))?;
    } else {
        println!("Removed `{}` from moonproof.toml and .moonproof/deps/", args.name);
    }
    Ok(())
}

fn cmd_list(args: &PkgListArgs) -> Result<()> {
    let (project_root, _, cfg) = require_project()?;
    let lock = Lockfile::load(&lockfile_path(&project_root))?;

    if crate::output::is_json(args.json) {
        crate::output::print_json(&serde_json::json!({
            "depsDir": deps_dir(&project_root),
            "declared": cfg.merged.dependencies,
            "locked": lock,
        }))?;
        return Ok(());
    }

    if cfg.merged.dependencies.is_empty() {
        println!("No Compact dependencies declared in moonproof.toml.");
        return Ok(());
    }

    for (name, spec) in &cfg.merged.dependencies {
        let locked = lock.as_ref().and_then(|l| l.packages.get(name));
        let status = if let Some(entry) = locked {
            let rev = entry.resolved_rev.as_deref().unwrap_or("-");
            let pragma = entry.pragma_version.as_deref().unwrap_or("unspecified");
            format!(
                "{} (rev {}, {} .compact, pragma {}, sha256 {}..)",
                entry.source,
                &rev[..rev.len().min(12)],
                entry.compact_files,
                pragma,
                &entry.sha256[..12.min(entry.sha256.len())]
            )
        } else {
            let src = spec
                .path
                .as_deref()
                .or(spec.git.as_deref())
                .or(spec.npm.as_deref())
                .unwrap_or("?");
            format!("{src} (not installed — run `moonproof pkg install`)")
        };
        println!("  {name}: {status}");
    }
    Ok(())
}

fn cmd_verify(args: &PkgVerifyArgs) -> Result<()> {
    let (project_root, _, cfg) = require_project()?;
    let report = verify_installed(&project_root, &cfg.merged.dependencies)?;

    if crate::output::is_json(args.json) {
        crate::output::print_json(&report)?;
    } else if report.passed() {
        println!("OK: verified {} Compact package(s) against moonproof.lock", report.verified);
    } else {
        for f in &report.failures {
            eprintln!("FAIL: {f}");
        }
    }

    if !report.passed() {
        bail!(
            "package verification failed with {} issue(s)",
            report.failures.len()
        );
    }
    Ok(())
}

fn cmd_path(args: &PkgPathArgs) -> Result<()> {
    let (project_root, _, _) = require_project()?;
    let d = deps_dir(&project_root);
    let compact_path = moonproof_compactc_runner::build_compact_path(&[d])?
        .map_or_default(|s| s.to_string_lossy().into_owned());
    if crate::output::is_json(args.json) {
        crate::output::print_json(&serde_json::json!({ "compactPath": compact_path }))?;
    } else {
        println!("{compact_path}");
    }
    Ok(())
}
