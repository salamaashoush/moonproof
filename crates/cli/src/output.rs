//! Unified human and machine (`--output json`) presentation helpers for
//! the `moonproof` CLI.
//!
//! Every command shares one output contract:
//! - Human mode (default) writes styled, aligned tables, key-value lists,
//!   progress bars, and semantic status badges to stdout while respecting
//!   `NO_COLOR`, `CLICOLOR_FORCE`, `--color`, and per-stream TTY detection.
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

/// A failed compile's diagnostics, each file relative to the working
/// directory when it lies under it.
fn compile_diagnostics(failed: &moonproof_compactc_runner::CompileFailed) -> serde_json::Value {
    let cwd = std::env::current_dir().ok();
    let diagnostics: Vec<_> = failed
        .diagnostics
        .iter()
        .map(|d| {
            let mut d = d.clone();
            if let (Some(file), Some(cwd)) = (d.file.as_deref(), cwd.as_deref()) {
                if let Ok(rel) = std::path::Path::new(file).strip_prefix(cwd) {
                    d.file = Some(rel.display().to_string());
                }
            }
            d
        })
        .collect();
    serde_json::to_value(diagnostics).unwrap_or_default()
}

/// Render a fatal CLI error to stderr, as structured JSON in machine mode
/// or a styled cause chain in human mode.
pub fn print_error(err: &anyhow::Error) {
    if is_json(false) {
        let causes: Vec<String> = err.chain().skip(1).map(ToString::to_string).collect();
        let mut envelope = serde_json::json!({
            "ok": false,
            "error": {
                "message": err.to_string(),
                "causes": causes,
            }
        });
        if let Some(failed) = err
            .chain()
            .find_map(|e| e.downcast_ref::<moonproof_compactc_runner::CompileFailed>())
        {
            envelope["error"]["diagnostics"] = compile_diagnostics(failed);
        }
        eprintln!(
            "{}",
            serde_json::to_string_pretty(&envelope)
                .unwrap_or_else(|_| format!(r#"{{"ok":false,"error":{{"message":{err:?}}}}}"#))
        );
        return;
    }

    let color = stderr_color();
    let icon = paint("✗", "1;31", color);
    let label = paint("error:", "1;31", color);
    let msg = err.to_string();
    let mut lines = msg.lines();
    if let Some(first) = lines.next() {
        eprintln!("{icon} {label} {first}");
        for cont in lines {
            eprintln!("         {cont}");
        }
    } else {
        eprintln!("{icon} {label}");
    }
    let branch = paint("╰─", "2;31", color);
    let caused = paint("caused by:", "2", color);
    for cause in err.chain().skip(1) {
        let cmsg = cause.to_string();
        let mut clines = cmsg.lines();
        if let Some(first) = clines.next() {
            eprintln!("  {branch} {caused} {first}");
            for cont in clines {
                eprintln!("     {cont}");
            }
        }
    }
}

fn paint(text: &str, code: &str, enabled: bool) -> String {
    if enabled {
        format!("\x1b[{code}m{text}\x1b[0m")
    } else {
        text.to_owned()
    }
}

/// Inline styling helpers for stdout (automatically no-op when stdout color is disabled).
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
    pub fn underline(s: &str) -> String {
        paint(s, "4", stdout_color())
    }

    #[must_use]
    pub fn green(s: &str) -> String {
        paint(s, "32", stdout_color())
    }

    #[must_use]
    pub fn bold_green(s: &str) -> String {
        paint(s, "1;32", stdout_color())
    }

    #[must_use]
    pub fn yellow(s: &str) -> String {
        paint(s, "33", stdout_color())
    }

    #[must_use]
    pub fn bold_yellow(s: &str) -> String {
        paint(s, "1;33", stdout_color())
    }

    #[must_use]
    pub fn red(s: &str) -> String {
        paint(s, "31", stdout_color())
    }

    #[must_use]
    pub fn bold_red(s: &str) -> String {
        paint(s, "1;31", stdout_color())
    }

    #[must_use]
    pub fn cyan(s: &str) -> String {
        paint(s, "36", stdout_color())
    }

    #[must_use]
    pub fn bold_cyan(s: &str) -> String {
        paint(s, "1;36", stdout_color())
    }

    #[must_use]
    pub fn blue(s: &str) -> String {
        paint(s, "34", stdout_color())
    }

    #[must_use]
    pub fn magenta(s: &str) -> String {
        paint(s, "35", stdout_color())
    }

    #[must_use]
    pub fn bold_magenta(s: &str) -> String {
        paint(s, "1;35", stdout_color())
    }

    /// Moonproof signature Midnight accent (bold bright cyan).
    #[must_use]
    pub fn accent(s: &str) -> String {
        paint(s, "1;96", stdout_color())
    }

    /// Moonproof brand mark highlight (bold bright magenta).
    #[must_use]
    pub fn brand(s: &str) -> String {
        paint(s, "1;95", stdout_color())
    }

    /// CLI command snippet highlight.
    #[must_use]
    pub fn cmd(s: &str) -> String {
        paint(s, "1;36", stdout_color())
    }

    /// File path highlight.
    #[must_use]
    pub fn path(s: &str) -> String {
        paint(s, "36", stdout_color())
    }

    /// Hex hash / address highlight.
    #[must_use]
    pub fn hash(s: &str) -> String {
        paint(s, "35", stdout_color())
    }

    /// Token / DUST / NIGHT amount highlight.
    #[must_use]
    pub fn amount(s: &str) -> String {
        paint(s, "1;32", stdout_color())
    }

    /// Semantic uppercase tag (`PASS`, `OK`, `YES`).
    #[must_use]
    pub fn tag_ok(s: &str) -> String {
        paint(s, "1;32", stdout_color())
    }

    /// Semantic warning tag (`WARN`, `PENDING`).
    #[must_use]
    pub fn tag_warn(s: &str) -> String {
        paint(s, "1;33", stdout_color())
    }

    /// Semantic failure tag (`FAIL`, `EXCEEDED`).
    #[must_use]
    pub fn tag_fail(s: &str) -> String {
        paint(s, "1;31", stdout_color())
    }

    /// Semantic dry-run / informational tag (`DRY-RUN`, `INFO`).
    #[must_use]
    pub fn tag_info(s: &str) -> String {
        paint(s, "1;36", stdout_color())
    }

    /// Color a unified diff line (`+` green, `-` red, `@@` cyan, `---`/`+++` bold).
    #[must_use]
    pub fn diff_line(line: &str) -> String {
        if line.starts_with("+++") || line.starts_with("---") {
            bold(line)
        } else if line.starts_with("@@") {
            cyan(line)
        } else if line.starts_with('+') {
            green(line)
        } else if line.starts_with('-') {
            red(line)
        } else {
            line.to_owned()
        }
    }
}

/// Inline styling helpers for stderr (checks `stderr_color()` rather than stdout).
pub mod err_style {
    use super::{paint, stderr_color};

    #[must_use]
    pub fn bold(s: &str) -> String {
        paint(s, "1", stderr_color())
    }

    #[must_use]
    pub fn dim(s: &str) -> String {
        paint(s, "2", stderr_color())
    }

    #[must_use]
    pub fn green(s: &str) -> String {
        paint(s, "32", stderr_color())
    }

    #[must_use]
    pub fn bold_green(s: &str) -> String {
        paint(s, "1;32", stderr_color())
    }

    #[must_use]
    pub fn yellow(s: &str) -> String {
        paint(s, "33", stderr_color())
    }

    #[must_use]
    pub fn bold_yellow(s: &str) -> String {
        paint(s, "1;33", stderr_color())
    }

    #[must_use]
    pub fn red(s: &str) -> String {
        paint(s, "31", stderr_color())
    }

    #[must_use]
    pub fn bold_red(s: &str) -> String {
        paint(s, "1;31", stderr_color())
    }

    #[must_use]
    pub fn cyan(s: &str) -> String {
        paint(s, "36", stderr_color())
    }

    #[must_use]
    pub fn bold_cyan(s: &str) -> String {
        paint(s, "1;36", stderr_color())
    }

    #[must_use]
    pub fn magenta(s: &str) -> String {
        paint(s, "35", stderr_color())
    }

    #[must_use]
    pub fn blue(s: &str) -> String {
        paint(s, "34", stderr_color())
    }

    #[must_use]
    pub fn cmd(s: &str) -> String {
        paint(s, "1;36", stderr_color())
    }

    #[must_use]
    pub fn path(s: &str) -> String {
        paint(s, "36", stderr_color())
    }

    #[must_use]
    pub fn hash(s: &str) -> String {
        paint(s, "35", stderr_color())
    }
}

/// Consistent semantic status badges across all subcommands.
pub mod badge {
    use super::{err_style, style};

    #[must_use]
    pub fn ok() -> String {
        style::bold_green("✓")
    }

    #[must_use]
    pub fn warn() -> String {
        style::bold_yellow("!")
    }

    #[must_use]
    pub fn fail() -> String {
        style::bold_red("✗")
    }

    #[must_use]
    pub fn info() -> String {
        style::bold_cyan("•")
    }

    #[must_use]
    pub fn arrow() -> String {
        style::cyan("→")
    }

    #[must_use]
    pub fn skip() -> String {
        style::dim("○")
    }

    #[must_use]
    pub fn err_ok() -> String {
        err_style::bold_green("✓")
    }

    #[must_use]
    pub fn err_warn() -> String {
        err_style::bold_yellow("!")
    }

    #[must_use]
    pub fn err_fail() -> String {
        err_style::bold_red("✗")
    }

    #[must_use]
    pub fn err_info() -> String {
        err_style::bold_cyan("•")
    }

    #[must_use]
    pub fn err_arrow() -> String {
        err_style::cyan("→")
    }
}

/// Print a Midnight-branded header banner (`◆ Title` + optional dim subtitle).
pub fn banner(title: &str, subtitle: Option<&str>) {
    let mark = style::brand("◆");
    if let Some(sub) = subtitle {
        println!("{mark} {}  {}", style::bold(title), style::dim(sub));
    } else {
        println!("{mark} {}", style::bold(title));
    }
}

/// Print a bold accent section heading in human mode.
pub fn section(title: &str) {
    println!("{}", style::accent(title));
}

/// Print a subtle horizontal divider rule.
pub fn rule() {
    println!("{}", style::dim("────────────────────────────────────────"));
}

/// Print a numbered workflow step (`[1/3] ...`). Writes to stderr when
/// JSON mode is active so stdout stays pure JSON.
pub fn step(current: usize, total: usize, label: &str) {
    if is_json(false) {
        eprintln!(
            "{} {}",
            err_style::cyan(&format!("[{current}/{total}]")),
            err_style::dim(label)
        );
    } else {
        let prefix = style::bold_cyan(&format!("[{current}/{total}]"));
        println!("{prefix} {}", style::bold(label));
    }
}

/// Print a dimmed skipped workflow step (`[2/3] ... (skipped)`).
pub fn step_skipped(current: usize, total: usize, label: &str) {
    if is_json(false) {
        eprintln!(
            "{}",
            err_style::dim(&format!("[{current}/{total}] {label}"))
        );
    } else {
        let prefix = style::dim(&format!("[{current}/{total}]"));
        println!("{prefix} {}", style::dim(label));
    }
}

/// Print a green success line (`✓ ...`) to stdout.
pub fn success(msg: &str) {
    println!("{} {msg}", badge::ok());
}

/// Print a cyan informational line (`• ...`) to stdout.
pub fn info(msg: &str) {
    println!("{} {msg}", badge::info());
}

/// Print a dimmed note line (`• note: ...`) to stdout.
pub fn note(msg: &str) {
    println!("{} {} {msg}", badge::info(), style::dim("note:"));
}

/// Print a bold-red failure line (`✗ ...`) to stderr.
pub fn fail(msg: &str) {
    eprintln!("{} {msg}", badge::err_fail());
}

/// Print a yellow warning line (`! ...`) to stderr.
pub fn warn(msg: &str) {
    eprintln!("{} {msg}", badge::err_warn());
}

/// Print a cyan informational status line (`• ...`) to stderr.
pub fn einfo(msg: &str) {
    eprintln!("{} {msg}", badge::err_info());
}

/// Print a green success status line (`✓ ...`) to stderr.
pub fn esuccess(msg: &str) {
    eprintln!("{} {msg}", badge::err_ok());
}

/// Print a dimmed progress/diagnostic line to stderr (respects `stderr_color()`).
pub fn edim(msg: &str) {
    eprintln!("{}", err_style::dim(msg));
}

/// Print a dimmed hint line (`  ↳ ...`) to stdout.
pub fn hint(msg: &str) {
    println!("  {} {}", style::dim("↳"), style::dim(msg));
}

/// Print a clean "Next steps" command checklist.
pub fn next_steps(items: &[(&str, &str)]) {
    if items.is_empty() {
        return;
    }
    println!();
    section("Next steps");
    let cmd_w = items.iter().map(|(c, _)| visible_len(c)).max().unwrap_or(0);
    for (cmd, desc) in items {
        let styled_cmd = style::cmd(&pad_right(cmd, cmd_w));
        if desc.is_empty() {
            println!("  {} {styled_cmd}", badge::arrow());
        } else {
            println!("  {} {styled_cmd}  {}", badge::arrow(), style::dim(desc));
        }
    }
}

/// Render a color-coded Unicode utilization/progress bar (`███████░░░`).
///
/// Colors: green `< 75%`, yellow `75%..90%`, red `>= 90%`.
#[must_use]
pub fn progress_bar(pct: f64, width: usize) -> String {
    let clamped = pct.clamp(0.0, 100.0);
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_precision_loss
    )]
    let filled = ((clamped / 100.0) * width as f64).round() as usize;
    let filled = filled.min(width);
    let empty = width.saturating_sub(filled);
    let bar_filled = "█".repeat(filled);
    let bar_empty = "░".repeat(empty);
    let colored_filled = if pct >= 90.0 {
        style::red(&bar_filled)
    } else if pct >= 75.0 {
        style::yellow(&bar_filled)
    } else {
        style::green(&bar_filled)
    };
    format!("{colored_filled}{}", style::dim(&bar_empty))
}

