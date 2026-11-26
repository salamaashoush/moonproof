//! `moonproof test`'s runner, on the `ferrijs-test` core. TypeScript and
//! JavaScript test files run in `moonproof-script` realms with the
//! `moonproof/test` module bundled in; `moonproof build` writes the
//! declarations an editor and `tsc` check them against.

mod runner;
mod types;

pub use runner::{run, Coverage, Project, TEST_MODULE_SPECIFIER};
pub use types::write as write_types;
