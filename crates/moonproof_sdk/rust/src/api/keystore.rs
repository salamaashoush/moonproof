//! Keystore + mnemonic surface of the Moonproof Flutter SDK.
//!
//! Wraps `moonproof-keystore`. The Dart side gets one cohesive Keystore
//! namespace with mnemonic helpers, keystore CRUD, unlock/lock — pick
//! the names that read well from Dart, not 1:1 mirrors of the Rust
//! source layout.

use flutter_rust_bridge::frb;

/// Generate a fresh BIP39 mnemonic phrase. `words` must be one of
/// 12 / 15 / 18 / 21 / 24.
///
/// The 64-byte seed derived from the phrase is dropped here — callers
/// that need a sealed seed go through `keystore_create` (added in a
/// follow-up commit), which writes the encrypted keystore file.
#[frb]
pub fn generate_mnemonic(words: u8) -> anyhow::Result<String> {
    let mut rng = rand::thread_rng();
    let (phrase, _seed) = moonproof_keystore::seed::generate(&mut rng, usize::from(words))
        .map_err(|err| anyhow::anyhow!("{err}"))?;
    Ok(phrase)
}

/// Validate a BIP39 `phrase` against the English wordlist + checksum.
#[frb(sync)]
pub fn validate_mnemonic(phrase: String) -> bool {
    moonproof_keystore::seed::seed_from_mnemonic(&phrase).is_ok()
}

#[frb(init)]
pub fn init_app() {
    flutter_rust_bridge::setup_default_user_utils();
}