/// Render a color-coded coverage bar (high = green >=80%, medium = yellow >=50%, low = red <50%).
#[must_use]
pub fn coverage_bar(pct: f64, width: usize) -> String {
    let clamped = pct.clamp(0.0, 100.0);
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_precision_loss
    )]
    let filled = ((clamped / 100.0) * width as f64).round() as usize;
    let filled = filled.min(width);
    let empty = width.saturating_sub(filled);
    let bar_filled = "█".repeat(filled);
    let bar_empty = "░".repeat(empty);
    let colored_filled = if pct >= 80.0 {
        style::green(&bar_filled)
    } else if pct >= 50.0 {
        style::yellow(&bar_filled)
    } else {
        style::red(&bar_filled)
    };
    format!("{colored_filled}{}", style::dim(&bar_empty))
}

/// Colorize a human audit report produced by `moonproof_contracts::audit::format_human`
/// so severity tags (`[HIGH]`, `[MEDIUM]`, `[LOW]`, `[PASS]`), contract headers,
/// and `fix:` hints render cleanly in color without altering plain-text output when
/// `--color never` or `NO_COLOR` is active.
#[must_use]
pub fn colorize_audit_human(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len() + 256);
    for line in raw.lines() {
        let styled = if let Some(rest) = line.strip_prefix("Audit: ") {
            format!("{} {}", style::accent("Audit:"), style::bold(rest))
        } else if line.contains("[PASS]") {
            line.replace("[PASS]", &style::bold_green("✓ PASS"))
        } else if line.contains("[HIGH  ]") {
            line.replace("[HIGH  ]", &style::bold_red("✗ HIGH  "))
        } else if line.contains("[HIGH]") {
            line.replace("[HIGH]", &style::bold_red("✗ HIGH"))
        } else if line.contains("[MEDIUM]") {
            line.replace("[MEDIUM]", &style::bold_yellow("! MEDIUM"))
        } else if line.contains("[LOW   ]") {
            line.replace("[LOW   ]", &style::bold_cyan("• LOW   "))
        } else if line.contains("[LOW]") {
            line.replace("[LOW]", &style::bold_cyan("• LOW"))
        } else if let Some(rest) = line.trim_start().strip_prefix("fix:") {
            let lead = &line[..line.len() - line.trim_start().len()];
            format!(
                "{lead}{} {}",
                style::cyan("↳ fix:"),
                style::dim(rest.trim())
            )
        } else if line.starts_with("Summary:") {
            if line.contains("0 finding") || line.contains("0 high") && line.contains("0 medium") {
                style::bold_green(line)
            } else {
                style::bold_yellow(line)
            }
        } else {
            line.to_owned()
        };
        out.push_str(&styled);
        out.push('\n');
    }
    out
}

