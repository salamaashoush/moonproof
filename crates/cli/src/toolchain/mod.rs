//! compactc toolchain installs.  Downloads the runtime-ir-emitting
//! `salamaashoush/compact` fork release, extracts it under
//! `~/.compact/versions/<version>/<triple>/`, and tracks the active
//! version via `~/.compact/active-version`.

pub mod install;
pub mod paths;
