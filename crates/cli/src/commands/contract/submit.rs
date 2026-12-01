//! Fee-balance and submit a tagged-serialized `ProvenTx` (invoked by
//! `moonproof tx submit --stage proven`).

use anyhow::{anyhow, Context, Result};
use moonproof_contracts::providers::{HasMidnight, HasPublicData, HasWallet};
use moonproof_contracts::tx_phase::ProvenTx;

use crate::commands::deploy;
use crate::config::resolver::resolve;
use crate::wallet::{chain, unlock as ks_unlock};

pub(crate) async fn submit_proven_bytes(
    bytes: Vec<u8>,
    network_override: Option<&str>,
    wallet_override: Option<&str>,
    no_keychain: bool,
) -> Result<()> {
    let cfg = resolve()?;
    let project_root = cfg.project_root()?;

    let network = chain::resolve_network(network_override)?;
    moonproof_session::wallet::confirm::confirm_irreversible_op(
        &network,
        "submit raw transaction on mainnet",
    )?;
    let ks_name = deploy::resolve_keystore_name(&cfg, wallet_override)?;
    let unlocked = ks_unlock::unlock_keystore(&ks_name, no_keychain)?;
    let wallet =
        ks_unlock::with_seed_bytes(&unlocked, |seed| chain::derive_wallet(seed, &network))?;
    let node = chain::connect_node(&network).await?;
    let session = chain::WalletSession {
        network: network.clone(),
        wallet,
        node,
    };

    let providers = deploy::build_providers(
        &session,
        &project_root,
        &project_root,
        cfg.merged.private_state.as_ref(),
    )?;

    let proven = ProvenTx::from_tagged_bytes(&bytes)
        .map_err(|e| anyhow!("decode ProvenTx: {e}"))?;
    let finalized_tx = providers
        .wallet()
        .balance_tx(proven, None)
        .await
        .with_context(|| "fee-balance proven tx")?;

    let tx_id = providers
        .midnight()
        .submit_tx(finalized_tx)
        .await
        .context("submit transaction")?;

    let tx_data = providers
        .public_data()
        .watch_for_tx_data(&tx_id)
        .await
        .context("wait for transaction finalization")?;

    if crate::output::is_json(false) {
        crate::output::print_json(&serde_json::json!({
            "tx_hash": tx_data.tx_hash.0,
            "block_height": tx_data.block_height,
            "status": format!("{:?}", tx_data.status),
            "network": network.name,
        }))?;
    } else {
        crate::output::success(&format!(
            "submitted tx {} {}",
            crate::output::style::hash(&tx_data.tx_hash.0),
            crate::output::style::dim(&format!(
                "(block {}, status {:?}, network {})",
                tx_data.block_height, tx_data.status, network.name
            ))
        ));
    }
    Ok(())
}
