//! Interactive REPL loop: rustyline for line editing + persistent
//! history, [`crate::engine::Engine`] for evaluation.
//!
//! The line editor is wired with a [`ConsoleHelper`] that drives
//! tab completion against both the static REPL globals and the live
//! QuickJS context (so `c.<TAB>` enumerates the deployed-contract
//! Proxy's circuits + ledger fields by evaluating `Object.keys(c)`).

use std::borrow::Cow;
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

use anyhow::{Context as _, Result};
use rustyline::completion::{Completer, Pair};
use rustyline::highlight::{CmdKind, Highlighter};
use rustyline::hint::Hinter;
use rustyline::history::DefaultHistory;
use rustyline::validate::Validator;
use rustyline::{error::ReadlineError, Editor, Helper};
use syntect::easy::HighlightLines;
use syntect::highlighting::{Theme, ThemeSet};
use syntect::parsing::{SyntaxReference, SyntaxSet};
use syntect::util::as_24_bit_terminal_escaped;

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
    "scopedTx",
    "compactc",
    "wallet",
    "network",
    "contracts",
    "tx",
    "prove",
    "address",
    "process",
    "require",
    "fs",
    "path",
    "fetch",
    "Buffer",
    "bytes",
    "rng",
    "hex",
    "time",
    "until",
    "assert",
    "assertEq",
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

