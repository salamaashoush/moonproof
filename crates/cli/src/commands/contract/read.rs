//! `moonproof contract read <name> <field>` — read a ledger field.

use std::path::Path;
use std::sync::Arc;

use anyhow::{anyhow, bail, Context, Result};
use midnight_base_crypto::hash::HashOutput;
use midnight_coin_structure::contract::ContractAddress;
use moonproof_codegen_core::load_typed_contract_ir;
use moonproof_host::ledger_readers as ledger_r;
use moonproof_runtime::ledger;
use moonproof_host::providers::{
    ErasedProviders, FileSystemZkConfigProvider, InMemoryPrivateStateProvider,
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
    let (field_index, storage_json) = typed
        .runtime_ir
        .ledger
        .iter()
        .enumerate()
        .find_map(|(i, f)| (f.name == args.field).then(|| (i, f.storage.clone())))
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
    let storage_kind = match &storage_json {
        serde_json::Value::Object(o) => o
            .get("storage")
            .and_then(|v| v.as_str())
            .map(str::to_owned)
            .unwrap_or_default(),
        serde_json::Value::String(s) => s.clone(),
        _ => String::new(),
    };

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

    let providers = ErasedProviders::builder()
        .private_state(private_state)
        .public_data(public_data)
        .zk_config(zk_config)
        .proof(proof)
        .wallet(wallet)
        .midnight(midnight)
        .build();

    // Dynamic CLI path: fetch raw atoms via runtime::ledger, then
    // project against the IR descriptor for display.  Per-contract
    // typed bindings (codegen-rust) walk atoms directly via
    // AtomCursor; CLI doesn't have those at hand, so it goes through
    // the descriptor-driven projector.
    let value: serde_json::Value = match storage_kind.as_str() {
        "Counter" => {
            let buf = ledger_r::read_counter_atoms(&providers, &address, field_index).await?;
            ledger::project_atoms_as_json(&buf, &counter_descriptor())?
        }
        "Cell" => {
            let descriptor = parse_descriptor(&storage_json, "type")?;
            let buf = ledger_r::read_cell_atoms(&providers, &address, field_index).await?;
            ledger::project_atoms_as_json(&buf, &descriptor)?
        }
        "Map" => {
            let key = parse_descriptor(&storage_json, "key")?;
            let val = parse_descriptor(&storage_json, "value")?;
            let entries = ledger_r::read_map_atoms(&providers, &address, field_index).await?;
            let mut obj = serde_json::Map::with_capacity(entries.len());
            for (k_buf, v_buf) in &entries {
                let k_json = ledger::project_atoms_as_json(k_buf, &key)?;
                let v_json = if v_buf.atoms.is_empty() {
                    serde_json::Value::Null
                } else {
                    ledger::project_atoms_as_json(v_buf, &val)?
                };
                let key_str = match k_json {
                    serde_json::Value::String(s) => s,
                    other => other.to_string(),
                };
                obj.insert(key_str, v_json);
            }
            serde_json::Value::Object(obj)
        }
        "Set" => {
            let descriptor = parse_descriptor(&storage_json, "type")?;
            let entries = ledger_r::read_set_atoms(&providers, &address, field_index).await?;
            let mut arr = Vec::with_capacity(entries.len());
            for buf in &entries {
                arr.push(ledger::project_atoms_as_json(buf, &descriptor)?);
            }
            serde_json::Value::Array(arr)
        }
        "List" => {
            let descriptor = parse_descriptor(&storage_json, "type")?;
            let entries = ledger_r::read_list_atoms(&providers, &address, field_index).await?;
            let mut arr = Vec::with_capacity(entries.len());
            for buf in &entries {
                if buf.atoms.is_empty() {
                    arr.push(serde_json::Value::Null);
                } else {
                    arr.push(ledger::project_atoms_as_json(buf, &descriptor)?);
                }
            }
            serde_json::Value::Array(arr)
        }
        "MerkleTree" => {
            let snap = ledger_r::read_merkle_tree_atoms(&providers, &address, field_index).await?;
            serde_json::json!({
                "root": hex::encode(&snap.root),
                "height": snap.height,
            })
        }
        "HistoricMerkleTree" => {
            let snap =
                ledger_r::read_historic_merkle_tree_atoms(&providers, &address, field_index).await?;
            serde_json::json!({
                "live": {
                    "root": hex::encode(&snap.live.root),
                    "height": snap.live.height,
                },
                "history": snap.history.iter().map(|s| serde_json::json!({
                    "root": hex::encode(&s.root),
                    "height": s.height,
                })).collect::<Vec<_>>(),
            })
        }
        other => bail!(
            "ledger storage `{other}` is not recognised by the IR-driven reader — \
             expected one of Counter / Cell / Map / Set / List / MerkleTree / \
             HistoricMerkleTree"
        ),
    };

    if args.json {
        println!(
            "{}",
            serde_json::json!({
                "name": args.name,
                "field": args.field,
                "storage": storage_kind,
                "value": value,
            })
        );
    } else if matches!(storage_kind.as_str(), "Counter") {
        println!("{}.{} = {}", args.name, args.field, value);
    } else {
        println!(
            "{}.{} ({}) = {}",
            args.name,
            args.field,
            storage_kind,
            serde_json::to_string_pretty(&value).unwrap_or_else(|_| value.to_string())
        );
    }
    Ok(())
}

