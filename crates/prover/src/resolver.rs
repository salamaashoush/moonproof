//! Built-in key resolvers for ZSwap and Dust circuits.
//!
//! Matches the official proof server's key resolution behavior:
//! - ZSwap keys: `midnight/zswap/spend`, `midnight/zswap/output`, `midnight/zswap/sign`
//! - Dust keys: `midnight/dust/spend`
//!
//! Key files are loaded from `MidnightDataProvider` (downloaded from S3 on demand).
//! Uses `ZSWAP_EXPECTED_FILES` and `DUST_EXPECTED_FILES` for artifact registration,
//! matching exactly how the official proof server resolves these keys.

use std::io::Read;

use midnight_base_crypto::data_provider::{FetchMode, MidnightDataProvider, OutputMode};
use midnight_ledger::dust::DUST_EXPECTED_FILES;
use midnight_transient_crypto::proofs::{KeyLocation, ProvingKeyMaterial, Resolver};
use midnight_zswap::ZSWAP_EXPECTED_FILES;
use tracing::debug;

/// Resolver that handles built-in ZSwap and Dust key locations.
///
/// Creates dedicated `MidnightDataProvider` instances with the correct
/// expected file registrations, matching the official proof server setup.
pub struct BuiltinResolver {
    zswap_provider: MidnightDataProvider,
    dust_provider: MidnightDataProvider,
}

impl BuiltinResolver {
    pub fn new() -> std::io::Result<Self> {
        let zswap_provider = MidnightDataProvider::new(
            FetchMode::OnDemand,
            OutputMode::Log,
            ZSWAP_EXPECTED_FILES.to_vec(),
        )
        .map_err(|e| {
            std::io::Error::new(
                std::io::ErrorKind::Other,
                format!("Failed to init ZSwap data provider: {e}"),
            )
        })?;

        let dust_provider = MidnightDataProvider::new(
            FetchMode::OnDemand,
            OutputMode::Log,
            DUST_EXPECTED_FILES.to_vec(),
        )
        .map_err(|e| {
            std::io::Error::new(
                std::io::ErrorKind::Other,
                format!("Failed to init Dust data provider: {e}"),
            )
        })?;

        Ok(Self {
            zswap_provider,
            dust_provider,
        })
    }

    /// Resolve a key location to its file root and the appropriate data provider.
    fn resolve_location(&self, key_location: &str) -> Option<(&str, &MidnightDataProvider)> {
        match key_location {
            "midnight/zswap/spend" => Some(("zswap/9/spend", &self.zswap_provider)),
            "midnight/zswap/output" => Some(("zswap/9/output", &self.zswap_provider)),
            "midnight/zswap/sign" => Some(("zswap/9/sign", &self.zswap_provider)),
            "midnight/dust/spend" => Some(("dust/9/spend", &self.dust_provider)),
            _ => None,
        }
    }

    async fn resolve_builtin(
        provider: &MidnightDataProvider,
        file_root: &str,
    ) -> std::io::Result<ProvingKeyMaterial> {
        fn read_to_vec(mut reader: impl Read) -> std::io::Result<Vec<u8>> {
            let mut buf = Vec::new();
            reader.read_to_end(&mut buf)?;
            Ok(buf)
        }

        let prover_key = read_to_vec(
            provider
                .get_file(
                    &format!("{file_root}.prover"),
                    &format!("failed to find built-in prover key {file_root}.prover"),
                )
                .await?,
        )?;

        let verifier_key = read_to_vec(
            provider
                .get_file(
                    &format!("{file_root}.verifier"),
                    &format!(
                        "failed to find built-in verifier key {file_root}.verifier"
                    ),
                )
                .await?,
        )?;

        let ir_source = read_to_vec(
            provider
                .get_file(
                    &format!("{file_root}.bzkir"),
                    &format!("failed to find built-in IR {file_root}.bzkir"),
                )
                .await?,
        )?;

        debug!(
            file_root,
            prover_key_len = prover_key.len(),
            verifier_key_len = verifier_key.len(),
            ir_source_len = ir_source.len(),
            "Resolved built-in key material"
        );

        Ok(ProvingKeyMaterial {
            prover_key,
            verifier_key,
            ir_source,
        })
    }
}

impl Resolver for BuiltinResolver {
    async fn resolve_key(
        &self,
        key: KeyLocation,
    ) -> std::io::Result<Option<ProvingKeyMaterial>> {
        if let Some((file_root, provider)) = self.resolve_location(&key.0) {
            debug!(key_location = %key.0, file_root, "Resolving built-in key");
            Ok(Some(Self::resolve_builtin(provider, file_root).await?))
        } else {
            Ok(None)
        }
    }
}
