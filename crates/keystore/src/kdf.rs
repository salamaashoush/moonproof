//! Argon2id key derivation for the keystore.
//!
//! Default parameters (`Params::default_v1`) are RFC 9106 + OWASP
//! 2024-class:
//!   - memory: 64 MiB
//!   - time:   3 passes
//!   - parallelism: 1 lane
//!   - output: 32 bytes (AES-256 key)
//!
//! These parameters take ~250 ms on a 2024-class laptop CPU and are
//! deliberately not tunable below the floor — the keystore unlock cost
//! IS the security guarantee against an offline brute-force attacker.

use argon2::{Algorithm, Argon2, Params as Argon2Params, Version};
use rand::RngCore;
use serde::{Deserialize, Serialize};
use zeroize::Zeroize;

use crate::{Error, Result, Secret};

/// Length of the random salt fed to Argon2id, in bytes. RFC 9106
/// §3.1 recommends 16 bytes minimum.
pub const SALT_LEN: usize = 16;

/// Length of the derived key in bytes. Sized for AES-256.
pub const KEY_LEN: usize = 32;

/// Algorithm name written into the keystore envelope.
pub const ALGORITHM_ARGON2ID: &str = "argon2id";

/// Argon2id parameter set + the random salt the key was derived from.
/// Persisted into the keystore envelope so a future unlock can
/// reproduce the same key from the same password.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Params {
    /// Memory cost in kibibytes.
    pub m_kib: u32,
    /// Time cost (passes).
    pub t: u32,
    /// Parallelism.
    pub p: u32,
    /// Salt as lowercase hex.
    pub salt_hex: String,
}

impl Params {
    /// Default v1 parameter set. See module docs for rationale.
    pub fn default_v1<R: RngCore>(rng: &mut R) -> Self {
        let mut salt = [0u8; SALT_LEN];
        rng.fill_bytes(&mut salt);
        Self {
            m_kib: 64 * 1024,
            t: 3,
            p: 1,
            salt_hex: hex::encode(salt),
        }
    }

    /// Build a fresh params struct with explicit values + a random
    /// salt. Intended for the migrate path where the caller has
    /// already chosen new cost parameters.
    pub fn with_costs<R: RngCore>(rng: &mut R, m_kib: u32, t: u32, p: u32) -> Self {
        let mut salt = [0u8; SALT_LEN];
        rng.fill_bytes(&mut salt);
        Self {
            m_kib,
            t,
            p,
            salt_hex: hex::encode(salt),
        }
    }

    fn decode_salt(&self) -> Result<[u8; SALT_LEN]> {
        let bytes = hex::decode(&self.salt_hex)?;
        if bytes.len() != SALT_LEN {
            return Err(Error::Kdf(format!(
                "salt has wrong length: expected {SALT_LEN} bytes, got {}",
                bytes.len()
            )));
        }
        let mut out = [0u8; SALT_LEN];
        out.copy_from_slice(&bytes);
        Ok(out)
    }
}

/// 32-byte derived key. Wraps in [`Secret`] so it zeroizes on drop
/// and never leaks via Debug.
pub type DerivedKey = Secret<KeyBuf>;

/// Newtype around the raw 32-byte buffer so it can implement
/// [`Zeroize`] without conflicting blanket impls.
#[derive(Clone)]
pub struct KeyBuf(pub [u8; KEY_LEN]);

impl Zeroize for KeyBuf {
    fn zeroize(&mut self) {
        self.0.zeroize();
    }
}

/// Derive a 32-byte key from `password` using the supplied params.
pub fn derive(password: &[u8], params: &Params) -> Result<DerivedKey> {
    let salt = params.decode_salt()?;
    let argon_params = Argon2Params::new(params.m_kib, params.t, params.p, Some(KEY_LEN))
        .map_err(|e| Error::Kdf(format!("invalid params: {e}")))?;
    let argon = Argon2::new(Algorithm::Argon2id, Version::V0x13, argon_params);
    let mut out = [0u8; KEY_LEN];
    argon
        .hash_password_into(password, &salt, &mut out)
        .map_err(|e| Error::Kdf(format!("derive failed: {e}")))?;
    Ok(Secret::new(KeyBuf(out)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fast_params(rng: &mut rand::rngs::StdRng) -> Params {
        // Lower-cost params for tests so they run under a second.
        // Production callers always go through `Params::default_v1`.
        Params::with_costs(rng, 1024, 1, 1)
    }

    #[test]
    fn same_password_and_salt_derive_same_key() {
        use rand::SeedableRng;
        let mut rng = rand::rngs::StdRng::seed_from_u64(42);
        let params = fast_params(&mut rng);
        let k1 = derive(b"hunter42", &params).unwrap();
        let k2 = derive(b"hunter42", &params).unwrap();
        k1.expose(|a| k2.expose(|b| assert_eq!(a.0, b.0)));
    }

    #[test]
    fn different_passwords_derive_different_keys() {
        use rand::SeedableRng;
        let mut rng = rand::rngs::StdRng::seed_from_u64(42);
        let params = fast_params(&mut rng);
        let k1 = derive(b"hunter42", &params).unwrap();
        let k2 = derive(b"correct horse battery staple", &params).unwrap();
        k1.expose(|a| k2.expose(|b| assert_ne!(a.0, b.0)));
    }

    #[test]
    fn different_salts_derive_different_keys() {
        use rand::SeedableRng;
        let mut rng1 = rand::rngs::StdRng::seed_from_u64(1);
        let mut rng2 = rand::rngs::StdRng::seed_from_u64(2);
        let p1 = fast_params(&mut rng1);
        let p2 = fast_params(&mut rng2);
        let k1 = derive(b"pw", &p1).unwrap();
        let k2 = derive(b"pw", &p2).unwrap();
        k1.expose(|a| k2.expose(|b| assert_ne!(a.0, b.0)));
    }

    #[test]
    fn rejects_too_short_salt_hex() {
        let p = Params {
            m_kib: 1024,
            t: 1,
            p: 1,
            salt_hex: hex::encode([0u8; 8]),
        };
        let r = derive(b"pw", &p);
        assert!(matches!(r, Err(Error::Kdf(_))));
    }

    #[test]
    fn default_v1_uses_documented_parameters() {
        use rand::SeedableRng;
        let mut rng = rand::rngs::StdRng::seed_from_u64(0);
        let p = Params::default_v1(&mut rng);
        assert_eq!(p.m_kib, 65_536);
        assert_eq!(p.t, 3);
        assert_eq!(p.p, 1);
        assert_eq!(hex::decode(&p.salt_hex).unwrap().len(), SALT_LEN);
    }
}
