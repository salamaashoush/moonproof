//! Runs a ledger proving future off the caller's async runtime.
//!
//! Ledger 9 declares `Resolver::resolve_key` as an `async fn` in trait.
//! Such a future carries no `Send` bound, and the ledger awaits it deep
//! inside `Transaction::prove`, so the whole proving future is `!Send`
//! — which would otherwise infect every caller obliged to be `Send`
//! (`#[napi]` exports, `#[async_trait]` provider impls).
//!
//! Proving is CPU-bound and takes seconds, so the fix is also the right
//! shape regardless: give it a thread of its own with a current-thread
//! runtime, and hand the result back over a channel. The per-proof
//! thread spawn is noise next to the proof itself.

use std::future::Future;

use crate::error::ProverError;

/// Build the proving future on a dedicated thread and await its result.
///
/// `build` runs on that thread, so the future it returns never has to
/// cross a thread boundary and needs no `Send` bound — only `build`
/// itself and the output do. On `wasm32`, where OS threads are not
/// available and futures are already single-threaded, `build` is awaited
/// directly on the caller's executor.
#[cfg(target_arch = "wasm32")]
pub async fn prove_offthread<T, F, Fut>(build: F) -> Result<T, ProverError>
where
    F: FnOnce() -> Fut + Send + 'static,
    Fut: Future<Output = T>,
    T: Send + 'static,
{
    Ok(build().await)
}

/// Build the proving future on a dedicated thread and await its result.
///
/// `build` runs on that thread, so the future it returns never has to
/// cross a thread boundary and needs no `Send` bound — only `build`
/// itself and the output do.
#[cfg(not(target_arch = "wasm32"))]
pub async fn prove_offthread<T, F, Fut>(build: F) -> Result<T, ProverError>
where
    F: FnOnce() -> Fut + Send + 'static,
    Fut: Future<Output = T>,
    T: Send + 'static,
{
    let (tx, rx) = tokio::sync::oneshot::channel();

    std::thread::Builder::new()
        .name("moonproof-prove".to_owned())
        .spawn(move || {
            let rt = match tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            {
                Ok(rt) => rt,
                Err(e) => {
                    // Receiver turns a dropped sender into a clear error.
                    drop(tx);
                    tracing::error!(error = %e, "proving thread could not build a runtime");
                    return;
                }
            };
            let out = rt.block_on(build());
            // A closed receiver means the caller went away mid-proof.
            let _ = tx.send(out);
        })
        .map_err(|e| ProverError::Proving(format!("spawn proving thread: {e}")))?;

    rx.await
        .map_err(|_| ProverError::Proving("proving thread ended without a result".to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn runs_a_non_send_future_and_returns_its_output() {
        // `Rc` is deliberately not `Send`; the future holding it across
        // the await is exactly the shape ledger 9 hands us.
        let out = prove_offthread(|| async {
            let local = std::rc::Rc::new(41);
            tokio::task::yield_now().await;
            *local + 1
        })
        .await
        .unwrap();
        assert_eq!(out, 42);
    }

    #[tokio::test]
    async fn propagates_the_inner_result() {
        let out: Result<u8, String> =
            prove_offthread(|| async { Err("circuit too large".to_owned()) })
                .await
                .unwrap();
        assert_eq!(out, Err("circuit too large".to_owned()));
    }
}
