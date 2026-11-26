//! BIP39 mnemonic ↔ 64-byte seed.
//!
//! The keystore plaintext is the 64-byte BIP39 seed, never the
//! mnemonic. Mnemonic export is a separate ceremony (see
//! [`mnemonic_from_entropy`] for the round-trip path used by
//! `keystore export-mnemonic`).
//!
//! All `Seed` instances are wrapped in [`crate::Secret`] so they
//! zeroize on drop and never leak via Debug.

use bip39::Mnemonic;
use rand::{CryptoRng, RngCore};
use zeroize::Zeroize;

use crate::{Error, Result, Secret};

/// Length of the BIP39 PBKDF2-derived seed in bytes.
pub const SEED_LEN: usize = 64;

/// Length of the entropy buffer that backs a 24-word BIP39 mnemonic.
pub const ENTROPY_24_WORDS_LEN: usize = 32;

/// 64-byte BIP39 seed. Wrapped in [`Secret`] for zeroize-on-drop.
pub type Seed = Secret<SeedBuf>;

/// Newtype around the raw 64-byte buffer so it can implement
/// [`Zeroize`] without conflicting blanket impls.
#[derive(Clone)]
pub struct SeedBuf(pub [u8; SEED_LEN]);

impl Zeroize for SeedBuf {
    fn zeroize(&mut self) {
        self.0.zeroize();
    }
}

/// Generate a fresh BIP39 mnemonic with `word_count` words. Returns
/// the canonical phrase string + the 64-byte seed derived under an
/// empty BIP39 passphrase.
///
/// `word_count` must be one of {12, 15, 18, 21, 24}; anything else is
/// rejected by the underlying `bip39::Mnemonic::generate_in_with`.
pub fn generate<R: CryptoRng + RngCore>(rng: &mut R, word_count: usize) -> Result<(String, Seed)> {
    let word_count = match word_count {
        12 => bip39::WordCount::Words12,
        15 => bip39::WordCount::Words15,
        18 => bip39::WordCount::Words18,
        21 => bip39::WordCount::Words21,
        24 => bip39::WordCount::Words24,
        n => {
            return Err(Error::Bip39(format!(
                "unsupported word count {n}; use 12, 15, 18, 21 or 24"
            )))
        }
    };
    let mnemonic = Mnemonic::generate_in_with(rng, bip39::Language::English, word_count)
        .map_err(|e| Error::Bip39(e.to_string()))?;
    let seed = mnemonic.to_seed("");
    Ok((mnemonic.to_string(), Secret::new(SeedBuf(seed))))
}

/// Parse `phrase` as a BIP39 mnemonic and derive its 64-byte seed
/// under an empty BIP39 passphrase. Validates the phrase against the
/// English wordlist + BIP39 checksum.
pub fn seed_from_mnemonic(phrase: &str) -> Result<Seed> {
    let mnemonic = Mnemonic::parse(phrase).map_err(|e| Error::Bip39(e.to_string()))?;
    let seed = mnemonic.to_seed("");
    Ok(Secret::new(SeedBuf(seed)))
}

/// Recover the BIP39 mnemonic that the supplied entropy expands to.
/// Used by `keystore export-mnemonic` when the keystore was originally
/// created from a generated mnemonic and the entropy survived
/// alongside the seed.
///
/// Note: BIP39 collapses entropy → mnemonic deterministically; the
/// reverse (seed → mnemonic) is **not** computable, which is why
/// import-from-seed-hex keystores cannot export a mnemonic.
pub fn mnemonic_from_entropy(entropy: &[u8]) -> Result<String> {
    let mnemonic = Mnemonic::from_entropy(entropy).map_err(|e| Error::Bip39(e.to_string()))?;
    Ok(mnemonic.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand::SeedableRng;

    #[test]
    fn generate_24_word_mnemonic_round_trips_to_seed() {
        let mut rng = rand::rngs::StdRng::seed_from_u64(0);
        let (phrase, seed_a) = generate(&mut rng, 24).unwrap();
        let words: Vec<_> = phrase.split_whitespace().collect();
        assert_eq!(words.len(), 24);
        let seed_b = seed_from_mnemonic(&phrase).unwrap();
        seed_a.expose(|a| seed_b.expose(|b| assert_eq!(a.0, b.0)));
    }

    #[test]
    fn generate_12_15_18_21_word_lengths_all_supported() {
        let mut rng = rand::rngs::StdRng::seed_from_u64(1);
        for &wc in &[12, 15, 18, 21, 24] {
            let (phrase, _) = generate(&mut rng, wc).unwrap();
            assert_eq!(phrase.split_whitespace().count(), wc);
        }
    }

    #[test]
    fn generate_rejects_unsupported_word_count() {
        let mut rng = rand::rngs::StdRng::seed_from_u64(2);
        assert!(matches!(generate(&mut rng, 13), Err(Error::Bip39(_))));
    }

    #[test]
    fn canonical_abandon_art_phrase_derives_seed_deterministically() {
        // Canonical BIP39 24-word abandon...art test vector. We don't
        // have an authoritative cross-implementation seed vector for
        // empty passphrase committed to a vendored source, so the
        // assertion here is structural: same phrase always produces
        // the same 64-byte non-zero seed across runs. Catches BIP39
        // plumbing regressions without baking in an unverified vector.
        let phrase =
            "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon \
             abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon \
             abandon abandon abandon art";
        let a = seed_from_mnemonic(phrase).unwrap();
        let b = seed_from_mnemonic(phrase).unwrap();
        a.expose(|x| {
            assert_eq!(x.0.len(), SEED_LEN);
            assert!(x.0.iter().any(|byte| *byte != 0));
            b.expose(|y| assert_eq!(x.0, y.0));
        });
    }

    #[test]
    fn seed_from_mnemonic_rejects_invalid_checksum() {
        // Replace last word with one that breaks the checksum.
        let bad = "abandon abandon abandon abandon abandon abandon abandon abandon \
                   abandon abandon abandon abandon abandon abandon abandon abandon \
                   abandon abandon abandon abandon abandon abandon abandon abandon";
        let r = seed_from_mnemonic(bad);
        assert!(matches!(r, Err(Error::Bip39(_))));
    }

    #[test]
    fn entropy_round_trips_to_canonical_24_word_phrase() {
        let phrase = mnemonic_from_entropy(&[0u8; 32]).unwrap();
        assert_eq!(phrase.split_whitespace().count(), 24);
        // First word of the all-zero-entropy 24-word vector is
        // "abandon" by construction of the BIP39 wordlist.
        assert!(phrase.starts_with("abandon"));
    }
}
