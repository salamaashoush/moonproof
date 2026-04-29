//! Re-encrypt an existing keystore under updated KDF parameters.
//!
//! Two migration paths are exposed:
//!
//! - [`change_password`] — decrypt under the old password, re-encrypt
//!   under a new one. KDF params reset to the current defaults.
//! - [`migrate_kdf`] — decrypt under the existing password, re-encrypt
//!   under fresh KDF params (used to bump cost when defaults change).

use chrono::Utc;
use rand::{CryptoRng, RngCore};

use crate::format::{
    build_encrypted_seed, build_encrypted_seed_with_params, unlock_encrypted_seed, KeystoreBody,
    KeystoreFile,
};
use crate::kdf::Params as KdfParams;
use crate::{Error, Result};

/// Re-encrypt `file` under `new_password`. The created-at timestamp is
/// preserved so caller-side audit trails stay coherent.
pub fn change_password<R: CryptoRng + RngCore>(
    rng: &mut R,
    file: &KeystoreFile,
    old_password: &[u8],
    new_password: &[u8],
) -> Result<KeystoreFile> {
    if !matches!(file.body, KeystoreBody::EncryptedSeed(_)) {
        return Err(Error::UnsupportedKdf(
            "only encrypted_seed keystores support change_password".to_owned(),
        ));
    }
    let seed = unlock_encrypted_seed(file, old_password)?;
    let addresses = match &file.body {
        KeystoreBody::EncryptedSeed(b) => b.addresses.clone(),
        KeystoreBody::HardwareRef(_) => None,
    };
    build_encrypted_seed(
        rng,
        new_password,
        &file.name,
        file.created_at,
        &seed,
        addresses,
    )
}

/// Re-encrypt `file` under the same password but with fresh KDF
/// parameters (and a new random salt). Use when bumping cost
/// parameters across releases.
pub fn migrate_kdf<R: CryptoRng + RngCore>(
    rng: &mut R,
    file: &KeystoreFile,
    password: &[u8],
    new_params: KdfParams,
) -> Result<KeystoreFile> {
    if !matches!(file.body, KeystoreBody::EncryptedSeed(_)) {
        return Err(Error::UnsupportedKdf(
            "only encrypted_seed keystores support migrate_kdf".to_owned(),
        ));
    }
    let seed = unlock_encrypted_seed(file, password)?;
    let addresses = match &file.body {
        KeystoreBody::EncryptedSeed(b) => b.addresses.clone(),
        KeystoreBody::HardwareRef(_) => None,
    };
    build_encrypted_seed_with_params(
        rng,
        password,
        &file.name,
        file.created_at,
        &seed,
        new_params,
        addresses,
    )
}

/// Atomic rename of an `encrypted_seed` keystore. The AAD includes
/// `name`, so renaming requires re-encrypting under the new name.
pub fn rename<R: CryptoRng + RngCore>(
    rng: &mut R,
    file: &KeystoreFile,
    password: &[u8],
    new_name: &str,
) -> Result<KeystoreFile> {
    crate::format::validate_name(new_name)?;
    if !matches!(file.body, KeystoreBody::EncryptedSeed(_)) {
        return Err(Error::UnsupportedKdf(
            "only encrypted_seed keystores support rename".to_owned(),
        ));
    }
    let seed = unlock_encrypted_seed(file, password)?;
    let addresses = match &file.body {
        KeystoreBody::EncryptedSeed(b) => b.addresses.clone(),
        KeystoreBody::HardwareRef(_) => None,
    };
    // Created-at intentionally bumps so the renamed file isn't
    // confused with the historical original; downstream tooling that
    // relies on created_at for ordering sees the correct event time.
    build_encrypted_seed(rng, password, new_name, Utc::now(), &seed, addresses)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::format::{build_encrypted_seed_with_params, KeystoreBody};
    use crate::seed::generate;
    use rand::SeedableRng;

    fn build() -> (KeystoreFile, Vec<u8>) {
        let mut rng = rand::rngs::StdRng::seed_from_u64(0);
        let (_phrase, seed) = generate(&mut rng, 24).unwrap();
        let pw = b"old-pw".to_vec();
        let params = KdfParams::with_costs(&mut rng, 1024, 1, 1);
        let now = Utc::now();
        let file = build_encrypted_seed_with_params(&mut rng, &pw, "dev", now, &seed, params, None)
            .unwrap();
        (file, pw)
    }

    #[test]
    fn change_password_round_trips_under_new_password() {
        let (file, old_pw) = build();
        let mut rng = rand::rngs::StdRng::seed_from_u64(1);
        let new = change_password(&mut rng, &file, &old_pw, b"new-pw").unwrap();
        // New password unlocks; old one doesn't.
        let _seed = unlock_encrypted_seed(&new, b"new-pw").unwrap();
        assert!(matches!(
            unlock_encrypted_seed(&new, &old_pw),
            Err(Error::Decrypt)
        ));
        // Same name + created_at preserved.
        assert_eq!(new.name, file.name);
        assert_eq!(new.created_at, file.created_at);
    }

    #[test]
    fn change_password_with_wrong_old_password_fails_before_re_encrypting() {
        let (file, _old_pw) = build();
        let mut rng = rand::rngs::StdRng::seed_from_u64(2);
        let r = change_password(&mut rng, &file, b"wrong-pw", b"new-pw");
        assert!(matches!(r, Err(Error::Decrypt)));
    }

    #[test]
    fn migrate_kdf_to_higher_cost_round_trips_under_same_password() {
        let (file, pw) = build();
        let mut rng = rand::rngs::StdRng::seed_from_u64(3);
        let new_params = KdfParams::with_costs(&mut rng, 2048, 2, 1);
        let migrated = migrate_kdf(&mut rng, &file, &pw, new_params.clone()).unwrap();
        let _seed = unlock_encrypted_seed(&migrated, &pw).unwrap();
        if let KeystoreBody::EncryptedSeed(body) = &migrated.body {
            assert_eq!(body.kdf.params.m_kib, 2048);
            assert_eq!(body.kdf.params.t, 2);
            // New random salt — must differ from the old salt.
            if let KeystoreBody::EncryptedSeed(orig) = &file.body {
                assert_ne!(body.kdf.params.salt_hex, orig.kdf.params.salt_hex);
            }
        } else {
            panic!("migrated body should still be encrypted_seed");
        }
    }

    #[test]
    fn rename_re_encrypts_under_new_name() {
        let (file, pw) = build();
        let mut rng = rand::rngs::StdRng::seed_from_u64(4);
        let renamed = rename(&mut rng, &file, &pw, "alice").unwrap();
        assert_eq!(renamed.name, "alice");
        let _seed = unlock_encrypted_seed(&renamed, &pw).unwrap();
        // Old AAD won't validate against the renamed file (the on-disk
        // AAD on `renamed` was rebuilt around the new name).
    }
}
