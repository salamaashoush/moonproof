//! `moonproof contract read <name> <field>` — read a ledger field.

use std::path::Path;
use std::sync::Arc;

use anyhow::{anyhow, bail, Context, Result};
use midnight_base_crypto::hash::HashOutput;
use midnight_coin_structure::contract::ContractAddress;
use moonproof_codegen_core::load_typed_contract_ir;
use moonproof_runtime::codegen_support;
use moonproof_runtime::providers::{
    ContractProviders, FileSystemZkConfigProvider, InMemoryPrivateStateProvider,
    IndexerPublicDataProvider,
};

use crate::cli::ContractReadArgs;
use crate::commands::deploy;
use crate::config::resolver::resolve;
use crate::wallet::chain;

pub fn run(args: ContractReadArgs) -> Result<()> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .context("building tokio runtime")?;
    rt.block_on(run_async(args))
}

async fn run_async(args: ContractReadArgs) -> Result<()> {
    let cfg = resolve()?;
    let project_root = cfg
        .project_path
        .as_ref()
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| std::env::current_dir().expect("current dir"));

    let section = cfg
        .merged
        .contracts
        .get(&args.name)
        .cloned()
        .ok_or_else(|| anyhow!("contract `{}` not in [contracts.*]", args.name))?;
    let contract_dir = deploy::contract_output_dir(&project_root, &args.name, &section);

    let network = chain::resolve_network(args.network.as_deref())?;

    // Resolve address.
    let address = match &args.address {
        Some(hex) => parse_address(hex)?,
        None => {
            let cache_path = deploy::deployment_cache_path(&project_root, &network.name);
            let cache = deploy::read_cache(&cache_path)?;
            let entry = cache.contracts.get(&args.name).ok_or_else(|| {
                anyhow!(
                    "no deployment for `{}` — pass --address or run `moonproof deploy {}`",
                    args.name,
                    args.name
                )
            })?;
            parse_address(&entry.address)?
        }
    };

    // Locate the field in the IR + identify its storage shape.
    let typed = load_typed_contract_ir(&args.name, &contract_dir)
        .with_context(|| format!("loading typed IR for `{}`", args.name))?;
    let (field_index, storage) = typed
        .runtime_ir
        .ledger
        .iter()
        .enumerate()
        .find_map(|(i, f)| {
            if f.name == args.field {
                let storage = match &f.storage {
                    serde_json::Value::Object(o) => o
                        .get("storage")
                        .and_then(|v| v.as_str())
                        .map(|s| s.to_owned()),
                    serde_json::Value::String(s) => Some(s.clone()),
                    _ => None,
                };
                Some((i, storage.unwrap_or_default()))
            } else {
                None
            }
        })
        .ok_or_else(|| {
            anyhow!(
                "ledger field `{}` not found on contract `{}` (have: {})",
                args.field,
                args.name,
                typed
                    .runtime_ir
                    .ledger
                    .iter()
                    .map(|f| f.name.as_str())
                    .collect::<Vec<_>>()
                    .join(", "),
            )
        })?;

    // Read-only providers — no signing key needed.
    let private_state = Arc::new(InMemoryPrivateStateProvider::new());
    let public_data = Arc::new(
        IndexerPublicDataProvider::new(&network.indexer_http)
            .map_err(|e| anyhow!("build IndexerPublicDataProvider: {e}"))?,
    );
    let zk_config = Arc::new(FileSystemZkConfigProvider::new(contract_dir.clone()));
    // The ledger reader only needs public_data; fill the rest with
    // dummies via Arc::clone of public_data on the wallet/midnight
    // slots (they are unused on the read path).
    let proof = unused_proof_provider();
    let wallet = unused_wallet_provider();
    let midnight = unused_midnight_provider();

    let providers = ContractProviders::new(
        private_state,
        public_data,
        zk_config,
        proof,
        wallet,
        midnight,
    );

    match storage.as_str() {
        "Counter" => {
            let value =
                codegen_support::read_counter_field(&providers, &address, field_index).await?;
            if args.json {
                println!(
                    "{}",
                    serde_json::json!({
                        "name": args.name,
                        "field": args.field,
                        "storage": "Counter",
                        "value": value,
                    })
                );
            } else {
                println!("{}.{} = {value}", args.name, args.field);
            }
            Ok(())
        }
        other => bail!(
            "ledger storage `{other}` not yet typed by `moonproof contract read` — \
             only Counter is wired today"
        ),
    }
}

fn parse_address(s: &str) -> Result<ContractAddress> {
    let trimmed = s.trim_start_matches("0x");
    let bytes =
        hex::decode(trimmed).with_context(|| format!("contract address is not valid hex: {s}"))?;
    let arr: [u8; 32] = bytes
        .as_slice()
        .try_into()
        .map_err(|_| anyhow!("contract address must be 32 bytes; got {}", bytes.len()))?;
    Ok(ContractAddress(HashOutput(arr)))
}

// The read path doesn't sign / submit — we satisfy the
// ContractProviders trait bounds with bail-on-call stubs.

fn unused_proof_provider() -> Arc<dyn moonproof_runtime::providers::ProofProvider> {
    use moonproof_runtime::providers::{ProofProvider, ProveTxConfig};
    #[derive(Debug)]
    struct Stub;
    #[async_trait::async_trait]
    impl ProofProvider for Stub {
        async fn prove_tx(
            &self,
            _: Vec<u8>,
            _: &ProveTxConfig,
        ) -> moonproof_runtime::Result<Vec<u8>> {
            Err(moonproof_runtime::ContractRuntimeError::Provider {
                provider: "read",
                message: "proof provider unused on the read path".into(),
            })
        }
    }
    Arc::new(Stub)
}

fn unused_wallet_provider() -> Arc<dyn moonproof_runtime::providers::WalletProvider> {
    use moonproof_runtime::providers::WalletProvider;
    use moonproof_runtime::types::{CoinPublicKey, EncPublicKey};
    #[derive(Debug)]
    struct Stub;
    #[async_trait::async_trait]
    impl WalletProvider for Stub {
        async fn balance_tx(
            &self,
            _: Vec<u8>,
            _: Option<i64>,
        ) -> moonproof_runtime::Result<Vec<u8>> {
            Err(moonproof_runtime::ContractRuntimeError::Provider {
                provider: "read",
                message: "wallet provider unused on the read path".into(),
            })
        }
        fn coin_public_key(&self) -> CoinPublicKey {
            CoinPublicKey([0u8; 32])
        }
        fn encryption_public_key(&self) -> EncPublicKey {
            EncPublicKey([0u8; 32])
        }
    }
    Arc::new(Stub)
}

fn unused_midnight_provider() -> Arc<dyn moonproof_runtime::providers::MidnightProvider> {
    use moonproof_runtime::providers::MidnightProvider;
    use moonproof_runtime::types::TransactionId;
    #[derive(Debug)]
    struct Stub;
    #[async_trait::async_trait]
    impl MidnightProvider for Stub {
        async fn submit_tx(&self, _: Vec<u8>) -> moonproof_runtime::Result<TransactionId> {
            Err(moonproof_runtime::ContractRuntimeError::Provider {
                provider: "read",
                message: "midnight provider unused on the read path".into(),
            })
        }
    }
    Arc::new(Stub)
}
