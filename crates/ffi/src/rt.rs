//! Single shared Tokio runtime for synchronous FFI entry points.
//!
//! Sharing one runtime across `ir_executable` and `testkit` avoids spawning
//! duplicate worker pools when host languages invoke blocking/sync methods.

use std::future::Future;
use std::sync::OnceLock;

/// Process-wide multi-threaded Tokio runtime shared by sync FFI bridges.
pub(crate) fn runtime() -> &'static tokio::runtime::Runtime {
    static RT: OnceLock<tokio::runtime::Runtime> = OnceLock::new();
    RT.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .expect("moonproof-ffi shared tokio runtime")
    })
}

/// Drive `fut` to completion from a synchronous FFI call without panicking
/// if the caller already sits on a Tokio worker thread.
pub(crate) fn block_on<F>(fut: F) -> F::Output
where
    F: Future + Send,
    F::Output: Send,
{
    if tokio::runtime::Handle::try_current().is_ok() {
        std::thread::scope(|s| {
            s.spawn(|| runtime().block_on(fut))
                .join()
                .expect("moonproof-ffi sync worker thread")
        })
    } else {
        runtime().block_on(fut)
    }
}
