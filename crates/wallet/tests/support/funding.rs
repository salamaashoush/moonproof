//! Fresh, funded wallets for live tests, so a test spends its own coins
//! and Dust rather than the genesis wallet's, which every test run on
//! the harness shares.
//!
//! The genesis wallet pays NIGHT and shielded tokens to fresh wallets
//! in one transfer; each recipient that needs to pay fees then
//! registers its NIGHT for Dust generation and waits for Dust to
//! accrue, as `moonproof faucet` does.

use std::time::Duration as StdDuration;

use anyhow::{anyhow, bail, Context, Result};
use moonproof_ledger::coin_structure::coin::ShieldedTokenType;
use moonproof_ledger::ledger::dust::DustPublicKey;
use moonproof_node_client::SubmissionStage;
use moonproof_wallet::session::{
    submit_signed_recipe, sync_wallet_fresh, sync_wallet_resumable, ttl_from,
    wait_for_dust_balance, wait_for_native_balance, WalletSession, WalletSessionBuilder,
};
use moonproof_wallet::shielded::{own_shielded_address, wallet_balance, ShieldedState};
use moonproof_wallet::{
    build_facade_transfer_recipe, build_registration_recipe, CombinedTokenTransfer, FacadeState,
    RegistrationParams, ShieldedTokenTransfer, TokenType, TransferOptions, TransferSigningKeys,
    UnshieldedTokenTransfer, Wallet,
};
use rand::RngCore;

/// How often a genesis submission is retried when another run on the
/// harness spent the same Dust first (`DustDoubleSpend`, 196).
const SUBMIT_ATTEMPTS: u32 = 5;
const SUBMIT_BACKOFF: StdDuration = StdDuration::from_secs(6);
const SHIELDED_WAIT: StdDuration = StdDuration::from_secs(180);
/// Every sync opens a shielded subscription, and the indexer allows a
/// viewing session ten a minute.
pub const SYNC_INTERVAL: StdDuration = StdDuration::from_secs(7);

/// What one fresh wallet receives from the genesis wallet.
pub struct Grant {
    pub night: u128,
    pub shielded: Option<(ShieldedTokenType, u128)>,
    /// Register the NIGHT for Dust generation and wait for Dust, so the
    /// wallet can pay fees.
    pub dust: bool,
}

/// The genesis wallet's session on the local harness.
pub async fn genesis_session() -> Result<WalletSession> {
    WalletSessionBuilder::new()
        .network_preset("localdev")?
        .genesis_test_wallet()
        .build()
        .await
}

/// The shielded token the genesis wallet holds most of, and how much.
pub async fn genesis_shielded_token(genesis: &WalletSession) -> Result<(ShieldedTokenType, u128)> {
    let synced = Box::pin(sync_wallet_fresh(genesis)).await?;
    wallet_balance(&synced.shielded, &genesis.wallet.zswap_secret_keys())
        .into_iter()
        .map(|(token, summary)| (token, summary.available))
        .max_by_key(|(_, available)| *available)
        .ok_or_else(|| anyhow!("the genesis wallet holds no shielded tokens"))
}

/// A session for a wallet derived from a random seed, on `genesis`'s
/// network and node.
pub fn fresh_session(genesis: &WalletSession) -> Result<WalletSession> {
    let mut seed = [0u8; 32];
    rand::rngs::OsRng.fill_bytes(&mut seed);
    let wallet = Wallet::from_seed(&seed, genesis.network.network_id.clone())?;
    Ok(WalletSession {
        network: genesis.network.clone(),
        wallet,
        node: genesis.node.clone(),
    })
}

