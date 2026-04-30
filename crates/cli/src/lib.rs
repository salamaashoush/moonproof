//! moonproof CLI library surface — exposes the binary's internal
//! modules so benches and downstream tests can exercise them without
//! shelling out.

pub mod cli;
pub mod commands;
pub mod config;
pub mod contract_args;
pub mod dev;
pub mod logging;
pub mod toolchain;
pub mod wallet;
