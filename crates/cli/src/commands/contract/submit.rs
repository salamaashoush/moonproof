//! `moonproof contract submit <file>` — submit a pre-built tx.
//!
//! Closes the offline-build loop opened by `contract call --emit-*`.
//! Inputs are the same tagged-serialized blobs `--emit-proven-tx`
//! and `--emit-tx` produce, so the typical workflow is:
//!
//! ```text
//! # machine A (no chain, no prover) — author the tx
//! moonproof contract call counter increment \
//!     --emit-unproven-tx ut.bin --no-submit
//!
//! # machine B (prover) — turn unproven into proven
//! moonproof prove tx --in ut.bin --out pt.bin
//!
//! # machine C (chain access) — submit
//! moonproof contract submit pt.bin --stage proven --wallet submitter
//! ```

use std::io::Read;
use std::path::Path;

use anyhow::{anyhow, Context, Result};
use moonproof_contracts::providers::{HasMidnight, HasPublicData, HasWallet};
use moonproof_contracts::tx_phase::{FinalizedTx, ProvenTx};

use crate::cli::{ContractSubmitArgs, SubmitStage};
use crate::commands::deploy;
use crate::config::resolver::resolve;
use crate::wallet::{chain, unlock as ks_unlock};

pub fn run(args: ContractSubmitArgs) -> Result<()> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .context("building tokio runtime")?;
    rt.block_on(run_async(args))
}

async fn run_async(args: ContractSubmitArgs) -> Result<()> {
    let cfg = resolve()?;
    let project_root = cfg
        .project_path
        .as_ref()
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| std::env::current_dir().expect("current dir"));

    let bytes = read_input(&args.file).with_context(|| format!("read tx file `{}`", args.file))?;

    // Resolve network + wallet session. The wallet is needed for
    // --stage proven (balancing). For --stage finalized any keystore
    // works (or none, if a default is configured); we keep the unlock
    // pattern uniform with the rest of the contract subcommands.
    let network = chain::resolve_network(args.network.as_deref())?;
    moonproof_session::wallet::confirm::confirm_irreversible_op(
        &network,
        "submit raw transaction on mainnet",
    )?;
    let ks_name = deploy::resolve_keystore_name(&cfg, args.keystore.as_deref())?;
    let unlocked = ks_unlock::unlock_keystore(&ks_name, false)?;
    let wallet =
        ks_unlock::with_seed_bytes(&unlocked, |seed| chain::derive_wallet(seed, &network))?;
    let node = chain::connect_node(&network).await?;
    let session = chain::WalletSession {
        network: network.clone(),
        wallet,
        node,
    };

    // Provider stack — reused from `contract call`'s setup. The
    // contract-dir argument is irrelevant here (no codegen lookup) so
    // we point it at the project root.
    let providers = deploy::build_providers(
        &session,
        &project_root,
        &project_root,
        cfg.merged.private_state.as_ref(),
    )?;

    let finalized_tx = match args.stage {
        SubmitStage::Finalized => FinalizedTx::from_tagged_bytes(&bytes)
            .map_err(|e| anyhow!("decode FinalizedTx from `{}`: {e}", args.file))?,
        SubmitStage::Proven => {
            let proven = ProvenTx::from_tagged_bytes(&bytes)
                .map_err(|e| anyhow!("decode ProvenTx from `{}`: {e}", args.file))?;
            providers
                .wallet()
                .balance_tx(proven, None)
                .await
                .with_context(|| "fee-balance proven tx")?
        }
    };

    let tx_id = providers
        .midnight()
        .submit_tx(finalized_tx)
        .await
        .with_context(|| "submit_tx")?;
    let finalized = providers
        .public_data()
        .watch_for_tx_data(&tx_id)
        .await
        .with_context(|| "watch_for_tx_data")?;

    let tx_hash = finalized.tx_hash.0.clone();
    let block_height = finalized.block_height;
    if crate::output::is_json(args.json) {
        println!(
            "{}",
            serde_json::json!({
                "stage": match args.stage {
                    SubmitStage::Proven => "proven",
                    SubmitStage::Finalized => "finalized",
                },
                "tx_hash": tx_hash,
                "block_height": block_height,
                "network": session.network.name,
            })
        );
    } else {
        println!(
            "submitted ({}): tx 0x{} (block {})",
            match args.stage {
                SubmitStage::Proven => "proven → balanced → submitted",
                SubmitStage::Finalized => "finalized → submitted",
            },
            tx_hash.trim_start_matches("0x"),
            block_height,
        );
    }
    Ok(())
}

fn read_input(path: &str) -> Result<Vec<u8>> {
    if path == "-" {
        let mut buf = Vec::new();
        std::io::stdin()
            .read_to_end(&mut buf)
            .context("read stdin")?;
        return Ok(buf);
    }
    std::fs::read(Path::new(path)).with_context(|| format!("read {path}"))
}
