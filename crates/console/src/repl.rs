//! Interactive REPL loop: rustyline for line editing + persistent
//! history, [`crate::engine::Engine`] for evaluation.
//!
//! The line editor is wired with a [`ConsoleHelper`] that drives
//! tab completion against both the static REPL globals and the live
//! QuickJS context (so `c.<TAB>` enumerates the deployed-contract
//! Proxy's circuits + ledger fields by evaluating `Object.keys(c)`).

use std::path::PathBuf;
use std::sync::Arc;

use anyhow::{Context as _, Result};
use rustyline::completion::{Completer, Pair};
use rustyline::highlight::Highlighter;
use rustyline::hint::Hinter;
use rustyline::history::DefaultHistory;
use rustyline::validate::Validator;
use rustyline::{error::ReadlineError, Editor, Helper};

use crate::engine::Engine;
use crate::ConsoleArgs;

const PROMPT: &str = "moonproof> ";
const CONTINUATION: &str = "       ... ";

/// Top-level globals the completer offers when no `.` precedes the
/// cursor. Internal `__*` globals (`__format`, `__callCircuit`,
/// `__readLedger`, `__wrapDeployed`) are intentionally hidden — the
/// preamble owns them and exposing them invites accidental misuse.
const ROOT_GLOBALS: &[&str] = &[
    "load",
    "deploy",
    "join",
    "compactc",
    "wallet",
    "network",
    "contracts",
    "hex",
    "time",
    "console",
    "globalThis",
    "JSON",
    "Object",
    "Array",
    "Math",
    "Promise",
    "BigInt",
];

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
    let engine = Arc::new(Engine::new(args.clone())?);
    let helper = ConsoleHelper {
        engine: engine.clone(),
    };
    let mut editor: Editor<ConsoleHelper, DefaultHistory> =
        Editor::new().context("constructing line editor")?;
    editor.set_helper(Some(helper));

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
            println!("  network.current() / network.list() / network.use(name)");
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

/// rustyline `Helper` that drives identifier completion against the
/// REPL's static globals and the QuickJS context. Hint / highlight /
/// validate keep the rustyline defaults so the helper stays small.
struct ConsoleHelper {
    engine: Arc<Engine>,
}

impl Helper for ConsoleHelper {}
impl Hinter for ConsoleHelper {
    type Hint = String;
}
impl Highlighter for ConsoleHelper {}
impl Validator for ConsoleHelper {}

impl Completer for ConsoleHelper {
    type Candidate = Pair;

    fn complete(
        &self,
        line: &str,
        pos: usize,
        _ctx: &rustyline::Context<'_>,
    ) -> rustyline::Result<(usize, Vec<Pair>)> {
        let (start, fragment) = split_fragment(line, pos);

        // Dot-chain completion: `expr.partial<TAB>` evaluates
        // `Object.keys(expr)` and filters by `partial`. The expr is
        // everything from `start` back to the previous identifier
        // boundary (we don't try to handle parens for v1).
        if let Some((expr_start, expr, partial)) = split_dot_chain(line, pos) {
            let mut keys = self.engine.keys_of(expr);
            keys.retain(|k| k.starts_with(partial));
            keys.sort();
            keys.dedup();
            let pairs = keys
                .into_iter()
                .map(|k| Pair {
                    display: k.clone(),
                    replacement: k,
                })
                .collect();
            // Replace from after the dot, not from `expr_start`.
            let replace_at = expr_start + expr.len() + 1;
            return Ok((replace_at, pairs));
        }

        // Bare identifier — match against static globals + every
        // top-level key the QuickJS context currently exposes.
        let mut all: Vec<String> = ROOT_GLOBALS.iter().map(|s| (*s).to_owned()).collect();
        for k in self.engine.keys_of("globalThis") {
            if !k.starts_with("__") && !all.iter().any(|x| x == &k) {
                all.push(k);
            }
        }
        all.retain(|k| k.starts_with(fragment));
        all.sort();
        all.dedup();
        let pairs = all
            .into_iter()
            .map(|k| Pair {
                display: k.clone(),
                replacement: k,
            })
            .collect();
        Ok((start, pairs))
    }
}

/// Walk back from `pos` to the start of the current identifier
/// fragment. Returns `(start, fragment)` so the completer knows
/// where to splice its replacement.
fn split_fragment(line: &str, pos: usize) -> (usize, &str) {
    let bytes = line.as_bytes();
    let mut start = pos;
    while start > 0 {
        let prev = bytes[start - 1];
        if prev.is_ascii_alphanumeric() || prev == b'_' || prev == b'$' {
            start -= 1;
        } else {
            break;
        }
    }
    (start, &line[start..pos])
}

/// Detect dot-chain completion: a fragment of the form
/// `<expr>.<partial>` where `<expr>` is a sequence of `.`-separated
/// identifiers (no parens / brackets in v1). Returns
/// `(expr_start_offset, expr_text, partial)` when the cursor is
/// after a `.`; `None` for plain identifier completion.
fn split_dot_chain(line: &str, pos: usize) -> Option<(usize, &str, &str)> {
    let (frag_start, partial) = split_fragment(line, pos);
    if frag_start == 0 || line.as_bytes()[frag_start - 1] != b'.' {
        return None;
    }
    // Walk back across the dotted expression.
    let bytes = line.as_bytes();
    let mut expr_start = frag_start - 1;
    while expr_start > 0 {
        let prev = bytes[expr_start - 1];
        if prev.is_ascii_alphanumeric() || prev == b'_' || prev == b'$' || prev == b'.' {
            expr_start -= 1;
        } else {
            break;
        }
    }
    let expr = &line[expr_start..frag_start - 1];
    if expr.is_empty() {
        return None;
    }
    Some((expr_start, expr, partial))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_fragment_finds_token_under_cursor() {
        let (start, frag) = split_fragment("wal", 3);
        assert_eq!(start, 0);
        assert_eq!(frag, "wal");
    }

    #[test]
    fn split_fragment_handles_mid_line_cursor() {
        let (start, frag) = split_fragment("let x = wallet.balance()", 12);
        assert_eq!(start, 8);
        assert_eq!(frag, "wall");
    }

    #[test]
    fn split_dot_chain_extracts_expr_and_partial() {
        let result = split_dot_chain("c.in", 4);
        assert_eq!(result, Some((0, "c", "in")));
    }

    #[test]
    fn split_dot_chain_handles_nested_dots() {
        let result = split_dot_chain("c.ledger.ro", 11);
        assert_eq!(result, Some((0, "c.ledger", "ro")));
    }

    #[test]
    fn split_dot_chain_returns_none_without_dot() {
        let result = split_dot_chain("wallet", 6);
        assert_eq!(result, None);
    }
}
