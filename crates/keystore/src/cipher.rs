//! AES-256-GCM authenticated encryption with Additional Authenticated
//! Data (AAD) binding.
//!
//! The keystore envelope feeds a SHA-256 of the keystore metadata
//! (`version || kind || name || kdf.algorithm || kdf.params ||
//! created_at`) as AAD on every encrypt/decrypt. Tampering with any
//! metadata field — including downgrading the KDF parameters or
//! renaming the file out-of-band — invalidates the GCM auth tag and
//! decryption fails before any plaintext is returned.

use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::{Aes256Gcm, Key, Nonce};
use rand::RngCore;

use crate::kdf::{DerivedKey, KEY_LEN};
use crate::{Error, Result};

/// AES-256-GCM nonce length.
pub const IV_LEN: usize = 12;

/// AES-256-GCM auth tag length.
pub const TAG_LEN: usize = 16;

/// Cipher name written into the keystore envelope.
pub const CIPHER_AES_256_GCM: &str = "aes-256-gcm";

/// Output of [`encrypt`]: ciphertext + tag + the IV that was sampled.
/// All three go into the keystore envelope.
#[derive(Debug, Clone)]
pub struct Sealed {
    pub iv: [u8; IV_LEN],
    pub ciphertext: Vec<u8>,
    pub tag: [u8; TAG_LEN],
}

fn cipher_from_key(key: &DerivedKey) -> Aes256Gcm {
    key.expose(|buf| {
        let arr: &[u8; KEY_LEN] = &buf.0;
        Aes256Gcm::new(Key::<Aes256Gcm>::from_slice(arr))
    })
}

/// Encrypt `plaintext` under `key` with the supplied `aad`. Samples a
/// fresh 96-bit random IV from `rng` per call (GCM is safe with random
/// IVs up to ~2^32 invocations per key — orders of magnitude above
/// any keystore workload).
pub fn encrypt<R: RngCore>(
    rng: &mut R,
    key: &DerivedKey,
    aad: &[u8],
    plaintext: &[u8],
) -> Result<Sealed> {
    let gcm = cipher_from_key(key);
    let mut iv = [0u8; IV_LEN];
    rng.fill_bytes(&mut iv);
    let ct_with_tag = gcm
        .encrypt(
            Nonce::from_slice(&iv),
            Payload {
                msg: plaintext,
                aad,
            },
        )
        .map_err(|_| Error::Decrypt)?;
    let (ct, tag_slice) = ct_with_tag.split_at(ct_with_tag.len() - TAG_LEN);
    let mut tag = [0u8; TAG_LEN];
    tag.copy_from_slice(tag_slice);
    Ok(Sealed {
        iv,
        ciphertext: ct.to_vec(),
        tag,
    })
}

/// Decrypt the parts of a [`Sealed`] envelope under `key` and `aad`.
/// AAD must match the AAD used at encrypt time exactly; any mismatch
/// surfaces as [`Error::Decrypt`] with no further detail (oracle
/// resistance).
pub fn decrypt(
    key: &DerivedKey,
    aad: &[u8],
    iv: &[u8; IV_LEN],
    ciphertext: &[u8],
    tag: &[u8; TAG_LEN],
) -> Result<Vec<u8>> {
    let gcm = cipher_from_key(key);
    let mut ct_with_tag = Vec::with_capacity(ciphertext.len() + TAG_LEN);
    ct_with_tag.extend_from_slice(ciphertext);
    ct_with_tag.extend_from_slice(tag);
    gcm.decrypt(
        Nonce::from_slice(iv),
        Payload {
            msg: &ct_with_tag,
            aad,
        },
    )
    .map_err(|_| Error::Decrypt)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kdf::{derive, Params};
    use rand::SeedableRng;

    fn key() -> DerivedKey {
        let mut rng = rand::rngs::StdRng::seed_from_u64(0);
        let params = Params::with_costs(&mut rng, 1024, 1, 1);
        derive(b"pw", &params).unwrap()
    }

    #[test]
    fn round_trip_recovers_plaintext() {
        let mut rng = rand::rngs::StdRng::seed_from_u64(1);
        let k = key();
        let sealed = encrypt(&mut rng, &k, b"meta", b"hello world").unwrap();
        let pt = decrypt(&k, b"meta", &sealed.iv, &sealed.ciphertext, &sealed.tag).unwrap();
        assert_eq!(pt, b"hello world");
    }

    #[test]
    fn aad_mismatch_fails_decryption() {
        let mut rng = rand::rngs::StdRng::seed_from_u64(2);
        let k = key();
        let sealed = encrypt(&mut rng, &k, b"good-aad", b"secret").unwrap();
        let r = decrypt(&k, b"bad-aad", &sealed.iv, &sealed.ciphertext, &sealed.tag);
        assert!(matches!(r, Err(Error::Decrypt)));
    }

    #[test]
    fn ciphertext_tamper_fails_decryption() {
        let mut rng = rand::rngs::StdRng::seed_from_u64(3);
        let k = key();
        let mut sealed = encrypt(&mut rng, &k, b"meta", b"secret").unwrap();
        sealed.ciphertext[0] ^= 0x01;
        let r = decrypt(&k, b"meta", &sealed.iv, &sealed.ciphertext, &sealed.tag);
        assert!(matches!(r, Err(Error::Decrypt)));
    }

    #[test]
    fn tag_tamper_fails_decryption() {
        let mut rng = rand::rngs::StdRng::seed_from_u64(4);
        let k = key();
        let mut sealed = encrypt(&mut rng, &k, b"meta", b"secret").unwrap();
        sealed.tag[0] ^= 0x01;
        let r = decrypt(&k, b"meta", &sealed.iv, &sealed.ciphertext, &sealed.tag);
        assert!(matches!(r, Err(Error::Decrypt)));
    }

    #[test]
    fn wrong_key_fails_decryption() {
        let mut rng = rand::rngs::StdRng::seed_from_u64(5);
        let k = key();
        let sealed = encrypt(&mut rng, &k, b"meta", b"secret").unwrap();
        // Derive a different key from a different password.
        let mut rng2 = rand::rngs::StdRng::seed_from_u64(99);
        let p = Params::with_costs(&mut rng2, 1024, 1, 1);
        let other = derive(b"other-pw", &p).unwrap();
        let r = decrypt(&other, b"meta", &sealed.iv, &sealed.ciphertext, &sealed.tag);
        assert!(matches!(r, Err(Error::Decrypt)));
    }
}
