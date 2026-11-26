//! On-disk keystore envelope (v1) + atomic file I/O.
//!
//! Format is JSON with a `kind` discriminator that selects between two
//! variants:
//!
//! ```json
//! { "version": 1, "kind": "encrypted_seed", "name": "dev",
//!   "created_at": "2026-04-29T12:00:00Z",
//!   "kdf": { "algorithm": "argon2id", "params": {...} },
//!   "cipher": "aes-256-gcm",
//!   "iv_hex": "...", "ciphertext_hex": "...", "tag_hex": "...",
//!   "aad_hex": "...", "checksum_sha256": "..." }
//! ```
//!
//! ```json
//! { "version": 1, "kind": "hardware_ref", "name": "alice",
//!   "created_at": "2026-04-29T12:00:00Z",
//!   "device": { "kind": "ledger", "derivation_path": "m/44'/2400'/0'/0/0",
//!               "expected_pubkey_hex": "..." } }
//! ```
//!
//! `kind` is the load-bearing extension point. Future variants
//! (`kms_ref`, etc.) are additive — no `version` bump required.

use std::io::Write;
use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};
use rand::{CryptoRng, RngCore};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::cipher::{decrypt, encrypt, CIPHER_AES_256_GCM, IV_LEN, TAG_LEN};
use crate::kdf::{derive, Params as KdfParams, ALGORITHM_ARGON2ID};
use crate::seed::{Seed, SeedBuf, SEED_LEN};
use crate::{Error, Result, Secret};

/// Current keystore format version.
pub const KEYSTORE_VERSION: u8 = 1;

