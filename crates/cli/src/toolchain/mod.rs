//! compactc toolchain installs. Downloads an official compactc release,
//! extracts it under `~/.compact/versions/<version>/<triple>/`, and
//! tracks the active version via `~/.compact/active-version`.

pub mod install;
pub mod paths;