/// Non-interactive entry point: build the same engine the REPL uses,
/// evaluate the entire file body in promise mode, print the last
/// expression's value (when not `undefined`), and return. Errors
/// surface as `Err(_)` so the CLI translates them into a non-zero
/// process exit code. No history loading, no banner — pipeline-mode.
pub fn exec_file(args: ConsoleArgs, path: &std::path::Path) -> Result<()> {
    let source = std::fs::read_to_string(path)
        .with_context(|| format!("reading {}", path.display()))?;
    let engine = Engine::new(args)?;
    if let Some(rendered) = engine.eval(&source)? {
        println!("{rendered}");
    }
    Ok(())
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
    let mut session_source: Vec<String> = Vec::new();
    loop {
        let prompt = if buffer.is_empty() { PROMPT } else { CONTINUATION };
        match editor.readline(prompt) {
            Ok(line) => {
                let trimmed = line.trim();
                if buffer.is_empty() && trimmed.starts_with('.') {
                    match handle_dot_command(trimmed, &mut session_source, engine.as_ref()) {
                        DotOutcome::Exit => break,
                        DotOutcome::Continue => {
                            let _ = editor.add_history_entry(line.as_str());
                            continue;
                        }
                        DotOutcome::None => {}
                    }
                }
                if !buffer.is_empty() {
                    buffer.push('\n');
                }
                buffer.push_str(&line);

                match engine.eval(&buffer) {
                    Ok(rendered) => {
                        let _ = editor.add_history_entry(buffer.as_str());
                        session_source.push(buffer.clone());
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

/// Outcome of a dot-prefixed REPL meta-command.
enum DotOutcome {
    /// Input was not a dot command; fall through to the JS evaluator.
    None,
    /// Dot command handled; continue the read loop.
    Continue,
    /// Dot command requested REPL shutdown.
    Exit,
}

fn handle_dot_command(
    line: &str,
    session_source: &mut Vec<String>,
    engine: &Engine,
) -> DotOutcome {
    let (cmd, arg) = match line.split_once(char::is_whitespace) {
        Some((c, a)) => (c, a.trim()),
        None => (line, ""),
    };
    match cmd {
        ".help" => {
            print_help();
            DotOutcome::Continue
        }
        ".save" => {
            if arg.is_empty() {
                eprintln!("usage: .save <file>");
            } else {
                save_session(arg, session_source);
            }
            DotOutcome::Continue
        }
        ".load-session" => {
            if arg.is_empty() {
                eprintln!("usage: .load-session <file>");
            } else {
                load_session(arg, session_source, engine);
            }
            DotOutcome::Continue
        }
        ".exit" => DotOutcome::Exit,
        _ => DotOutcome::None,
    }
}

fn print_help() {
    println!(".help                    show this help");
    println!(".save <file>             write evaluated session to a JS file");
    println!(".load-session <file>     evaluate JS file in current session");
    println!(".exit                    quit the REPL (also Ctrl-D)");
    println!();
    println!("contract:");
    println!("  load(path)               load runtime-ir.cbor or .compact (cached)");
    println!("  await deploy(ir, args, {{witnesses?, initialState?}})  deploy + wait, returns Proxy");
    println!("  await join(ir, addr, {{witnesses?}})                   attach to deployed address");
    println!("  await c.<circuit>(...)                                invoke provable circuit");
    println!("  await c.ledger.<f>()                                  read on-chain ledger field");
    println!("  await c.circuitMaintenanceTx[<id>].removeVerifierKey()");
    println!("  await c.circuitMaintenanceTx[<id>].insertVerifierKey(vkBytes)");
    println!("  await c.contractMaintenanceTx.replaceAuthority(signingKeyBytes)");
    println!("  await scopedTx(async (ctx) => {{ await c1.foo(); await c2.bar(); }}, {{scopeName?}})");
    println!();
    println!("  witnesses option: {{ name: (privateState, args) => ({{observed, next}}) }}");
    println!("  bigints round-trip via JSON.stringify replacer → decimal strings");
    println!();
    println!("wallet:");
    println!("  await wallet.address()           NIGHT bech32");
    println!("  await wallet.balance()           NIGHT/DUST/shielded summary");
    println!("  await wallet.sync()              force a fresh indexer drain");
    println!("  await wallet.coins()             live shielded coins");
    println!("  await wallet.transfer(addr, amt)");
    println!("  await wallet.faucet(amt?)        50000 NIGHT default");
    println!("  await wallet.registerDust()");
    println!("  await wallet.sign(msg, encoding?)  encoding: text|hex|base64|file");
    println!("  wallet.verify(msg, sigHex, vkHex, encoding?)");
    println!("  await wallet.history()           on-disk tx history");
    println!();
    println!("network:");
    println!("  network.current() / network.list() / network.use(name)");
    println!();
    println!("contracts:");
    println!("  contracts.list() / contracts.deployed(name)");
    println!("  contracts.inspect(name)            -> {{compactcVersion, circuits, ledger, witnesses, …}}");
    println!("  await contracts.verify(name, address?)  -> {{matched, mismatched, ok}}");
    println!();
    println!("transactions:");
    println!("  await tx(hash)                                    fetch + decode finalized tx");
    println!("  await tx.wait(hash, {{intervalMs?, timeoutMs?}})    poll until indexer has the tx");
    println!();
    println!("prove:");
    println!("  prove.k(irBytesOrHexOrPath)      extract circuit k from ZKIR");
    println!("  await prove.fetchParams(k)       prefetch SRS for circuit size");
    println!("  prove.circuitInfo(jsonZkir)      analyse JSON ZKIR (k + version)");
    println!("  await prove.preimage(bytes)      full proof from tagged preimage payload");
    println!("  await prove.tx(bytes)            prove a full transaction (bytes-in/out)");
    println!("  await prove.check(bytes)         check a preimage; returns public inputs");
    println!();
    println!("address:");
    println!("  address.parseUnshielded(bech32)   -> {{kind, hex}}");
    println!("  address.formatUnshielded(hex, network?)");
    println!("  address.parseShielded(bech32)     -> {{kind, coinPublicKeyHex, encryptionPublicKeyHex}}");
    println!();
    println!("scripting:");
    println!("  process.argv (script args from argv[2]) / process.env.NAME / process.exit(code) / process.cwd()");
    println!("  fs / path                        node:fs and node:path, bound globally");
    println!("  require('node:…') / await import('…')   the Node modules, and 'moonproof' for this surface");
    println!("  fetch / Buffer / TextEncoder / crypto.getRandomValues / setTimeout");
    println!("  bytes.utf8Encode / utf8Decode / sha256 / blake2b / base64Encode / base64Decode");
    println!("  hex.encode(bytes) / hex.decode(str)");
    println!("  rng.seed(n) / rng.reset() / rng.seeded() / rng.bytes(n)");
    println!("  await time.sleep(ms)");
    println!("  await until(pred, {{intervalMs?, timeoutMs?}})");
    println!("  assert(cond, msg?) / assertEq(a, b, msg?)");
    println!("  console.log/info/warn/error/dir/table");
    println!();
    println!("preamble:");
    println!("  time.now()");
}

fn save_session(path: &str, session_source: &[String]) {
    let body = render_session_source(session_source);
    match std::fs::write(path, body.as_bytes()) {
        Ok(()) => println!("wrote {} statement(s) to {}", session_source.len(), path),
        Err(e) => eprintln!("error: writing {path}: {e}"),
    }
}

/// Concatenate every accepted REPL buffer with a separating newline,
/// terminating with a final newline so editors don't complain. Each
/// stored entry already represents one fully-parsed input (which may
/// span multiple physical lines), so a blank line between entries
/// keeps the output readable when re-played by hand.
fn render_session_source(session_source: &[String]) -> String {
    let mut out = String::new();
    for entry in session_source {
        out.push_str(entry);
        if !entry.ends_with('\n') {
            out.push('\n');
        }
        out.push('\n');
    }
    out
}

fn load_session(path: &str, session_source: &mut Vec<String>, engine: &Engine) {
    let source = match std::fs::read_to_string(path) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("error: reading {path}: {e}");
            return;
        }
    };
    match engine.eval(&source) {
        Ok(rendered) => {
            session_source.push(source);
            if let Some(text) = rendered {
                println!("{text}");
            }
            println!("loaded {path}");
        }
        Err(err) => {
            eprintln!("error evaluating {path}: {err:#}");
        }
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
impl Validator for ConsoleHelper {}

/// Lazily-loaded syntect bundle: bundled syntax set + theme + the
/// JavaScript syntax reference. Built once on first use; loading the
/// default `SyntaxSet` parses the bundled `.sublime-syntax` files
/// (~10–30ms cold) so we pay it once per session, not per keystroke.
struct HighlightCtx {
    syntax_set: SyntaxSet,
    theme: Theme,
    js: SyntaxReference,
}

static HIGHLIGHT: OnceLock<HighlightCtx> = OnceLock::new();

fn highlight_ctx() -> &'static HighlightCtx {
    HIGHLIGHT.get_or_init(|| {
        let syntax_set = SyntaxSet::load_defaults_newlines();
        let theme_set = ThemeSet::load_defaults();
        // base16-ocean.dark renders well on both light and dark
        // terminals — same default as `bat` ships with.
        let theme = theme_set
            .themes
            .get("base16-ocean.dark")
            .cloned()
            .unwrap_or_else(|| theme_set.themes.values().next().cloned().expect("at least one theme"));
        let js = syntax_set
            .find_syntax_by_extension("js")
            .or_else(|| syntax_set.find_syntax_by_name("JavaScript"))
            .cloned()
            .unwrap_or_else(|| syntax_set.find_syntax_plain_text().clone());
        HighlightCtx {
            syntax_set,
            theme,
            js,
        }
    })
}

impl Highlighter for ConsoleHelper {
    fn highlight<'l>(&self, line: &'l str, _pos: usize) -> Cow<'l, str> {
        if line.is_empty() {
            return Cow::Borrowed(line);
        }
        let ctx = highlight_ctx();
        let mut h = HighlightLines::new(&ctx.js, &ctx.theme);
        let regions = match h.highlight_line(line, &ctx.syntax_set) {
            Ok(r) => r,
            Err(_) => return Cow::Borrowed(line),
        };
        // `as_24_bit_terminal_escaped(_, false)` skips a default
        // background; we append a final `\x1b[0m` so subsequent
        // rustyline output (continuation prompt, hint) starts in a
        // known-clean SGR state.
        let escaped = as_24_bit_terminal_escaped(&regions, false);
        Cow::Owned(format!("{escaped}\x1b[0m"))
    }

    fn highlight_hint<'h>(&self, hint: &'h str) -> Cow<'h, str> {
        // Dim the inline signature hint so it visually recedes from
        // the typed line — same convention used by fish-shell hints.
        Cow::Owned(format!("\x1b[2m{hint}\x1b[0m"))
    }

    fn highlight_char(&self, _line: &str, _pos: usize, kind: CmdKind) -> bool {
        // Re-render on every edit (and the final refresh on submit) so
        // colours track the current line state; moving the cursor
        // changes no colour.
        kind != CmdKind::MoveCursor
    }
}

/// Pre-baked signature snippets for built-in REPL globals. Shown as
/// dim inline hints once the user has finished typing the function
/// name (cursor at end of identifier, no `(` or `.` next). Keeps the
/// REPL self-documenting without forcing a `tab` for every call.
const HINTS: &[(&str, &str)] = &[
    ("load", "(path)"),
    ("compactc", "(source)"),
    ("deploy", "(ir, args?, {witnesses?, initialState?})"),
    ("join", "(ir, addr, {witnesses?})"),
    ("scopedTx", "(async (ctx) => {...}, {scopeName?})"),
    ("tx", "(hash)"),
    ("tx.wait", "(hash, {intervalMs?, timeoutMs?})"),
    ("until", "(predicate, {intervalMs?, timeoutMs?})"),
    ("time.sleep", "(ms)"),
    ("time.now", "()"),
    ("assert", "(cond, msg?)"),
    ("assertEq", "(a, b, msg?)"),
    ("wallet.address", "()"),
    ("wallet.balance", "()"),
    ("wallet.sync", "()"),
    ("wallet.coins", "()"),
    ("wallet.transfer", "(addr, amount, token?)"),
    ("wallet.faucet", "(amount?)"),
    ("wallet.registerDust", "()"),
    ("wallet.sign", "(msg, encoding?)"),
    ("wallet.verify", "(msg, sigHex, vkHex, encoding?)"),
    ("wallet.history", "()"),
    ("network.use", "(name)"),
    ("network.current", "()"),
    ("network.list", "()"),
    ("contracts.list", "()"),
    ("contracts.deployed", "(name)"),
    ("contracts.inspect", "(name)"),
    ("contracts.verify", "(name, address?)"),
    ("prove.k", "(irBytes)"),
    ("prove.fetchParams", "(k)"),
    ("prove.circuitInfo", "(jsonZkir)"),
    ("prove.preimage", "(bytes)"),
    ("prove.tx", "(bytes)"),
    ("prove.check", "(bytes)"),
    ("address.parseUnshielded", "(bech32)"),
    ("address.formatUnshielded", "(hex, network?)"),
    ("address.parseShielded", "(bech32)"),
    ("hex.encode", "(bytes)"),
    ("hex.decode", "(str)"),
    ("bytes.utf8Encode", "(str)"),
    ("bytes.utf8Decode", "(bytes)"),
    ("bytes.sha256", "(input)"),
    ("bytes.blake2b", "(input, outBytes?)"),
    ("bytes.base64Encode", "(input)"),
    ("bytes.base64Decode", "(str)"),
    ("fs.readFileSync", "(path, encoding?)"),
    ("fs.writeFileSync", "(path, data)"),
    ("fs.existsSync", "(path)"),
    ("path.join", "(...segments)"),
    ("path.basename", "(path, suffix?)"),
    ("path.dirname", "(path)"),
    ("path.extname", "(path)"),
    ("path.resolve", "(...segments)"),
    ("fetch", "(url, init?)"),
    ("require", "(specifier)"),
    ("process.exit", "(code?)"),
    ("process.cwd", "()"),
    ("rng.seed", "(n)"),
    ("rng.reset", "()"),
    ("rng.seeded", "()"),
    ("rng.bytes", "(n)"),
];

impl Hinter for ConsoleHelper {
    type Hint = String;

    fn hint(&self, line: &str, pos: usize, _ctx: &rustyline::Context<'_>) -> Option<String> {
        // Only show the hint when the cursor is at end-of-line, so
        // hints don't bleed into mid-line edits, and only when the
        // user hasn't already opened the call (`(`) or kept dotting
        // into a sub-namespace (`.`).
        if pos != line.len() {
            return None;
        }
        if matches!(line.chars().last(), Some('(') | Some('.')) {
            return None;
        }

        // Pick the longest fully-typed signature that matches at
        // end-of-line on a fresh identifier boundary. Walking the
        // whole table is cheap (≤ ~60 entries).
        let mut best: Option<(&str, &str)> = None;
        let bytes = line.as_bytes();
        for (name, sig) in HINTS {
            if !line.ends_with(name) {
                continue;
            }
            let before = line.len() - name.len();
            // Accept either start-of-line, or a non-identifier char
            // immediately preceding the name. Dot is OK because the
            // hint table keys include their full dotted path.
            if before > 0 {
                let prev = bytes[before - 1];
                if is_ident_byte(prev) {
                    continue;
                }
            }
            if best.is_none_or(|(n, _)| name.len() > n.len()) {
                best = Some((name, sig));
            }
        }
        best.map(|(_, sig)| (*sig).to_owned())
    }
}

fn is_ident_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'$'
}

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
            let engine = &self.engine;
            let pairs = keys
                .into_iter()
                .map(|k| {
                    let full = format!("{expr}.{k}");
                    let replacement = if engine.typeof_of(&full) == "function" {
                        format!("{k}(")
                    } else {
                        k.clone()
                    };
                    Pair {
                        display: k,
                        replacement,
                    }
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
        let engine = &self.engine;
        let pairs = all
            .into_iter()
            .map(|k| {
                let replacement = if engine.typeof_of(&k) == "function" {
                    format!("{k}(")
                } else {
                    k.clone()
                };
                Pair {
                    display: k,
                    replacement,
                }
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

    #[test]
    fn render_session_source_separates_entries_with_blank_line() {
        let entries = vec!["let x = 1".to_owned(), "x + 2".to_owned()];
        let out = render_session_source(&entries);
        assert_eq!(out, "let x = 1\n\nx + 2\n\n");
    }

    #[test]
    fn render_session_source_does_not_double_newline_terminated_entry() {
        let entries = vec!["let x = 1\n".to_owned()];
        let out = render_session_source(&entries);
        assert_eq!(out, "let x = 1\n\n");
    }

    #[test]
    fn highlight_emits_ansi_escapes() {
        let engine = Arc::new(Engine::new(ConsoleArgs::default()).unwrap());
        let helper = ConsoleHelper { engine };
        let out = helper.highlight("const x = 1;", 0);
        assert!(out.contains("\x1b["), "expected ANSI escape, got `{out}`");
        assert!(out.ends_with("\x1b[0m"), "expected SGR reset suffix");
    }

    #[test]
    fn highlight_passes_through_empty_line() {
        let engine = Arc::new(Engine::new(ConsoleArgs::default()).unwrap());
        let helper = ConsoleHelper { engine };
        let out = helper.highlight("", 0);
        assert_eq!(out, "");
    }

    #[test]
    fn highlight_hint_dims_text() {
        let engine = Arc::new(Engine::new(ConsoleArgs::default()).unwrap());
        let helper = ConsoleHelper { engine };
        let out = helper.highlight_hint("(path)");
        assert!(out.contains("\x1b[2m") && out.contains("(path)"));
    }

    #[test]
    fn hinter_returns_signature_for_known_root_fn() {
        let engine = Arc::new(Engine::new(ConsoleArgs::default()).unwrap());
        let helper = ConsoleHelper { engine };
        let history = rustyline::history::DefaultHistory::new();
        let ctx = rustyline::Context::new(&history);
        let hint = helper.hint("load", 4, &ctx);
        assert_eq!(hint.as_deref(), Some("(path)"));
    }

    #[test]
    fn hinter_returns_signature_for_dotted_fn() {
        let engine = Arc::new(Engine::new(ConsoleArgs::default()).unwrap());
        let helper = ConsoleHelper { engine };
        let history = rustyline::history::DefaultHistory::new();
        let ctx = rustyline::Context::new(&history);
        let hint = helper.hint("wallet.transfer", 15, &ctx);
        assert_eq!(hint.as_deref(), Some("(addr, amount, token?)"));
    }

    #[test]
    fn hinter_picks_longest_match() {
        // `tx` and `tx.wait` are both registered; for a line that
        // ends with `tx.wait`, the longer match must win.
        let engine = Arc::new(Engine::new(ConsoleArgs::default()).unwrap());
        let helper = ConsoleHelper { engine };
        let history = rustyline::history::DefaultHistory::new();
        let ctx = rustyline::Context::new(&history);
        let hint = helper.hint("await tx.wait", 13, &ctx);
        assert_eq!(hint.as_deref(), Some("(hash, {intervalMs?, timeoutMs?})"));
    }

    #[test]
    fn hinter_silent_when_cursor_mid_line() {
        let engine = Arc::new(Engine::new(ConsoleArgs::default()).unwrap());
        let helper = ConsoleHelper { engine };
        let history = rustyline::history::DefaultHistory::new();
        let ctx = rustyline::Context::new(&history);
        // Cursor is in the middle, not at end-of-line.
        let hint = helper.hint("load and stuff", 4, &ctx);
        assert_eq!(hint, None);
    }

    #[test]
    fn hinter_silent_after_open_paren() {
        let engine = Arc::new(Engine::new(ConsoleArgs::default()).unwrap());
        let helper = ConsoleHelper { engine };
        let history = rustyline::history::DefaultHistory::new();
        let ctx = rustyline::Context::new(&history);
        // Once user has opened the call, the hint adds nothing useful.
        let hint = helper.hint("load(", 5, &ctx);
        assert_eq!(hint, None);
    }

    #[test]
    fn save_session_round_trips() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("session.js");
        let entries = vec!["let x = 1".to_owned(), "let y = x + 1".to_owned()];
        save_session(path.to_str().unwrap(), &entries);
        let body = std::fs::read_to_string(&path).unwrap();
        assert!(body.contains("let x = 1"));
        assert!(body.contains("let y = x + 1"));
    }

    #[test]
    fn exec_file_evaluates_and_returns_ok() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("script.js");
        std::fs::write(&path, "let x = 2; x * 21").unwrap();
        exec_file(ConsoleArgs::default(), &path).unwrap();
    }

    #[test]
    fn exec_file_propagates_runtime_error() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("script.js");
        std::fs::write(&path, "no_such_global_xyz").unwrap();
        let err = exec_file(ConsoleArgs::default(), &path).unwrap_err();
        assert!(format!("{err:#}").contains("no_such_global_xyz"));
    }
}
