//! Tracing subscriber setup. Applied once at startup before any other
//! work — every command path emits via `tracing`, never `println!`
//! for diagnostics.
//!
//! Verbosity precedence (highest first):
//!   1. `MOONPROOF_LOG` env var (full directive syntax)
//!   2. `RUST_LOG`        env var (standard fallback)
//!   3. `--verbose` / `--quiet` flags (numeric level)
//!   4. Default: `info` for moonproof crates, `warn` elsewhere; one level
//!      quieter for `run`, `console` and `test`, which host the user's
//!      program

use tracing_subscriber::{fmt, prelude::*, EnvFilter};

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, clap::ValueEnum)]
pub enum LogFormat {
    #[default]
    Human,
    Json,
}

pub fn init(verbose: u8, quiet: u8, format: LogFormat) {
    let env_directive = std::env::var("MOONPROOF_LOG")
        .or_else(|_| std::env::var("RUST_LOG"))
        .ok();

    let filter = if let Some(d) = env_directive {
        EnvFilter::try_new(d).unwrap_or_else(|_| EnvFilter::new(default_directive(verbose, quiet)))
    } else {
        EnvFilter::new(default_directive(verbose, quiet))
    };

    let registry = tracing_subscriber::registry().with(filter);
    match format {
        LogFormat::Human => {
            let layer = fmt::layer()
                .with_target(false)
                .with_ansi(crate::output::stderr_color())
                .with_writer(std::io::stderr);
            registry.with(layer).init();
        }
        LogFormat::Json => {
            let layer = fmt::layer().json().with_writer(std::io::stderr);
            registry.with(layer).init();
        }
    }
}

fn default_directive(verbose: u8, quiet: u8) -> String {
    let level = match (i32::from(verbose) - i32::from(quiet)).clamp(-2, 2) {
        -2 => "error",
        -1 => "warn",
        0 => "info",
        1 => "debug",
        _ => "trace",
    };
    format!("moonproof_cli={level},moonproof={level},warn")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_directive_scales_with_verbosity() {
        assert!(default_directive(0, 0).contains("info"));
        assert!(default_directive(1, 0).contains("debug"));
        assert!(default_directive(2, 0).contains("trace"));
        assert!(default_directive(0, 1).contains("warn"));
        assert!(default_directive(0, 2).contains("error"));
    }

    #[test]
    fn verbosity_saturates_at_extremes() {
        assert!(default_directive(99, 0).contains("trace"));
        assert!(default_directive(0, 99).contains("error"));
    }
}
