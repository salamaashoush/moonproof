//! sha256 + minisign signature verification helpers. Used by every
//! consumer of `tools/upstream-pins.toml` (`toolchain install`,
//! future `dev sync-schema`).

use anyhow::{Context, Result};
use sha2::{Digest, Sha256};

const MAINTAINER_PUBKEY: &str = include_str!("../../../../tools/moonproof-pubkey.pub");

/// Compute the SHA-256 hex of `bytes`.
pub fn sha256_hex(bytes: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(bytes);
    hex::encode(h.finalize())
}

/// Verify `bytes` against the expected hex sha256. Errors when the
/// expected value is empty (caller must treat that as
/// signature-skipped + log a warning).
pub fn verify_sha256(bytes: &[u8], expected_hex: &str) -> Result<()> {
    let actual = sha256_hex(bytes);
    if actual != expected_hex {
        anyhow::bail!(
            "sha256 mismatch — expected {expected_hex}, got {actual}; refusing to use \
             unverified artefact"
        );
    }
    Ok(())
}

/// Verify a minisign signature over `bytes` against the embedded
/// maintainer public key. The signature must be the base64 payload
/// from a `.minisig` file's `signature: ` line (no surrounding
/// whitespace, no header).
pub fn verify_minisign(bytes: &[u8], signature_b64: &str) -> Result<()> {
    let pubkey = minisign_verify::PublicKey::decode(MAINTAINER_PUBKEY.trim())
        .context("decoding embedded maintainer public key")?;
    let signature = minisign_verify::Signature::decode(signature_b64.trim())
        .context("decoding minisign signature")?;
    pubkey
        .verify(bytes, &signature, false)
        .context("minisign signature verification")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_matches_known_vector() {
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn sha256_round_trip_pass_and_fail() {
        let payload = b"hello";
        let good = sha256_hex(payload);
        assert!(verify_sha256(payload, &good).is_ok());
        assert!(verify_sha256(payload, "00".repeat(32).as_str()).is_err());
    }

    #[test]
    fn minisign_verifier_rejects_garbage_signature() {
        // The placeholder pubkey in tools/ is base64 zeros — even a
        // well-formed signature against a real key will fail
        // verification. We just confirm the verifier returns Err
        // rather than panicking on malformed input.
        let r = verify_minisign(b"payload", "not-a-valid-signature");
        assert!(r.is_err());
    }
}
