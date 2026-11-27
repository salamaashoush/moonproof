//! Unified human and machine (`--output json`) presentation helpers for
//! the `moonproof` CLI.
//!
//! Every command shares one output contract:
//! - Human mode (default) writes styled, aligned tables, key-value lists,
//!   and semantic status badges to stdout while respecting `NO_COLOR`,
//!   `CLICOLOR_FORCE`, `--color`, and terminal detection.
//! - Machine mode (`--output json`, `MOONPROOF_OUTPUT=json`, or a
//!   subcommand's `--json` / `--format json`) writes valid JSON to stdout
//!   and keeps diagnostics / progress strictly on stderr.

use std::fmt::Write as _;
use std::io::IsTerminal;
use std::sync::OnceLock;

use anyhow::Result;
use clap::ValueEnum;
use serde::Serialize;

/// Global output rendering mode.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, ValueEnum)]
#[value(rename_all = "lowercase")]
pub enum OutputMode {
    /// Styled human-readable output (tables, status badges, hints).
    #[default]
    Human,
    /// Machine-readable JSON on stdout; diagnostics strictly on stderr.
    Json,
}

/// Terminal color policy.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, ValueEnum)]
#[value(rename_all = "lowercase")]
pub enum ColorChoice {
    /// Enable color when stdout/stderr is a TTY and `NO_COLOR` is unset.
    #[default]
    Auto,
    /// Always emit ANSI color escapes.
    Always,
    /// Never emit ANSI color escapes.
    Never,
}

#[derive(Copy, Clone, Debug)]
struct Config {
    mode: OutputMode,
    stdout_color: bool,
    stderr_color: bool,
}

static CONFIG: OnceLock<Config> = OnceLock::new();

/// Initialize the process-wide output configuration once at startup.
pub fn init(mode: OutputMode, color: ColorChoice) {
    let stdout_color = resolve_color(color, std::io::stdout().is_terminal());
    let stderr_color = resolve_color(color, std::io::stderr().is_terminal());
    let _ = CONFIG.set(Config {
        mode,
        stdout_color,
        stderr_color,
    });
}

fn resolve_color(choice: ColorChoice, is_tty: bool) -> bool {
    match choice {
        ColorChoice::Always => true,
        ColorChoice::Never => false,
        ColorChoice::Auto => {
            if std::env::var_os("NO_COLOR").is_some() {
                return false;
            }
            if std::env::var("CLICOLOR_FORCE").is_ok_and(|v| !v.is_empty() && v != "0") {
                return true;
            }
            is_tty
        }
    }
}

fn cfg() -> Config {
    CONFIG.get().copied().unwrap_or(Config {
        mode: OutputMode::Human,
        stdout_color: false,
        stderr_color: false,
    })
}

/// Active global output mode (`Human` unless `--output json` or
/// `MOONPROOF_OUTPUT=json` was set).
#[must_use]
pub fn mode() -> OutputMode {
    cfg().mode
}

/// True when either the global output mode is `Json` or the caller's
/// subcommand-local `--json` / `--format json` flag is set.
#[must_use]
pub fn is_json(local_flag: bool) -> bool {
    local_flag || matches!(mode(), OutputMode::Json)
}

#[must_use]
pub fn stdout_color() -> bool {
    cfg().stdout_color
}

#[must_use]
pub fn stderr_color() -> bool {
    cfg().stderr_color
}

/// Serialize `value` as pretty JSON to stdout.
pub fn print_json<T: Serialize + ?Sized>(value: &T) -> Result<()> {
    println!("{}", serde_json::to_string_pretty(value)?);
    Ok(())
}

