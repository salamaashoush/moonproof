use anyhow::Result;
use vergen_gix::{Build, Cargo, Emitter, Gix, Rustc};

// `fail_on_error` is intentionally NOT set: when the build runs
// outside a git checkout (cargo install from a registry tarball) gix
// can't resolve a sha and the right behaviour is to emit vergen's
// `VERGEN_IDEMPOTENT_OUTPUT` placeholder rather than fail the install.
// Reproducible-build pipelines that need deterministic stamps export
// SOURCE_DATE_EPOCH or VERGEN_IDEMPOTENT — both honoured by vergen
// without explicit configuration here.
fn main() -> Result<()> {
    println!("cargo:rerun-if-changed=../../templates");
    Emitter::default()
        .add_instructions(&Build::all_build())?
        .add_instructions(&Cargo::all_cargo())?
        .add_instructions(&Gix::all_git())?
        .add_instructions(&Rustc::all_rustc())?
        .emit()?;
    Ok(())
}
