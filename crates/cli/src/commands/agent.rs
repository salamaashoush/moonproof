//! `moonproof agent init` — scaffold `AGENTS.md`, `.mcp.json`, and
//! progressive-disclosure Compact Agent Skills (`SKILL.md`).

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use moonproof_mcp::knowledge::{
    AGENTS_MD_TEMPLATE, CURSOR_RULE_TEMPLATE, SKILL_COMPACT_AUTHORING, SKILL_COMPACT_PRIVACY_AUDIT,
    SKILL_COMPACT_TESTING_PROFILING,
};
use serde_json::{json, Value};

use crate::cli::{AgentArgs, AgentCommand, AgentInitArgs};
use crate::output;

pub fn run(args: &AgentArgs) -> Result<()> {
    match &args.command {
        AgentCommand::Init(init) => run_init(init),
    }
}

fn run_init(args: &AgentInitArgs) -> Result<()> {
    let root = match &args.dir {
        Some(p) => p.clone(),
        None => std::env::current_dir().context("resolving current working directory")?,
    };
    std::fs::create_dir_all(&root).with_context(|| format!("creating {}", root.display()))?;

    let mut created = Vec::new();
    let mut updated = Vec::new();
    let mut skipped = Vec::new();

    write_template(
        &root,
        "AGENTS.md",
        AGENTS_MD_TEMPLATE,
        args.force,
        &mut created,
        &mut updated,
        &mut skipped,
    )?;

    if args.claude {
        write_template(
            &root,
            "CLAUDE.md",
            AGENTS_MD_TEMPLATE,
            args.force,
            &mut created,
            &mut updated,
            &mut skipped,
        )?;
    }

    if args.cursor {
        write_template(
            &root,
            ".cursor/rules/compact.mdc",
            CURSOR_RULE_TEMPLATE,
            args.force,
            &mut created,
            &mut updated,
            &mut skipped,
        )?;
    }

    if !args.no_skills {
        for (rel, content) in [
            (
                ".agents/skills/compact-authoring/SKILL.md",
                SKILL_COMPACT_AUTHORING,
            ),
            (
                ".agents/skills/compact-privacy-audit/SKILL.md",
                SKILL_COMPACT_PRIVACY_AUDIT,
            ),
            (
                ".agents/skills/compact-testing-and-profiling/SKILL.md",
                SKILL_COMPACT_TESTING_PROFILING,
            ),
        ] {
            write_template(
                &root,
                rel,
                content,
                args.force,
                &mut created,
                &mut updated,
                &mut skipped,
            )?;
        }
    }

    if !args.no_mcp {
        merge_mcp_json(&root, &mut created, &mut updated, &mut skipped)?;
    }

    if output::is_json(false) {
        output::print_json(&json!({
            "root": root.display().to_string(),
            "created": created,
            "updated": updated,
            "skipped": skipped,
        }))?;
    } else {
        for path in &created {
            output::success(&format!("created {path}"));
        }
        for path in &updated {
            output::success(&format!("updated {path}"));
        }
        for path in &skipped {
            output::warn(&format!(
                "skipped existing {path} (use --force to overwrite)"
            ));
        }
    }

    Ok(())
}

fn write_template(
    root: &Path,
    rel: &str,
    content: &str,
    force: bool,
    created: &mut Vec<String>,
    updated: &mut Vec<String>,
    skipped: &mut Vec<String>,
) -> Result<()> {
    let target: PathBuf = root.join(rel);
    if target.exists() {
        if !force {
            skipped.push(rel.to_owned());
            return Ok(());
        }
        std::fs::write(&target, content)
            .with_context(|| format!("writing {}", target.display()))?;
        updated.push(rel.to_owned());
        return Ok(());
    }
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("creating {}", parent.display()))?;
    }
    std::fs::write(&target, content).with_context(|| format!("writing {}", target.display()))?;
    created.push(rel.to_owned());
    Ok(())
}

fn merge_mcp_json(
    root: &Path,
    created: &mut Vec<String>,
    updated: &mut Vec<String>,
    skipped: &mut Vec<String>,
) -> Result<()> {
    let rel = ".mcp.json";
    let path = root.join(rel);
    let moonproof_entry = json!({
        "command": "moonproof",
        "args": ["mcp"]
    });

    if !path.exists() {
        let doc = json!({
            "mcpServers": {
                "moonproof": moonproof_entry
            }
        });
        std::fs::write(&path, format!("{}\n", serde_json::to_string_pretty(&doc)?))
            .with_context(|| format!("writing {}", path.display()))?;
        created.push(rel.to_owned());
        return Ok(());
    }

    let raw =
        std::fs::read_to_string(&path).with_context(|| format!("reading {}", path.display()))?;
    let mut doc: Value = serde_json::from_str(&raw)
        .with_context(|| format!("parsing existing {}", path.display()))?;

    let servers = doc
        .as_object_mut()
        .context(".mcp.json root must be a JSON object")?
        .entry("mcpServers")
        .or_insert_with(|| json!({}))
        .as_object_mut()
        .context(".mcp.json `mcpServers` must be a JSON object")?;

    if servers.get("moonproof") == Some(&moonproof_entry) {
        skipped.push(rel.to_owned());
        return Ok(());
    }

    servers.insert("moonproof".to_owned(), moonproof_entry);
    std::fs::write(&path, format!("{}\n", serde_json::to_string_pretty(&doc)?))
        .with_context(|| format!("writing {}", path.display()))?;
    updated.push(rel.to_owned());
    Ok(())
}
