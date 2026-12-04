//! Print the `MoonIr` the lifter produces for a compiled contract
//! directory (`contract/index.js` + `compiler/contract-info.json`) as
//! JSON, optionally narrowed to one circuit.

use std::path::PathBuf;

use anyhow::{Context, Result};
use clap::Parser;

#[derive(Parser)]
#[command(about = "Lift a compiled contract and print its MoonIr as JSON")]
struct Args {
    /// The contract's compiler output directory.
    dir: PathBuf,
    /// Print only this circuit (`constructor` for the constructor).
    #[arg(long)]
    circuit: Option<String>,
}

fn main() -> Result<()> {
    let args = Args::parse();
    let ir = moonproof_compact_lift::lift_index_js(&args.dir)
        .with_context(|| format!("lifting {}", args.dir.display()))?;
    let value = match args.circuit.as_deref() {
        None => serde_json::to_value(&ir)?,
        Some("constructor") => serde_json::to_value(&ir.constructor)?,
        Some(name) => {
            let circuits: Vec<_> = ir.circuits.iter().filter(|c| c.name == name).collect();
            serde_json::to_value(circuits)?
        }
    };
    println!("{}", serde_json::to_string_pretty(&value)?);
    Ok(())
}
