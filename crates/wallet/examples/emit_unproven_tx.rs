//! Emit a tagged-serialized unproven transfer transaction as hex, for
//! exercising the `moonproof tx balance|prove|submit|send` CLI verbs
//! against a live network.
//!
//! Builds a self-transfer of `AMOUNT` native units via the wallet
//! facade — the exact `UnprovenTransaction` shape those verbs consume.
//!
//! Env:
//!   `SEED_HEX`   64-byte BIP39 seed, hex (from `moonproof wallet export-seed`)
//!   AMOUNT     native units to self-send (default 1)
//!   STAGE      `unsigned` (default) — `pay_fees=false`, unsigned. Feed to
//!              `tx send` (which balances + signs) or `tx balance`.
//!              `signed-balanced` — dust-balanced + signed. Feed to
//!              `tx prove`.
//!   `INDEXER_HTTP` / `NODE_WS` — override the preview defaults.
//!
//! Hex goes to stdout; progress to stderr.

use moonproof_wallet::session::{
    connect_node, derive_wallet, network_id_for_chain_kind, sync_wallet_fresh, ttl_from,
    NetworkConfig, WalletSession,
};
use moonproof_wallet::{
    balance_dust_fee, build_combined_outputs, build_facade_transfer_recipe, sign_recipe, FeeContext,
    TransferOptions, TransferSigningKeys, UnprovenTransactionRecipe,
};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let seed_hex = std::env::var("SEED_HEX").map_err(|_| anyhow::anyhow!("set SEED_HEX"))?;
    let amount: u128 = std::env::var("AMOUNT")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(1);
    let stage = std::env::var("STAGE").unwrap_or_else(|_| "unsigned".to_owned());
    let indexer_http = std::env::var("INDEXER_HTTP")
        .unwrap_or_else(|_| "https://indexer.preview.midnight.network/api/v4/graphql".to_owned());
    let node_ws = std::env::var("NODE_WS")
        .unwrap_or_else(|_| "wss://rpc.preview.midnight.network".to_owned());

    let network = NetworkConfig {
        name: "preview".to_owned(),
        indexer_http,
        node_ws,
        proof_server_url: None,
        proof_server_remote_url: None,
        network_id: network_id_for_chain_kind("preview", "preview"),
        chain_kind: "preview".to_owned(),
    };

    let seed = hex::decode(seed_hex.trim().trim_start_matches("0x"))?;
    let wallet = derive_wallet(&seed, &network)?;
    let node = connect_node(&network).await?;
    let session = WalletSession {
        network,
        wallet,
        node,
    };
    eprintln!("syncing {} ...", session.wallet.bech32_address);
    let synced = sync_wallet_fresh(&session).await?;

    // Self-transfer so the funds stay put.
    let recipient = session.wallet.bech32_address.clone();
    let outputs = build_combined_outputs(&recipient, amount, "NIGHT")?;

    let zswap = session.wallet.zswap_secret_keys();
    let dust_sk = session.wallet.dust_secret_key();
    let keys = TransferSigningKeys {
        shielded_secret_keys: &zswap,
        dust_secret_key: &dust_sk,
        night_signing_key: &session.wallet.signing_key,
        night_verifying_key: &session.wallet.verifying_key,
        sender_owner: session.wallet.owner_bytes(),
    };
    let block_ts = synced.chain_tip_ts();
    let options = TransferOptions {
        ttl: ttl_from(block_ts),
        current_time: block_ts,
        pay_fees: false,
    };

    let mut rng = rand::rngs::OsRng;
    let (recipe, _) =
        build_facade_transfer_recipe(&mut rng, synced.clone(), &outputs, &keys, &options)?;

    let tx = match stage.as_str() {
        "unsigned" => recipe.transaction,
        "signed-balanced" => {
            let network_label = session.network.network_id.as_str().to_owned();
            let (_dust, balanced) = balance_dust_fee(
                &mut rng,
                synced.dust.clone(),
                &dust_sk,
                &recipe.transaction,
                &FeeContext {
                    current_time: block_ts,
                    ttl: ttl_from(block_ts),
                    network_id: &network_label,
                    ledger_parameters: synced.ledger_parameters(),
                },
            )?;
            let signed = sign_recipe(
                UnprovenTransactionRecipe {
                    transaction: balanced,
                },
                &session.wallet.signing_key,
                &mut rng,
            )?;
            signed.transaction
        }
        other => anyhow::bail!("unknown STAGE `{other}` (unsigned | signed-balanced)"),
    };

    let mut out = Vec::with_capacity(8192);
    moonproof_ledger::serialize::tagged_serialize(&tx, &mut out)?;
    eprintln!("emitted {} ({} bytes)", stage, out.len());
    println!("{}", hex::encode(out));
    Ok(())
}
