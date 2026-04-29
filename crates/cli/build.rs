use anyhow::Result;
use vergen_gix::{BuildBuilder, CargoBuilder, Emitter, GixBuilder, RustcBuilder};

// Reproducible-build pipelines that need deterministic stamps export
// SOURCE_DATE_EPOCH or VERGEN_IDEMPOTENT — both honoured by vergen
// without explicit configuration here.
//
// `fail_on_error` is intentionally NOT set: when the build runs
// outside a git checkout (cargo install from a registry tarball) gix
// can't resolve a sha, and the right behaviour is to emit vergen's
// `VERGEN_IDEMPOTENT_OUTPUT` placeholder rather than fail the install.
fn main() -> Result<()> {
    Emitter::default()
        .add_instructions(&BuildBuilder::all_build()?)?
        .add_instructions(&CargoBuilder::all_cargo()?)?
        .add_instructions(&GixBuilder::all_git()?)?
        .add_instructions(&RustcBuilder::all_rustc()?)?
        .emit()?;
    Ok(())
}
