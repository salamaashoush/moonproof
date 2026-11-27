//! BIP39 mnemonic generation, validation, and seed derivation helpers.
//!
//! Re-exported cleanly so dapps never have to depend on `moonproof-keystore`.

use rand::rngs::OsRng;
use zeroize::Zeroizing;

use crate::error::{SdkError, SdkResult};

/// Generate a fresh BIP39 mnemonic phrase (`words`: 12, 15, 18, 21, or 24).
pub fn generate_mnemonic(words: usize) -> SdkResult<String> {
    let mut rng = OsRng;
    let (phrase, _seed) = moonproof_keystore::seed::generate(&mut rng, words)
        .map_err(|e| SdkError::InvalidInput(format!("generate mnemonic: {e}")))?;
    Ok(phrase)
}

/// Return `true` when `phrase` is a valid English BIP39 mnemonic with a valid checksum.
#[must_use]
pub fn validate_mnemonic(phrase: &str) -> bool {
    moonproof_keystore::seed::seed_from_mnemonic(phrase).is_ok()
}

/// Derive a 64-byte zeroizing BIP39 wallet seed from `phrase`.
pub fn seed_from_mnemonic(phrase: &str) -> SdkResult<Zeroizing<Vec<u8>>> {
    let seed = moonproof_keystore::seed::seed_from_mnemonic(phrase)
        .map_err(|e| SdkError::InvalidInput(format!("invalid mnemonic: {e}")))?;
    Ok(Zeroizing::new(seed.expose(|s| s.0.to_vec())))
}

/// Decode a hex-encoded wallet seed string (with optional `0x` prefix) into
/// zeroizing bytes.
pub fn seed_from_hex(seed_hex: &str) -> SdkResult<Zeroizing<Vec<u8>>> {
    let trimmed = seed_hex.trim().trim_start_matches("0x");
    let bytes = hex::decode(trimmed)
        .map_err(|e| SdkError::InvalidInput(format!("invalid wallet seed hex: {e}")))?;
    if bytes.is_empty() {
        return Err(SdkError::InvalidInput(
            "wallet seed hex must not be empty".to_owned(),
        ));
    }
    Ok(Zeroizing::new(bytes))
}