/// Render a fatal CLI error to stderr, as structured JSON in machine mode
/// or a styled cause chain in human mode.
pub fn print_error(err: &anyhow::Error) {
    if is_json(false) {
        let causes: Vec<String> = err.chain().skip(1).map(ToString::to_string).collect();
        let envelope = serde_json::json!({
            "ok": false,
            "error": {
                "message": err.to_string(),
                "causes": causes,
            }
        });
        eprintln!(
            "{}",
            serde_json::to_string_pretty(&envelope)
                .unwrap_or_else(|_| format!(r#"{{"ok":false,"error":{{"message":{err:?}}}}}"#))
        );
        return;
    }

    let color = stderr_color();
    let label = paint("error:", "1;31", color);
    eprintln!("{label} {err}");
    let caused = paint("caused by:", "2", color);
    for cause in err.chain().skip(1) {
        eprintln!("       {caused} {cause}");
    }
}

fn paint(text: &str, code: &str, enabled: bool) -> String {
    if enabled {
        format!("\x1b[{code}m{text}\x1b[0m")
    } else {
        text.to_owned()
    }
}

/// Inline styling helpers (automatically no-op when stdout color is disabled).
pub mod style {
    use super::{paint, stdout_color};

    #[must_use]
    pub fn bold(s: &str) -> String {
        paint(s, "1", stdout_color())
    }

    #[must_use]
    pub fn dim(s: &str) -> String {
        paint(s, "2", stdout_color())
    }

    #[must_use]
    pub fn green(s: &str) -> String {
        paint(s, "32", stdout_color())
    }

    #[must_use]
    pub fn yellow(s: &str) -> String {
        paint(s, "33", stdout_color())
    }

    #[must_use]
    pub fn red(s: &str) -> String {
        paint(s, "31", stdout_color())
    }

    #[must_use]
    pub fn cyan(s: &str) -> String {
        paint(s, "36", stdout_color())
    }
}

/// Consistent semantic status badges across all subcommands.
pub mod badge {
    use super::style;

    #[must_use]
    pub fn ok() -> String {
        style::green("✓")
    }

    #[must_use]
    pub fn warn() -> String {
        style::yellow("!")
    }

    #[must_use]
    pub fn fail() -> String {
        style::red("✗")
    }

    #[must_use]
    pub fn info() -> String {
        style::cyan("•")
    }
}

/// Print a bold section heading in human mode.
pub fn section(title: &str) {
    println!("{}", style::bold(title));
}

/// Print a numbered workflow step (`step 1/3: ...`). Writes to stderr when
/// JSON mode is active so stdout stays pure JSON.
pub fn step(current: usize, total: usize, label: &str) {
    if is_json(false) {
        eprintln!("step {current}/{total}: {label}");
    } else {
        let prefix = style::cyan(&format!("[{current}/{total}]"));
        println!("{prefix} {}", style::bold(label));
    }
}

/// Print a green success line (`✓ ...`).
pub fn success(msg: &str) {
    println!("{} {msg}", badge::ok());
}

/// Print a yellow warning line (`! ...`) to stderr.
pub fn warn(msg: &str) {
    let prefix = paint("!", "33", stderr_color());
    eprintln!("{prefix} {msg}");
}

/// Print a dimmed hint line.
pub fn hint(msg: &str) {
    println!("  {}", style::dim(msg));
}

/// Measure visible display width, ignoring ANSI SGR escape sequences.
#[must_use]
pub fn visible_len(s: &str) -> usize {
    let mut len = 0usize;
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\x1b' && chars.peek() == Some(&'[') {
            chars.next();
            for esc in chars.by_ref() {
                if esc.is_ascii_alphabetic() {
                    break;
                }
            }
        } else {
            len += 1;
        }
    }
    len
}

fn pad_right(s: &str, width: usize) -> String {
    let vis = visible_len(s);
    if vis >= width {
        s.to_owned()
    } else {
        format!("{s}{}", " ".repeat(width - vis))
    }
}

/// Clean borderless column-aligned table (modern CLI style: uppercase dim
/// headers, 2-space column gutters, no heavy box-drawing noise).
#[derive(Debug, Default)]
pub struct Table {
    headers: Vec<String>,
    rows: Vec<Vec<String>>,
    indent: usize,
}

impl Table {
    #[must_use]
    pub fn new(headers: &[&str]) -> Self {
        Self {
            headers: headers.iter().map(|h| h.to_ascii_uppercase()).collect(),
            rows: Vec::new(),
            indent: 0,
        }
    }

    #[must_use]
    pub fn indent(mut self, spaces: usize) -> Self {
        self.indent = spaces;
        self
    }

    pub fn row(&mut self, cells: impl IntoIterator<Item = impl Into<String>>) {
        self.rows.push(cells.into_iter().map(Into::into).collect());
    }

    #[must_use]
    pub fn render(&self) -> String {
        let cols = self
            .headers
            .len()
            .max(self.rows.iter().map(Vec::len).max().unwrap_or(0));
        if cols == 0 {
            return String::new();
        }
        let mut widths = vec![0usize; cols];
        for (i, h) in self.headers.iter().enumerate() {
            widths[i] = widths[i].max(visible_len(h));
        }
        for row in &self.rows {
            for (i, cell) in row.iter().enumerate() {
                widths[i] = widths[i].max(visible_len(cell));
            }
        }

        let pad = " ".repeat(self.indent);
        let mut out = String::new();
        if !self.headers.is_empty() {
            out.push_str(&pad);
            for (i, h) in self.headers.iter().enumerate() {
                let styled = style::dim(h);
                if i + 1 < cols {
                    let _ = write!(out, "{}  ", pad_right(&styled, widths[i]));
                } else {
                    out.push_str(&styled);
                }
            }
            out.push('\n');
        }
        for row in &self.rows {
            out.push_str(&pad);
            for (i, cell) in row.iter().enumerate() {
                if i + 1 < row.len() {
                    let _ = write!(out, "{}  ", pad_right(cell, widths[i]));
                } else {
                    out.push_str(cell);
                }
            }
            out.push('\n');
        }
        out
    }

    pub fn print(&self) {
        print!("{}", self.render());
    }
}

/// Aligned key-value list (`  label   value`).
#[derive(Debug, Default)]
pub struct Kv {
    entries: Vec<(String, String)>,
    indent: usize,
}

impl Kv {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    #[must_use]
    pub fn indent(mut self, spaces: usize) -> Self {
        self.indent = spaces;
        self
    }

    pub fn row(&mut self, key: impl Into<String>, value: impl Into<String>) {
        self.entries.push((key.into(), value.into()));
    }

    #[must_use]
    pub fn render(&self) -> String {
        let key_w = self
            .entries
            .iter()
            .map(|(k, _)| visible_len(k))
            .max()
            .unwrap_or(0);
        let pad = " ".repeat(self.indent);
        let mut out = String::new();
        for (k, v) in &self.entries {
            let styled_k = style::dim(&pad_right(k, key_w));
            let _ = writeln!(out, "{pad}{styled_k}  {v}");
        }
        out
    }

    pub fn print(&self) {
        print!("{}", self.render());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn visible_len_ignores_ansi_sequences() {
        assert_eq!(visible_len("\x1b[1;32mrunning\x1b[0m"), 7);
        assert_eq!(visible_len("plain"), 5);
    }

    #[test]
    fn table_aligns_columns_without_ansi_distortion() {
        let mut t = Table::new(&["name", "status"]);
        t.row(["node", "\x1b[32mrunning\x1b[0m"]);
        t.row(["proof-server", "absent"]);
        let rendered = t.render();
        let lines: Vec<&str> = rendered.lines().collect();
        assert_eq!(lines.len(), 3);
        assert!(lines[0].contains("NAME") && lines[0].contains("STATUS"));
        assert!(lines[1].starts_with("node          "));
        assert!(lines[2].starts_with("proof-server  absent"));
    }

    #[test]
    fn kv_aligns_keys() {
        let mut kv = Kv::new().indent(2);
        kv.row("version", "0.1.0");
        kv.row("git-sha", "abc123");
        let rendered = kv.render();
        assert!(rendered.contains("  version  0.1.0\n"));
        assert!(rendered.contains("  git-sha  abc123\n"));
    }
}