/// Colorize a human coverage report produced by `moonproof_testkit::coverage`.
#[must_use]
pub fn colorize_coverage_summary(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len() + 256);
    for line in raw.lines() {
        let trimmed = line.trim_start();
        let lead = &line[..line.len() - trimmed.len()];
        let styled = if trimmed.starts_with("Circuit coverage") || trimmed.starts_with("Contract:")
        {
            format!("{lead}{}", style::accent(trimmed))
        } else if let Some(rest) = trimmed.strip_prefix("+ ") {
            format!("{lead}{} {rest}", badge::ok())
        } else if let Some(rest) = trimmed.strip_prefix("- ") {
            format!("{lead}{} {}", badge::fail(), style::red(rest))
        } else if trimmed.starts_with("Total:") || trimmed.starts_with("Overall:") {
            format!("{lead}{}", style::bold(trimmed))
        } else {
            line.to_owned()
        };
        out.push_str(&styled);
        out.push('\n');
    }
    out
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

fn pad_left(s: &str, width: usize) -> String {
    let vis = visible_len(s);
    if vis >= width {
        s.to_owned()
    } else {
        format!("{}{s}", " ".repeat(width - vis))
    }
}

/// Clean borderless column-aligned table (modern CLI style: uppercase dim
/// headers, optional right-aligned numeric columns, 2-space column gutters).
#[derive(Debug, Default)]
pub struct Table {
    headers: Vec<String>,
    rows: Vec<Vec<String>>,
    right_aligned: Vec<usize>,
    indent: usize,
    rule: bool,
}

