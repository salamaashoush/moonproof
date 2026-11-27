pub mod chain;
pub mod crypto;
pub mod indexer;
pub mod keystore;
pub mod prover;
pub mod wallet;

use flutter_rust_bridge::frb;

/// Initialize default Flutter/Dart bridge logging and panic hooks.
#[frb(init)]
pub fn init_moonproof_sdk() {
    flutter_rust_bridge::setup_default_user_utils();
}