/// Top-level envelope. The discriminated `body` carries kind-specific
/// fields; common fields stay at the top.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct KeystoreFile {
    pub version: u8,
    pub name: String,
    pub created_at: DateTime<Utc>,
    #[serde(flatten)]
    pub body: KeystoreBody,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum KeystoreBody {
    /// `EncryptedSeed` is large (KDF block + addresses); the variant
    /// is boxed so the enum stays compact when the rare `HardwareRef`
    /// arm is selected.
    EncryptedSeed(Box<EncryptedSeed>),
    HardwareRef(HardwareRef),
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct EncryptedSeed {
    pub kdf: KdfBlock,
    pub cipher: String,
    pub iv_hex: String,
    pub ciphertext_hex: String,
    pub tag_hex: String,
    pub aad_hex: String,
    pub checksum_sha256: String,
    /// Public addresses derived from the encrypted seed at create
    /// time. Stored alongside the ciphertext so `wallet
    /// export-pubkeys` and `wallet address` can read them without
    /// asking for the password. Cryptographically bound to the seed
    /// (re-derive matches), and carried inside `checksum_sha256` so
    /// hand-edits surface as `ChecksumMismatch` on `keystore verify`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub addresses: Option<KeystoreAddresses>,
}

/// Public-key + bech32-address bundle the wallet derives from a
/// seed at keystore-create time. Bech32 fields are optional so the
/// format can grow new role kinds without a version bump. `network`
/// and the two zswap pubkeys are always required, since every other
/// address derives from them.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct KeystoreAddresses {
    /// Network ID this bundle was derived against (e.g. `"undeployed"`).
    pub network: String,
    /// Bech32m unshielded (NIGHT) address.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub night_bech32: Option<String>,
    /// Bech32m dust address.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dust_bech32: Option<String>,
    /// Bech32m shielded address (composite of coin + encryption pks).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shielded_bech32: Option<String>,
    /// Hex of the 32-byte zswap coin public key — what the proof
    /// server / runtime stamps onto coins addressed to this wallet.
    pub coin_pk_hex: String,
    /// Hex of the 32-byte zswap encryption public key — what other
    /// wallets target when sending shielded coins to this wallet.
    pub enc_pk_hex: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct KdfBlock {
    pub algorithm: String,
    pub params: KdfParams,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HardwareRef {
    pub device: HardwareDevice,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HardwareDevice {
    pub kind: String,
    pub derivation_path: String,
    pub expected_pubkey_hex: String,
}

/// Build a fresh `EncryptedSeed` envelope by deriving a key from
/// `password` under default v1 KDF params, then sealing `seed` under
/// AAD bound to the envelope's metadata. `addresses` are stored
/// alongside the ciphertext so they're available without unlocking.
pub fn build_encrypted_seed<R: CryptoRng + RngCore>(
    rng: &mut R,
    password: &[u8],
    name: &str,
    created_at: DateTime<Utc>,
    seed: &Seed,
    addresses: Option<KeystoreAddresses>,
) -> Result<KeystoreFile> {
    let kdf_params = KdfParams::default_v1(rng);
    build_encrypted_seed_with_params(rng, password, name, created_at, seed, kdf_params, addresses)
}

/// Same as [`build_encrypted_seed`] but with caller-chosen KDF params.
/// The migrate path uses this to re-encrypt under upgraded params.
pub fn build_encrypted_seed_with_params<R: CryptoRng + RngCore>(
    rng: &mut R,
    password: &[u8],
    name: &str,
    created_at: DateTime<Utc>,
    seed: &Seed,
    kdf_params: KdfParams,
    addresses: Option<KeystoreAddresses>,
) -> Result<KeystoreFile> {
    let aad = compute_aad(
        KEYSTORE_VERSION,
        "encrypted_seed",
        name,
        created_at,
        &kdf_params,
    );
    let key = derive(password, &kdf_params)?;
    let sealed = seed.expose(|buf| encrypt(rng, &key, &aad, &buf.0))?;
    let body = EncryptedSeed {
        kdf: KdfBlock {
            algorithm: ALGORITHM_ARGON2ID.to_owned(),
            params: kdf_params,
        },
        cipher: CIPHER_AES_256_GCM.to_owned(),
        iv_hex: hex::encode(sealed.iv),
        ciphertext_hex: hex::encode(&sealed.ciphertext),
        tag_hex: hex::encode(sealed.tag),
        aad_hex: hex::encode(&aad),
        checksum_sha256: String::new(),
        addresses,
    };
    let mut file = KeystoreFile {
        version: KEYSTORE_VERSION,
        name: name.to_owned(),
        created_at,
        body: KeystoreBody::EncryptedSeed(Box::new(body)),
    };
    set_checksum(&mut file)?;
    Ok(file)
}

/// Decrypt the seed inside an [`KeystoreBody::EncryptedSeed`] envelope.
/// Returns [`Error::Decrypt`] if the password is wrong, the AAD has
/// been tampered with, or the GCM tag fails authentication.
pub fn unlock_encrypted_seed(file: &KeystoreFile, password: &[u8]) -> Result<Seed> {
    if file.version != KEYSTORE_VERSION {
        return Err(Error::UnsupportedVersion(file.version));
    }
    let body = match &file.body {
        KeystoreBody::EncryptedSeed(b) => b,
        KeystoreBody::HardwareRef(_) => {
            return Err(Error::UnsupportedKdf(
                "hardware_ref keystores have no decryptable seed".to_owned(),
            ));
        }
    };
    if body.kdf.algorithm != ALGORITHM_ARGON2ID {
        return Err(Error::UnsupportedKdf(body.kdf.algorithm.clone()));
    }
    if body.cipher != CIPHER_AES_256_GCM {
        return Err(Error::UnsupportedCipher(body.cipher.clone()));
    }
    let key = derive(password, &body.kdf.params)?;
    let aad = compute_aad(
        file.version,
        "encrypted_seed",
        &file.name,
        file.created_at,
        &body.kdf.params,
    );
    // Reject if the on-disk AAD doesn't match the AAD recomputed from
    // current metadata. Strictly redundant with the GCM auth check (a
    // mismatched AAD would also fail decryption), but explicit
    // checking gives a clearer error path before the cipher runs.
    let on_disk_aad = hex::decode(&body.aad_hex)?;
    if on_disk_aad != aad {
        return Err(Error::Decrypt);
    }
    let iv_vec = hex::decode(&body.iv_hex)?;
    if iv_vec.len() != IV_LEN {
        return Err(Error::Decrypt);
    }
    let mut iv = [0u8; IV_LEN];
    iv.copy_from_slice(&iv_vec);
    let tag_vec = hex::decode(&body.tag_hex)?;
    if tag_vec.len() != TAG_LEN {
        return Err(Error::Decrypt);
    }
    let mut tag = [0u8; TAG_LEN];
    tag.copy_from_slice(&tag_vec);
    let ct = hex::decode(&body.ciphertext_hex)?;
    let plaintext = decrypt(&key, &aad, &iv, &ct, &tag)?;
    if plaintext.len() != SEED_LEN {
        return Err(Error::Decrypt);
    }
    let mut buf = [0u8; SEED_LEN];
    buf.copy_from_slice(&plaintext);
    Ok(Secret::new(SeedBuf(buf)))
}

/// Verify the on-disk checksum + AAD layout without decrypting.
/// Powers `keystore verify`.
pub fn verify_format(file: &KeystoreFile) -> Result<()> {
    if file.version != KEYSTORE_VERSION {
        return Err(Error::UnsupportedVersion(file.version));
    }
    if let KeystoreBody::EncryptedSeed(body) = &file.body {
        // Recompute AAD from current metadata; must match on-disk AAD.
        let recomputed = compute_aad(
            file.version,
            "encrypted_seed",
            &file.name,
            file.created_at,
            &body.kdf.params,
        );
        let on_disk = hex::decode(&body.aad_hex)?;
        if on_disk != recomputed {
            return Err(Error::Decrypt);
        }
    }
    let checksum_ok = verify_checksum(file)?;
    if !checksum_ok {
        return Err(Error::ChecksumMismatch {
            expected: stored_checksum(file).unwrap_or_default(),
            actual: compute_checksum(file)?,
        });
    }
    Ok(())
}

/// Build the AAD bytes for an `encrypted_seed` envelope. The AAD is
/// the SHA-256 of `version || kind || name || kdf.algorithm ||
/// kdf.params || created_at`. Tampering with any of those fields
/// invalidates the GCM auth tag at decrypt time.
fn compute_aad(
    version: u8,
    kind: &str,
    name: &str,
    created_at: DateTime<Utc>,
    kdf_params: &KdfParams,
) -> Vec<u8> {
    let mut h = Sha256::new();
    h.update([version]);
    h.update(b"|");
    h.update(kind.as_bytes());
    h.update(b"|");
    h.update(name.as_bytes());
    h.update(b"|");
    h.update(ALGORITHM_ARGON2ID.as_bytes());
    h.update(b"|");
    h.update(kdf_params.m_kib.to_be_bytes());
    h.update(b"|");
    h.update(kdf_params.t.to_be_bytes());
    h.update(b"|");
    h.update(kdf_params.p.to_be_bytes());
    h.update(b"|");
    h.update(kdf_params.salt_hex.as_bytes());
    h.update(b"|");
    h.update(created_at.to_rfc3339().as_bytes());
    h.finalize().to_vec()
}

/// Recompute the JSON checksum of `file`, ignoring any value already
/// stored in the `checksum_sha256` field. Returns lowercase hex.
fn compute_checksum(file: &KeystoreFile) -> Result<String> {
    let mut working = file.clone();
    if let KeystoreBody::EncryptedSeed(body) = &mut working.body {
        body.checksum_sha256 = String::new();
    }
    let bytes = serde_json::to_vec(&working)?;
    let mut h = Sha256::new();
    h.update(&bytes);
    Ok(hex::encode(h.finalize()))
}

fn stored_checksum(file: &KeystoreFile) -> Option<String> {
    if let KeystoreBody::EncryptedSeed(body) = &file.body {
        Some(body.checksum_sha256.clone())
    } else {
        None
    }
}

fn set_checksum(file: &mut KeystoreFile) -> Result<()> {
    let cs = compute_checksum(file)?;
    if let KeystoreBody::EncryptedSeed(body) = &mut file.body {
        body.checksum_sha256 = cs;
    }
    Ok(())
}

fn verify_checksum(file: &KeystoreFile) -> Result<bool> {
    let recomputed = compute_checksum(file)?;
    let stored = stored_checksum(file).unwrap_or_default();
    Ok(stored == recomputed)
}

/// Validate a keystore name (used as a file basename). Rejects empty
/// strings and any name containing path separators.
pub fn validate_name(name: &str) -> Result<()> {
    if name.is_empty() || name.contains('/') || name.contains('\\') || name == "." || name == ".." {
        return Err(Error::InvalidName(name.to_owned()));
    }
    Ok(())
}

/// Compute the on-disk path for a keystore named `name` inside `dir`.
/// `dir` must be the per-scope keystores directory (e.g.
/// `.moonproof/keystores/`).
pub fn keystore_path(dir: &Path, name: &str) -> Result<PathBuf> {
    validate_name(name)?;
    Ok(dir.join(format!("{name}.json")))
}

/// Atomically write `file` to `path`. Uses a tempfile in the same
/// directory + atomic rename, so a crashed write never produces a
/// partial keystore.
///
/// On POSIX the file mode is forced to 0600. On Windows the OS ACL
/// inheritance is left in place (parent dir is the access boundary).
pub fn write_atomic(path: &Path, file: &KeystoreFile) -> Result<()> {
    let dir = path
        .parent()
        .ok_or_else(|| Error::InvalidName(path.display().to_string()))?;
    std::fs::create_dir_all(dir)?;
    let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
    let bytes = serde_json::to_vec_pretty(file)?;
    tmp.write_all(&bytes)?;
    tmp.flush()?;

    // Force the tmp file's contents to disk before the rename. On
    // Android (and any abrupt process kill / power loss) the rename
    // would otherwise commit a directory entry that points at a
    // file whose data hasn't yet hit the storage device.
    tmp.as_file().sync_all()?;

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::Permissions::from_mode(0o600);
        std::fs::set_permissions(tmp.path(), mode)?;
    }

    tmp.persist(path).map_err(|e| Error::Io(e.error))?;

    // POSIX guarantees `rename` is atomic but the directory entry
    // update isn't durable until the parent dir is fsynced. Without
    // this, a crash between rename and the eventual dir flush would
    // leave the keystore "missing" on the next boot even though
    // the data file is intact.
    sync_directory(dir)?;
    Ok(())
}

/// Fsync the directory so the rename's directory-entry update is
/// durable. No-op + ignored on platforms where opening a directory
/// for read isn't supported (Windows).
#[allow(unused_variables)]
#[cfg_attr(not(unix), allow(clippy::unnecessary_wraps))]
fn sync_directory(dir: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        let f = std::fs::File::open(dir)?;
        f.sync_all()?;
    }
    Ok(())
}

/// Read a keystore file from `path`, parsing the envelope into a
/// strongly-typed [`KeystoreFile`].
pub fn read(path: &Path) -> Result<KeystoreFile> {
    let bytes = std::fs::read(path).map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            Error::NotFound {
                path: path.to_path_buf(),
            }
        } else {
            Error::Io(e)
        }
    })?;
    let file: KeystoreFile = serde_json::from_slice(&bytes)?;
    Ok(file)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::seed::generate;
    use rand::SeedableRng;

    fn fast_kdf(rng: &mut rand::rngs::StdRng) -> KdfParams {
        KdfParams::with_costs(rng, 1024, 1, 1)
    }

    fn build(name: &str) -> (KeystoreFile, Vec<u8>, Seed) {
        let mut rng = rand::rngs::StdRng::seed_from_u64(7);
        let (_phrase, seed) = generate(&mut rng, 24).unwrap();
        let pw = b"correct horse battery staple".to_vec();
        let now = Utc::now();
        let params = fast_kdf(&mut rng);
        let file = build_encrypted_seed_with_params(&mut rng, &pw, name, now, &seed, params, None)
            .unwrap();
        (file, pw, seed)
    }

    #[test]
    fn round_trip_encrypted_seed_recovers_plaintext() {
        let (file, pw, seed_orig) = build("dev");
        let seed_decrypted = unlock_encrypted_seed(&file, &pw).unwrap();
        seed_orig.expose(|a| seed_decrypted.expose(|b| assert_eq!(a.0, b.0)));
    }

    #[test]
    fn unlock_with_wrong_password_fails() {
        let (file, _pw, _seed) = build("dev");
        let r = unlock_encrypted_seed(&file, b"wrong");
        assert!(matches!(r, Err(Error::Decrypt)));
    }

    #[test]
    fn aad_tamper_via_renamed_file_fails_decryption() {
        // Simulate an attacker renaming the file out-of-band: change
        // `name` field while keeping the on-disk AAD untouched. The
        // recomputed AAD won't match → Decrypt error.
        let (mut file, pw, _seed) = build("dev");
        file.name = "evil".to_owned();
        let r = unlock_encrypted_seed(&file, &pw);
        assert!(matches!(r, Err(Error::Decrypt)));
    }

    #[test]
    fn aad_tamper_via_kdf_downgrade_fails_decryption() {
        // Simulate an attacker who tries to downgrade the KDF cost so
        // they can brute-force the password. The new cost flips the
        // AAD; recomputed AAD won't match → Decrypt error.
        let (mut file, pw, _seed) = build("dev");
        if let KeystoreBody::EncryptedSeed(body) = &mut file.body {
            body.kdf.params.m_kib = 8; // disastrous downgrade
            body.kdf.params.t = 1;
        }
        let r = unlock_encrypted_seed(&file, &pw);
        assert!(matches!(r, Err(Error::Decrypt)));
    }

    #[test]
    fn aad_tamper_via_created_at_change_fails_decryption() {
        let (mut file, pw, _seed) = build("dev");
        file.created_at += chrono::Duration::days(365);
        let r = unlock_encrypted_seed(&file, &pw);
        assert!(matches!(r, Err(Error::Decrypt)));
    }

    #[test]
    fn unsupported_version_rejected() {
        let (mut file, pw, _seed) = build("dev");
        file.version = 99;
        let r = unlock_encrypted_seed(&file, &pw);
        assert!(matches!(r, Err(Error::UnsupportedVersion(99))));
    }

    #[test]
    fn unsupported_kdf_rejected() {
        let (mut file, pw, _seed) = build("dev");
        if let KeystoreBody::EncryptedSeed(body) = &mut file.body {
            body.kdf.algorithm = "scrypt".to_owned();
        }
        let r = unlock_encrypted_seed(&file, &pw);
        assert!(matches!(r, Err(Error::UnsupportedKdf(_))));
    }

    #[test]
    fn write_atomic_then_read_round_trips() {
        let (file, _pw, _seed) = build("dev");
        let dir = tempfile::tempdir().unwrap();
        let path = keystore_path(dir.path(), "dev").unwrap();
        write_atomic(&path, &file).unwrap();
        let read_back = read(&path).unwrap();
        assert_eq!(file, read_back);
    }

    #[test]
    fn write_atomic_creates_0600_file_on_unix() {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let (file, _pw, _seed) = build("dev");
            let dir = tempfile::tempdir().unwrap();
            let path = keystore_path(dir.path(), "dev").unwrap();
            write_atomic(&path, &file).unwrap();
            let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }
    }

    #[test]
    fn verify_format_passes_on_fresh_file() {
        let (file, _pw, _seed) = build("dev");
        verify_format(&file).unwrap();
    }

    #[test]
    fn verify_format_catches_checksum_tamper() {
        let (mut file, _pw, _seed) = build("dev");
        if let KeystoreBody::EncryptedSeed(body) = &mut file.body {
            // Flip a hex char in the ciphertext without recomputing
            // the checksum — verify_format must catch it.
            let mut chars: Vec<char> = body.ciphertext_hex.chars().collect();
            chars[0] = if chars[0] == 'a' { 'b' } else { 'a' };
            body.ciphertext_hex = chars.into_iter().collect();
        }
        let r = verify_format(&file);
        assert!(matches!(r, Err(Error::ChecksumMismatch { .. })));
    }

    #[test]
    fn validate_name_rejects_path_separators() {
        assert!(validate_name("dev").is_ok());
        assert!(validate_name("alice").is_ok());
        assert!(validate_name("..").is_err());
        assert!(validate_name(".").is_err());
        assert!(validate_name("").is_err());
        assert!(validate_name("a/b").is_err());
        assert!(validate_name("a\\b").is_err());
    }

    #[test]
    fn hardware_ref_serialises_and_round_trips() {
        let file = KeystoreFile {
            version: KEYSTORE_VERSION,
            name: "alice".to_owned(),
            created_at: Utc::now(),
            body: KeystoreBody::HardwareRef(HardwareRef {
                device: HardwareDevice {
                    kind: "ledger".to_owned(),
                    derivation_path: "m/44'/2400'/0'/0/0".to_owned(),
                    expected_pubkey_hex: "deadbeef".to_owned(),
                },
            }),
        };
        let json = serde_json::to_string(&file).unwrap();
        let back: KeystoreFile = serde_json::from_str(&json).unwrap();
        assert_eq!(file, back);
        // Confirm the discriminator landed correctly.
        assert!(json.contains("\"kind\":\"hardware_ref\""));
        assert!(json.contains("\"derivation_path\":\"m/44'/2400'/0'/0/0\""));
    }

    #[test]
    fn read_missing_file_returns_not_found() {
        let dir = tempfile::tempdir().unwrap();
        let r = read(&dir.path().join("nope.json"));
        assert!(matches!(r, Err(Error::NotFound { .. })));
    }
}
