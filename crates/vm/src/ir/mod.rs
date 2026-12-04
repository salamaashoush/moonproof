//! IR-driver: walks a parsed `contract.mpir` to execute a contract's
//! constructor and circuits without per-contract codegen.

pub(crate) mod bytecode;
pub mod curve;
pub mod descriptor;
pub mod error;
pub mod index;
pub mod interp;
pub mod state_value;
pub mod value;
pub mod vm_decode;
pub(crate) mod vm_val;
pub mod witnesses;
