//! Interactive REPL loop: rustyline for line editing + persistent
//! history, [`crate::engine::Engine`] for evaluation.
//!
//! Day 1-2 scope: pure JS eval (no host functions yet beyond
//! `console`). Loop exits cleanly on Ctrl-D, Ctrl-C, or `.exit`.

use std::path::PathBuf;

use anyhow::{Context as _, Result};
use rustyline::error::ReadlineError;
use rustyline::{DefaultEditor, Editor};

use crate::engine::Engine;
use crate::ConsoleArgs;

const PROMPT: &str = "moonproof> ";
const CONTINUATION: &str = "       ... ";

/// Resolve the persistent history path. Defaults to
/// `<user_config_dir>/moonproof/repl_history`; explicit override via
/// `args.history_path`.
fn history_path(args: &ConsoleArgs) -> Result<PathBuf> {
    if let Some(p) = &args.history_path {
        return Ok(p.clone());
    }
    let cfg = dirs::config_dir()
        .context("no XDG / Known Folder config dir available for repl history")?;
    Ok(cfg.join("moonproof").join("repl_history"))
}

pub fn run(args: ConsoleArgs) -> Result<()> {
    let engine = Engine::new(args.clone())?;
    let mut editor: Editor<(), _> = DefaultEditor::new().context("constructing line editor")?;

    let history = history_path(&args)?;
    if let Some(parent) = history.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("creating {}", parent.display()))?;
    }
    if history.exists() {
        let _ = editor.load_history(&history);
    }

    print_banner(&args);

    let mut buffer = String::new();
    loop {
        let prompt = if buffer.is_empty() { PROMPT } else { CONTINUATION };
        match editor.readline(prompt) {
            Ok(line) => {
                let trimmed = line.trim();
                if buffer.is_empty() && handle_dot_command(trimmed) {
                    if trimmed == ".exit" {
                        break;
                    }
                    let _ = editor.add_history_entry(line.as_str());
                    continue;
                }
                if !buffer.is_empty() {
                    buffer.push('\n');
                }
                buffer.push_str(&line);

                match engine.eval(&buffer) {
                    Ok(rendered) => {
                        let _ = editor.add_history_entry(buffer.as_str());
                        buffer.clear();
                        if let Some(text) = rendered {
                            println!("{text}");
                        }
                    }
                    Err(err) => {
                        if is_incomplete(&err) {
                            // Expression spans multiple lines; keep
                            // accumulating until parse succeeds or the
                            // user aborts with Ctrl-C.
                            continue;
                        }
                        let _ = editor.add_history_entry(buffer.as_str());
                        buffer.clear();
                        eprintln!("error: {err:#}");
                    }
                }
            }
            Err(ReadlineError::Interrupted) => {
                if !buffer.is_empty() {
                    buffer.clear();
                    println!("(input cleared)");
                    continue;
                }
                println!("^C (use .exit or Ctrl-D to leave)");
            }
            Err(ReadlineError::Eof) => break,
            Err(err) => {
                eprintln!("readline error: {err}");
                break;
            }
        }
    }

    if let Err(e) = editor.save_history(&history) {
        tracing::warn!(target: "moonproof::console", "failed to save history at {}: {e}", history.display());
    }
    Ok(())
}

fn print_banner(args: &ConsoleArgs) {
    let version = env!("CARGO_PKG_VERSION");
    let net = args.network.as_deref().unwrap_or("(unbound)");
    let wallet = args.wallet.as_deref().unwrap_or("(none)");
    println!("moonproof console v{version}");
    println!("network: {net}    wallet: {wallet}");
    println!("type .help for commands, .exit or Ctrl-D to leave");
}

fn handle_dot_command(line: &str) -> bool {
    match line {
        ".help" => {
            println!(".help    show this help");
            println!(".exit    quit the REPL (also Ctrl-D)");
            println!();
            println!("contract:");
            println!("  load(path)             load runtime-ir.cbor or .compact (cached)");
            println!("  await deploy(ir, args) deploy + wait, returns Proxy");
            println!("  await join(ir, addr)   attach to deployed address");
            println!("  await c.<circuit>(...)  invoke provable circuit on Proxy");
            println!("  await c.ledger.<f>()   read on-chain ledger field");
            println!();
            println!("wallet:");
            println!("  wallet.address()                 NIGHT bech32");
            println!("  wallet.balance()                 NIGHT/DUST/shielded summary");
            println!("  wallet.sync()                    force a fresh indexer drain");
            println!("  wallet.coins()                   live shielded coins");
            println!("  await wallet.transfer(addr, amt)");
            println!("  await wallet.faucet(amt?)        50000 NIGHT default");
            println!("  await wallet.registerDust()");
            println!();
            println!("network / contracts:");
            println!("  network.current() / network.list()");
            println!("  contracts.list() / contracts.deployed(name)");
            println!();
            println!("preamble:");
            println!("  hex.encode(bytes) / hex.decode(str)");
            println!("  time.now()");
            true
        }
        ".exit" => true,
        _ => false,
    }
}

/// Detect a parser error that means the input is not yet a complete
/// expression — a multi-line block, an unterminated string, etc. The
/// REPL should keep accepting lines instead of reporting the error.
///
/// QuickJS reports EOF inside an expression as
/// `unexpected token in expression: ''` (the empty single-quoted
/// token IS the EOF marker). Other parse errors carry the real token
/// or message text — those should surface immediately.
fn is_incomplete(err: &anyhow::Error) -> bool {
    let msg = format!("{err:#}").to_lowercase();
    msg.contains("unexpected token in expression: ''")
        || msg.contains("unexpected end of input")
        || msg.contains("unexpected end of source")
        || msg.contains("unterminated")
        || msg.contains("expecting '}'")
        || msg.contains("expecting ')'")
        || msg.contains("expecting ']'")
}
