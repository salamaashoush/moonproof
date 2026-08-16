//! Per-signer wallet derivation + first-use funding flow.
//!
//! Mirrors `crates/cli/src/commands/faucet.rs::fund_recipient` +
//! `register_dust_for_recipient` — the sandbox runtime uses these to
//! materialise a funded wallet for any signer beyond the genesis
//! `alice` on first request, transferring NIGHT from alice + waiting
//! for dust accrual.

use std::sync::Arc;
use std::time::Duration;

use anyhow::{anyhow, Context, Result};
use moonproof_ledger::ledger::dust::DustPublicKey;
use moonproof_node_client::SubmissionStage;
use moonproof_wallet::address::UnshieldedAddress;
use moonproof_wallet::facade::FacadeState;
use moonproof_wallet::session::{
    submit_signed_recipe, sync_wallet_fresh, ttl_from, wait_for_dust_balance,
    wait_for_native_balance, NetworkConfig, WalletSession,
};
use moonproof_wallet::{
    build_facade_transfer_recipe, build_registration_recipe, CombinedTokenTransfer,
    Wallet, RegistrationParams, TokenType, TransferOptions, TransferSigningKeys,
    UnshieldedTokenTransfer,
};
use sha2::{Digest, Sha256};

use crate::signer::Signer;

/// Default NIGHT amount funded per non-genesis signer on first use.
/// Mirrors `moonproof_cli::commands::faucet::NIGHT_AMOUNT_DEFAULT`
/// (50,000 NIGHT × 10^6 = 50 billion micro-NIGHT) — generous enough
/// that a signer can mint many contracts before exhausting funds.
pub const NIGHT_PER_SIGNER: u128 = 50_000 * 1_000_000;

/// Deterministic 32-byte seed for the named signer. Anything beyond
/// the genesis index uses `sha256("moonproof-test-signer/" + name)`.
/// Stable across runs so a test that pre-funds bob in setup gets the
/// same bob in the assertion phase.
pub fn signer_seed(signer: &Signer) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update(b"moonproof-test-signer/");
    h.update(signer.name().as_bytes());
    h.finalize().into()
}

/// Build a funded test wallet for `signer` deterministically from its
/// seed. Does not touch the chain.
pub fn derive_signer_wallet(
    signer: &Signer,
    network: &NetworkConfig,
) -> Result<Wallet> {
    let seed = signer_seed(signer);
    Wallet::from_seed(&seed, network.network_id.clone())
        .map_err(|e| anyhow!("derive wallet for signer `{}`: {e}", signer.name()))
}

/// Cached per-signer wallet session. The wallet itself is derived
/// once; the `WalletSession` is rebuilt each call (cheap — just wraps
/// the wallet + the shared `node` client). `wallet` is kept alongside
/// `session` so callers that need the recipient's keys directly
/// (e.g. for `register_dust` after a refund) don't have to dig into
/// the session.
#[derive(Clone)]
pub struct FundedSigner {
    #[allow(dead_code)]
    pub wallet: Wallet,
    pub session: Arc<WalletSession>,
}

