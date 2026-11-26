//! Built-in key resolvers for `ZSwap` and Dust circuits.
//!
//! Matches the official proof server's key resolution behavior:
//! - `ZSwap` keys: `midnight/zswap/spend`, `midnight/zswap/output`, `midnight/zswap/sign`
//! - Dust keys: `midnight/dust/spend`
//!
//! Key files are loaded from `MidnightDataProvider` (downloaded from S3 on demand).
//! Uses `ZSWAP_EXPECTED_FILES` and `DUST_EXPECTED_FILES` for artifact registration,
//! matching exactly how the official proof server resolves these keys.

use std::io::Read;

use moonproof_ledger::base_crypto::data_provider::{FetchMode, MidnightDataProvider, OutputMode};
use moonproof_ledger::ledger::dust::DUST_EXPECTED_FILES;
use moonproof_ledger::transient_crypto::proofs::{KeyLocation, ProvingKeyMaterial, Resolver};
use moonproof_ledger::zswap::ZSWAP_EXPECTED_FILES;
use tracing::debug;

/// Resolver that handles built-in `ZSwap` and Dust key locations.
///
/// Creates dedicated `MidnightDataProvider` instances with the correct
/// expected file registrations, matching the official proof server setup.
pub struct BuiltinResolver {
    zswap_provider: MidnightDataProvider,
    dust_provider: MidnightDataProvider,
    /// `KeyLocation` → artifact root, e.g.
    /// `midnight/dust/spend` → `dust/10/spend`.
    roots: Vec<(&'static str, String)>,
}

/// The artifact root for `circuit` within `expected`, e.g. `spend` in
/// `DUST_EXPECTED_FILES` → `dust/<v>/spend`.
///
/// The ledger builds these paths as `<kind>/<ledger-static version>/<file>`,
/// and that version moves between generations — ledger 8 and ledger 9 do
/// not agree on it. Reading the root back out of the very table the
/// provider was registered with keeps the two in step by construction,
/// where hard-coding the version silently resolves nothing on whichever
/// generation it was not written for.
fn artifact_root(expected: &[(&'static str, [u8; 32], &str)], circuit: &str) -> Option<String> {
    let suffix = format!("/{circuit}.prover");
    expected
        .iter()
        .find_map(|(path, _, _)| path.strip_suffix(".prover").filter(|_| path.ends_with(&suffix)))
        .map(str::to_owned)
}

impl BuiltinResolver {
    pub fn new() -> std::io::Result<Self> {
        let zswap_provider = MidnightDataProvider::new(
            FetchMode::OnDemand,
            OutputMode::Log,
            ZSWAP_EXPECTED_FILES.to_vec(),
        )
        .map_err(|e| {
            std::io::Error::other(
                format!("Failed to init ZSwap data provider: {e}"),
            )
        })?;

        let dust_provider = MidnightDataProvider::new(
            FetchMode::OnDemand,
            OutputMode::Log,
            DUST_EXPECTED_FILES.to_vec(),
        )
        .map_err(|e| {
            std::io::Error::other(
                format!("Failed to init Dust data provider: {e}"),
            )
        })?;

        let mut roots = Vec::with_capacity(4);
        for circuit in ["spend", "output", "sign"] {
            if let Some(root) = artifact_root(ZSWAP_EXPECTED_FILES, circuit) {
                roots.push((
                    match circuit {
                        "spend" => "midnight/zswap/spend",
                        "output" => "midnight/zswap/output",
                        _ => "midnight/zswap/sign",
                    },
                    root,
                ));
            }
        }
        if let Some(root) = artifact_root(DUST_EXPECTED_FILES, "spend") {
            roots.push(("midnight/dust/spend", root));
        }

        Ok(Self {
            zswap_provider,
            dust_provider,
            roots,
        })
    }

    /// Resolve a key location to its file root and the appropriate data provider.
    fn resolve_location(&self, key_location: &str) -> Option<(&str, &MidnightDataProvider)> {
        let root = self
            .roots
            .iter()
            .find_map(|(loc, root)| (*loc == key_location).then_some(root.as_str()))?;
        let provider = if key_location == "midnight/dust/spend" {
            &self.dust_provider
        } else {
            &self.zswap_provider
        };
        Some((root, provider))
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
                    &format!("failed to find built-in verifier key {file_root}.verifier"),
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
    async fn resolve_key(&self, key: KeyLocation) -> std::io::Result<Option<ProvingKeyMaterial>> {
        if let Some((file_root, provider)) = self.resolve_location(&key.0) {
            debug!(key_location = %key.0, file_root, "Resolving built-in key");
            Ok(Some(Self::resolve_builtin(provider, file_root).await?))
        } else {
            Ok(None)
        }
    }
}
