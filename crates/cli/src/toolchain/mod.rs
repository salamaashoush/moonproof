//! compactc toolchain pinning + verification. Reads
//! `tools/upstream-pins.toml`, downloads the requested version,
//! verifies sha256 + minisign signature, drops the binary into
//! `~/.compact/versions/<version>/`, and tracks the active version
//! via `~/.compact/active-version`.

pub mod install;
pub mod paths;
pub mod pins;
pub mod verify;
