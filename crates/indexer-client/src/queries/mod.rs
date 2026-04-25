//! `graphql_client` codegen wrappers.
//!
//! Each submodule hosts one or more `#[derive(GraphQLQuery)]` structs pointing
//! at `.graphql` operation files. The generated Rust types live inside
//! `<operation_snake_case>::*` per `graphql_client` convention; we map them to
//! the stable public shapes in `crate::types` at the client layer.
//!
//! Modules are grouped by domain rather than one-file-per-operation to keep
//! the file count manageable.

// Core chain queries
pub mod block;
pub mod contract_action;
pub mod transactions;
pub mod zswap_merkle_tree_update;

// Dust (privacy fee token) queries
pub mod dust;

// Governance (D-parameter, T&C) history
pub mod governance;

// Stake Pool Operator identity, metadata, lookup
pub mod spo;

// Epoch info, utilization, performance, committee
pub mod epoch;

// Registration / validator presence statistics
pub mod registration;

// Stake distribution queries
pub mod stake;

// Wallet session mutations (connect / disconnect)
pub mod session;
