//! Single concrete `Witnesses` impl that dispatches to the chosen
//! CLI backend.
//!
//! `IrExecutable<W>` is generic over a concrete `W: Witnesses`.  The
//! CLI picks a backend at runtime — constant table, child script, or
//! dlopen'd cdylib — but `IrExecutable` has only one type slot.  This
//! enum is that type slot: it dispatches every `invoke` call through
//! whichever backend the user chose.

use moonproof_runtime::ir::error::Result as IrResult;
use moonproof_runtime::ir::witnesses::{NoWitnesses, WitnessResult, Witnesses};
use moonproof_witness_adapters::{CdylibWitnesses, ConstantWitnesses, ScriptWitnesses};

#[derive(Debug)]
pub enum CliWitnesses {
    None(NoWitnesses),
    Constant(ConstantWitnesses),
    Script(ScriptWitnesses),
    Cdylib(CdylibWitnesses),
}

impl Witnesses for CliWitnesses {
    fn invoke(
        &self,
        witness_name: &str,
        args: &serde_json::Value,
        private_state: &serde_json::Value,
    ) -> IrResult<WitnessResult> {
        match self {
            CliWitnesses::None(b) => b.invoke(witness_name, args, private_state),
            CliWitnesses::Constant(b) => b.invoke(witness_name, args, private_state),
            CliWitnesses::Script(b) => b.invoke(witness_name, args, private_state),
            CliWitnesses::Cdylib(b) => b.invoke(witness_name, args, private_state),
        }
    }
}
