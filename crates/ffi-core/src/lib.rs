//! Shared helpers for Moonproof FFI binding crates.
//!
//! Every binding (`NAPI-RS`, `UniFFI`, future hand-written bridges) needs the same
//! handful of cross-cutting primitives: a Tokio runtime, a uniform error shape,
//! and conversion glue between Rust types and the host. Putting them in one
//! place keeps the bindings honest about being *thin* — RFC 0001 §"Two layers".

use std::sync::OnceLock;
use tokio::runtime::Runtime;

static RUNTIME: OnceLock<Runtime> = OnceLock::new();

/// Process-wide multi-threaded Tokio runtime, lazy-initialized on first call.
///
/// Bindings call this instead of building their own runtime so that, in the
/// rare cross-binding scenario (e.g. a Python process embedding a Node addon),
/// async work shares one thread pool instead of multiplying it.
pub fn runtime() -> &'static Runtime {
    RUNTIME.get_or_init(|| {
        Runtime::new().expect("failed to initialize moonproof FFI Tokio runtime")
    })
}
