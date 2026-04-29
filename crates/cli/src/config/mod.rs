//! Layered configuration. Same TOML schema across every layer:
//!
//! 1. CLI flag (handled per-command, not here)
//! 2. `MOONPROOF_*` env var (handled per-command, not here)
//! 3. Project `moonproof.toml` (PWD walk to repo root)
//! 4. User `$XDG_CONFIG_HOME/moonproof/config.toml`
//! 5. Built-in defaults
//!
//! [`resolver`] walks the layers and returns a fully-merged
//! [`Config`]. [`paths`] resolves the file paths for each scope.
//! [`edit`] performs format-preserving in-place writes for
//! `moonproof config set` / `unset`.

pub mod edit;
pub mod paths;
pub mod resolver;
pub mod schema;

pub use resolver::LayerSource;
