//! `moonproof contract` — manage Compact contracts in the project.

mod call;
mod env;
pub(crate) mod inspect;
mod list;
mod read;
mod scaffold;
mod submit;

use anyhow::Result;

use crate::cli::{ContractArgs, ContractCommand};

pub fn run(args: ContractArgs) -> Result<()> {
    match args.command {
        ContractCommand::New(a) => scaffold::run(&a),
        ContractCommand::Call(a) => call::run(a),
        ContractCommand::Read(a) => read::run(a),
        ContractCommand::List(a) => list::run(&a),
        ContractCommand::Env(a) => env::run(&a),
        ContractCommand::Submit(a) => submit::run(a),
        ContractCommand::Inspect(a) => inspect::run(&a),
    }
}
