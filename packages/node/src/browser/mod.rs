//! `@moonproof/node` in a browser: the chain API over the same core the
//! Node addon binds, built for `wasm32-unknown-unknown` with
//! wasm-bindgen. `browser.js` dresses its handles in the Node shapes.

mod chain;
mod network;
pub(crate) mod value;
mod witnesses;

pub use chain::{ContractHandle, PageArtifact, PageChain, Receipt, simulator};
pub use network::connect_network;
