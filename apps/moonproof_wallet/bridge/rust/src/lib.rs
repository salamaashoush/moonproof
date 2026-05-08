// Async fns reaching into reqwest/hyper/h2's deeply-nested generic
// connection pools (`Arc<Mutex<PoolInner<PoolClient<Body>, ...>>>`
// and friends) push the Send/Sync auto-trait resolver past Rust's
// default 128-frame recursion budget. The types are all `Send +
// Sync` once resolved — bumping the limit lets the resolver finish
// walking the implication chain. The compiler's own diagnostic
// suggests this exact value.
#![recursion_limit = "256"]

pub mod api;
mod frb_generated;
mod log_capture;
