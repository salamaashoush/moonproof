//! `moonproof tx <hash>` — fetch + decode a finalized transaction.

use anyhow::{anyhow, bail, Context, Result};
use moonproof_indexer_client::{HttpIndexerClient, IndexerError, PublicDataProvider, TransactionOffset};

use crate::cli::TxArgs;
use crate::config::resolver::resolve;
use crate::wallet::chain;

pub fn run(args: TxArgs) -> Result<()> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .context("building tokio runtime")?;
    rt.block_on(run_async(args))
}

async fn run_async(args: TxArgs) -> Result<()> {
    let cfg = resolve()?;
    let _ = cfg.merged.contracts; // silence unused
    let network = chain::resolve_network(args.network.as_deref())?;
    let client = HttpIndexerClient::new(&network.indexer_http)
        .map_err(|e| anyhow!("build indexer client: {e}"))?;

    let normalized = args.hash.trim_start_matches("0x").to_owned();

    let txs = client
        .transactions(TransactionOffset::Hash(normalized.clone()))
        .await
        .map_err(|e: IndexerError| anyhow!("indexer query failed: {e}"))?;

    if txs.is_empty() {
        bail!(
            "no transaction found at hash {} on network `{}`",
            args.hash,
            network.name
        );
    }
    let tx = &txs[0];

    if args.json {
        println!("{}", serde_json::to_string_pretty(tx)?);
        return Ok(());
    }

    println!("tx 0x{}", tx.hash);
    println!("  kind:             {:?}", tx.kind);
    println!("  block:            {} (hash 0x{})", tx.block.height, tx.block.hash);
    println!("  protocol_version: {}", tx.protocol_version);
    if let Some(reg) = &tx.regular {
        println!("  fee (dust):       {}", reg.fee);
        println!(
            "  zswap merkle:     root=0x{} indexes=[{}, {}]",
            reg.zswap_merkle_tree_root, reg.zswap_start_index, reg.zswap_end_index
        );
        if !reg.identifiers.is_empty() {
            println!("  identifiers:");
            for id in &reg.identifiers {
                println!("    - 0x{id}");
            }
        }
    }
    if !tx.dust_ledger_events.is_empty() {
        println!("  dust events ({}):", tx.dust_ledger_events.len());
        for ev in &tx.dust_ledger_events {
            println!("    {} id={} max_id={}", ev.kind, ev.id, ev.max_id);
        }
    }
    println!(
        "  raw bytes:        {} hex-char(s) (use --json to see full payload)",
        tx.raw.len()
    );
    Ok(())
}