fn counter_descriptor() -> moonproof_runtime_ir::ir::TypeDescriptor {
    moonproof_runtime_ir::ir::TypeDescriptor::Uint {
        maxval: moonproof_runtime_ir::ir::IntLit::from_u128(u128::from(u64::MAX)),
        alignment_bytes: None,
    }
}

fn parse_descriptor(
    storage: &serde_json::Value,
    field: &str,
) -> Result<moonproof_runtime_ir::ir::TypeDescriptor> {
    let raw = storage.get(field).ok_or_else(|| {
        anyhow!(
            "ledger storage shape missing `{field}` descriptor: {}",
            storage
        )
    })?;
    serde_json::from_value(raw.clone())
        .with_context(|| format!("parsing `{field}` descriptor from ledger storage shape"))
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

fn unused_proof_provider() -> Arc<dyn moonproof_host::providers::ProofProvider> {
    use moonproof_host::providers::{ProofProvider, ProveTxConfig};
    use moonproof_host::tx_phase::{ProvenTx, UnprovenTx};
    #[derive(Debug)]
    struct Stub;
    #[async_trait::async_trait]
    impl ProofProvider for Stub {
        async fn prove_tx(
            &self,
            _: UnprovenTx,
            _: &ProveTxConfig,
        ) -> moonproof_host::Result<ProvenTx> {
            Err(moonproof_host::ContractRuntimeError::Provider {
                provider: "read",
                message: "proof provider unused on the read path".into(),
            })
        }
    }
    Arc::new(Stub)
}

fn unused_wallet_provider() -> Arc<dyn moonproof_host::providers::WalletProvider> {
    use moonproof_host::providers::WalletProvider;
    use moonproof_host::tx_phase::{FinalizedTx, ProvenTx};
    use moonproof_host::types::{CoinPublicKey, EncPublicKey};
    #[derive(Debug)]
    struct Stub;
    #[async_trait::async_trait]
    impl WalletProvider for Stub {
        async fn balance_tx(
            &self,
            _: ProvenTx,
            _: Option<i64>,
        ) -> moonproof_host::Result<FinalizedTx> {
            Err(moonproof_host::ContractRuntimeError::Provider {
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

fn unused_midnight_provider() -> Arc<dyn moonproof_host::providers::MidnightProvider> {
    use moonproof_host::providers::MidnightProvider;
    use moonproof_host::tx_phase::FinalizedTx;
    use moonproof_host::types::TransactionId;
    #[derive(Debug)]
    struct Stub;
    #[async_trait::async_trait]
    impl MidnightProvider for Stub {
        async fn submit_tx(&self, _: FinalizedTx) -> moonproof_host::Result<TransactionId> {
            Err(moonproof_host::ContractRuntimeError::Provider {
                provider: "read",
                message: "midnight provider unused on the read path".into(),
            })
        }
    }
    Arc::new(Stub)
}