/// Pay every grant from the genesis wallet in one transaction, then wait
/// until each recipient holds what it was granted, with Dust accruing
/// where asked.
pub async fn fund(genesis: &WalletSession, grants: &[(&WalletSession, Grant)]) -> Result<()> {
    let mut outputs = Vec::new();
    for (recipient, grant) in grants {
        outputs.push(CombinedTokenTransfer::Unshielded(vec![
            UnshieldedTokenTransfer {
                token_type: TokenType::new("native"),
                recipient: recipient.wallet.owner_bytes(),
                amount: grant.night,
            },
        ]));
        if let Some((token_type, amount)) = grant.shielded {
            let state = ShieldedState::init_empty(
                &recipient.wallet.zswap_secret_keys(),
                recipient.wallet.network.clone(),
            );
            outputs.push(CombinedTokenTransfer::Shielded(vec![
                ShieldedTokenTransfer {
                    token_type,
                    recipient: own_shielded_address(&state)?,
                    amount,
                },
            ]));
        }
    }
    submit_with_retries(genesis, |synced| {
        let zswap = genesis.wallet.zswap_secret_keys();
        let dust = genesis.wallet.dust_secret_key();
        let keys = TransferSigningKeys {
            shielded_secret_keys: &zswap,
            dust_secret_key: &dust,
            night_signing_key: &genesis.wallet.signing_key,
            night_verifying_key: &genesis.wallet.verifying_key,
            sender_owner: genesis.wallet.owner_bytes(),
        };
        let now = synced.chain_tip_ts();
        let options = TransferOptions {
            ttl: ttl_from(now),
            current_time: now,
            pay_fees: true,
        };
        build_facade_transfer_recipe(&mut rand::rngs::OsRng, synced, &outputs, &keys, &options)
            .map(|(recipe, _)| recipe)
            .map_err(anyhow::Error::new)
    })
    .await
    .context("fund fresh wallets from genesis")?;

    for (recipient, grant) in grants {
        let synced = wait_for_native_balance(recipient, grant.night).await?;
        if let Some((token_type, amount)) = grant.shielded {
            wait_for_shielded(recipient, synced, token_type, amount).await?;
        }
        if grant.dust {
            register_dust(recipient).await?;
        }
    }
    Ok(())
}

async fn wait_for_shielded(
    session: &WalletSession,
    mut synced: FacadeState,
    token_type: ShieldedTokenType,
    amount: u128,
) -> Result<()> {
    let deadline = tokio::time::Instant::now() + SHIELDED_WAIT;
    loop {
        let held = wallet_balance(&synced.shielded, &session.wallet.zswap_secret_keys())
            .get(&token_type)
            .map_or(0, |summary| summary.available);
        if held >= amount {
            return Ok(());
        }
        if tokio::time::Instant::now() >= deadline {
            bail!(
                "the granted shielded tokens never reached {}",
                session.wallet.bech32_address
            );
        }
        tokio::time::sleep(SYNC_INTERVAL).await;
        synced = Box::pin(sync_wallet_resumable(session, Some(synced))).await?;
    }
}

/// Register `session`'s NIGHT for Dust generation and wait for Dust.
async fn register_dust(session: &WalletSession) -> Result<()> {
    let dust_receiver = DustPublicKey::from(session.wallet.dust_secret_key());
    submit_with_retries(session, |synced| {
        let utxos: Vec<_> = synced
            .unshielded
            .available()
            .filter(|u| !u.meta.registered_for_dust_generation)
            .cloned()
            .collect();
        let now = synced.chain_tip_ts();
        let params = RegistrationParams {
            night_signing_key: &session.wallet.signing_key,
            night_verifying_key: &session.wallet.verifying_key,
            dust_secret_key: None,
            ttl: ttl_from(now),
            current_time: now,
        };
        build_registration_recipe(
            &mut rand::rngs::OsRng,
            synced,
            &utxos,
            dust_receiver,
            &params,
        )
        .map(|(signed, _)| signed.recipe)
        .map_err(anyhow::Error::new)
    })
    .await
    .context("register the fresh wallet's NIGHT for Dust")?;
    wait_for_dust_balance(session, 1).await?;
    Ok(())
}

/// Build against a fresh sync and submit, retrying a refusal: Dust
/// another run spent first (196), a UTXO another run spent first
/// (195), or a registration whose Dust does not cover its fee yet.
async fn submit_with_retries<F>(session: &WalletSession, build: F) -> Result<()>
where
    F: Fn(FacadeState) -> Result<moonproof_wallet::UnprovenTransactionRecipe>,
{
    let mut last = None;
    for attempt in 1..=SUBMIT_ATTEMPTS {
        let synced = Box::pin(sync_wallet_fresh(session)).await?;
        let outcome = match build(synced) {
            Ok(recipe) => submit_signed_recipe(session, recipe, SubmissionStage::InBlock)
                .await
                .map(|_| ()),
            Err(e) => Err(e),
        };
        match outcome {
            Ok(()) => return Ok(()),
            Err(e) => {
                eprintln!("  attempt {attempt} refused: {e:#}");
                last = Some(e);
                tokio::time::sleep(SUBMIT_BACKOFF).await;
            }
        }
    }
    Err(last.unwrap_or_else(|| anyhow!("no submission attempt was made")))
}