impl Table {
    #[must_use]
    pub fn new(headers: &[&str]) -> Self {
        Self {
            headers: headers.iter().map(|h| h.to_ascii_uppercase()).collect(),
            rows: Vec::new(),
            right_aligned: Vec::new(),
            indent: 0,
            rule: false,
        }
    }

    #[must_use]
    pub fn indent(mut self, spaces: usize) -> Self {
        self.indent = spaces;
        self
    }

    /// Right-align the given zero-based column indices (ideal for numeric / byte / percentage columns).
    #[must_use]
    pub fn align_right(mut self, cols: &[usize]) -> Self {
        self.right_aligned = cols.to_vec();
        self
    }

    /// Draw a subtle dimmed underline rule under the header row.
    #[must_use]
    pub fn with_rule(mut self) -> Self {
        self.rule = true;
        self
    }

    pub fn row(&mut self, cells: impl IntoIterator<Item = impl Into<String>>) {
        self.rows.push(cells.into_iter().map(Into::into).collect());
    }

    fn format_cell(&self, col: usize, text: &str, width: usize, is_last: bool) -> String {
        if self.right_aligned.contains(&col) {
            pad_left(text, width)
        } else if is_last {
            text.to_owned()
        } else {
            pad_right(text, width)
        }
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
                let is_last = i + 1 >= cols;
                let cell = self.format_cell(i, &styled, widths[i], is_last);
                if is_last {
                    out.push_str(&cell);
                } else {
                    let _ = write!(out, "{cell}  ");
                }
            }
            out.push('\n');
            if self.rule {
                out.push_str(&pad);
                for (i, &w) in widths.iter().enumerate() {
                    let seg = style::dim(&"─".repeat(w.max(1)));
                    if i + 1 < cols {
                        let _ = write!(out, "{seg}  ");
                    } else {
                        out.push_str(&seg);
                    }
                }
                out.push('\n');
            }
        }
        for row in &self.rows {
            out.push_str(&pad);
            for (i, cell) in row.iter().enumerate() {
                let is_last = i + 1 >= row.len();
                let formatted = self.format_cell(i, cell, widths[i], is_last);
                if is_last {
                    out.push_str(&formatted);
                } else {
                    let _ = write!(out, "{formatted}  ");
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
    fn table_right_aligns_numeric_columns_and_renders_rule() {
        let mut t = Table::new(&["circuit", "k", "rows"])
            .align_right(&[1, 2])
            .with_rule();
        t.row(["inc", "8", "120"]);
        t.row(["attestAgeGte", "14", "16,356"]);
        let rendered = t.render();
        let lines: Vec<&str> = rendered.lines().collect();
        assert_eq!(lines.len(), 4);
        assert!(lines[1].contains("────"));
        assert!(lines[2].ends_with(" 8     120"));
        assert!(lines[3].ends_with("14  16,356"));
    }

    #[test]
    fn progress_bar_clamps_and_matches_width() {
        assert_eq!(visible_len(&progress_bar(0.0, 10)), 10);
        assert_eq!(visible_len(&progress_bar(50.0, 10)), 10);
        assert_eq!(visible_len(&progress_bar(150.0, 10)), 10);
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
