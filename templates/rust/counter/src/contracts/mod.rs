//! Per-contract typed bindings.  build.rs writes the generated
//! source into OUT_DIR; this module includes each one.

#[allow(clippy::all, clippy::pedantic)]
pub mod counter {
    include!(concat!(env!("OUT_DIR"), "/counter.rs"));
}