/// Fund `recipient_wallet` from `sender_session` (typically alice's
/// genesis-funded session): submit a NIGHT transfer, wait for the
/// recipient's UTXO to be visible to the indexer, register the UTXO
/// for dust generation, wait for dust to accrue.
pub async fn fund_signer(
    sender_session: &WalletSession,
    recipient_wallet: &Wallet,
) -> Result<FacadeState> {
    let synced = sync_wallet_fresh(sender_session)
        .await
        .context("re-sync sender (alice) wallet before funding")?;

    let recipient_owner_str = recipient_wallet.bech32_address.clone();
    let recipient_owner = UnshieldedAddress::parse(&recipient_owner_str)
        .map_err(|e| anyhow!("recipient address parse: {e}"))?
        .0;

    let zswap_keys = sender_session.wallet.zswap_secret_keys();
    let dust_sk = sender_session.wallet.dust_secret_key();
    let keys = TransferSigningKeys {
        shielded_secret_keys: &zswap_keys,
        dust_secret_key: &dust_sk,
        night_signing_key: &sender_session.wallet.signing_key,
        night_verifying_key: &sender_session.wallet.verifying_key,
        sender_owner: sender_session.wallet.owner_bytes(),
    };
    let outputs = vec![CombinedTokenTransfer::Unshielded(vec![
        UnshieldedTokenTransfer {
            token_type: TokenType::new("native"),
            recipient: recipient_owner,
            amount: NIGHT_PER_SIGNER,
        },
    ])];
    let block_ts = synced.chain_tip_ts();
    let ttl = ttl_from(block_ts);
    let options = TransferOptions {
        ttl,
        current_time: block_ts,
        pay_fees: true,
    };

    let mut rng = rand::rngs::OsRng;
    let (recipe, _) = build_facade_transfer_recipe(
        &mut rng,
        synced.clone(),
        &outputs,
        &keys,
        &options,
    )
    .map_err(|e| anyhow!("build_facade_transfer_recipe: {e}"))?;

    submit_signed_recipe(sender_session, recipe, SubmissionStage::InBlock)
        .await
        .context("submit NIGHT transfer to non-genesis signer")?;

    register_dust_for(sender_session, recipient_wallet).await
}

/// Register the recipient's freshly funded NIGHT UTXO for dust
/// generation, retrying on dust-fee underestimation per
/// `crates/cli/src/commands/faucet.rs::register_dust_for_recipient`'s
/// behaviour (chain rejects until enough wall-clock has elapsed for
/// the projected dust to cover the fee).
async fn register_dust_for(
    sender_session: &WalletSession,
    recipient_wallet: &Wallet,
) -> Result<FacadeState> {
    let recipient_session = WalletSession {
        network: sender_session.network.clone(),
        wallet: recipient_wallet.clone(),
        node: sender_session.node.clone(),
    };

    let mut synced =
        wait_for_native_balance(&recipient_session, NIGHT_PER_SIGNER).await?;

    let dust_sk = recipient_wallet.dust_secret_key();
    let dust_pk = DustPublicKey::from(dust_sk);

    const MAX_ATTEMPTS: u32 = 5;
    const RETRY_BACKOFF: Duration = Duration::from_secs(6);

    let mut last_err: Option<anyhow::Error> = None;
    for attempt in 1..=MAX_ATTEMPTS {
        let candidates: Vec<_> = synced
            .unshielded
            .available()
            .filter(|u| !u.meta.registered_for_dust_generation)
            .cloned()
            .collect();
        if candidates.is_empty() {
            // Nothing to register — either already registered or no
            // funded UTXO surfaced yet; treat as success and let the
            // dust-wait below catch the actual problem.
            break;
        }

        let block_ts = synced.chain_tip_ts();
        let ttl = ttl_from(block_ts);
        let params = RegistrationParams {
            night_signing_key: &recipient_wallet.signing_key,
            night_verifying_key: &recipient_wallet.verifying_key,
            dust_secret_key: None,
            ttl,
            current_time: block_ts,
        };
        let mut rng = rand::rngs::OsRng;
        let (signed, _) = build_registration_recipe(
            &mut rng,
            synced.clone(),
            &candidates,
            dust_pk,
            &params,
        )
        .map_err(|e| anyhow!("build_registration_recipe: {e}"))?;

        match submit_signed_recipe(
            &recipient_session,
            signed.recipe,
            SubmissionStage::InBlock,
        )
        .await
        {
            Ok(_) => {
                last_err = None;
                break;
            }
            Err(e) => {
                last_err = Some(e.into());
                if attempt < MAX_ATTEMPTS {
                    tokio::time::sleep(RETRY_BACKOFF).await;
                    synced = sync_wallet_fresh(&recipient_session).await?;
                }
            }
        }
    }
    if let Some(err) = last_err {
        return Err(err.context("register-dust failed after retries"));
    }

    let synced_after = wait_for_dust_balance(&recipient_session, 1)
        .await
        .context("wait for dust to accrue on funded signer")?;
    Ok(synced_after)
}
