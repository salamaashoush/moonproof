//! Single concrete `Witnesses` impl that dispatches to the chosen
//! CLI backend.
//!
//! `IrExecutable<W>` is generic over a concrete `W: Witnesses`.  The
//! CLI picks a backend at runtime — constant table or child script —
//! but `IrExecutable` has only one type slot.  This enum is that type
//! slot: it dispatches every `invoke` call through whichever backend
//! the user chose.

use moonproof_runtime::ir::error::Result as IrResult;
use moonproof_runtime::ir::witnesses::{NoWitnesses, WitnessResult, Witnesses};
use moonproof_runtime_ir::RuntimeValue;
use moonproof_witness_adapters::{ConstantWitnesses, ScriptWitnesses};

#[derive(Debug)]
pub enum CliWitnesses {
    None(NoWitnesses),
    Constant(ConstantWitnesses),
    Script(Box<ScriptWitnesses>),
}

impl Witnesses for CliWitnesses {
    fn invoke(
        &self,
        witness_name: &str,
        args: &RuntimeValue,
        private_state: &RuntimeValue,
    ) -> IrResult<WitnessResult> {
        match self {
            CliWitnesses::None(b) => b.invoke(witness_name, args, private_state),
            CliWitnesses::Constant(b) => b.invoke(witness_name, args, private_state),
            CliWitnesses::Script(b) => b.invoke(witness_name, args, private_state),
        }
    }
}
