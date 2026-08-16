//! `moonproof faucet` — local-dev funding from the genesis wallet.

use anyhow::{Context, Result};
use moonproof_keystore::seed::seed_from_mnemonic;
use moonproof_node_client::SubmissionStage;
use moonproof_wallet::{
    build_facade_transfer_recipe, build_registration_recipe, CombinedTokenTransfer,
    Wallet, RegistrationParams, TokenType, TransferOptions, TransferSigningKeys,
    UnshieldedTokenTransfer, GENESIS_MINT_WALLET_SEED_HEX,
};

use crate::cli::FaucetArgs;
use crate::config::resolver;
use crate::wallet::{chain, unlock as ks_unlock};

/// Default NIGHT amount transferred per faucet call. Matches upstream
/// `midnight-local-dev/src/funding.ts:18` (`50_000n * 10n ** 6n`).
pub const NIGHT_AMOUNT_DEFAULT: u128 = 50_000 * 1_000_000;

/// Hard ceiling on the number of accounts a `--batch` invocation will
/// fund. Matches upstream `funding.ts:19`.
pub const MAX_BATCH_COUNT: u32 = 10;

/// Default number of accounts funded by `--batch` when `--count` is
/// omitted.
const DEFAULT_BATCH_COUNT: u32 = 3;

pub fn run(args: FaucetArgs, no_keychain: bool) -> Result<()> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .context("building tokio runtime")?;
    rt.block_on(run_async(args, no_keychain))
}

async fn run_async(args: FaucetArgs, no_keychain: bool) -> Result<()> {
    let network = chain::resolve_network(None)?;
    // `moonproof faucet` is local-dev only — it funds recipients by
    // transferring from the genesis-seeded mint wallet (`GENESIS_MINT_WALLET_SEED_HEX`),
    // which exists in the local-dev chain spec but not on any public
    // network. For preview / preprod use the public HTTP faucet via
    // `moonproof network faucet --request <ADDRESS>`.
    if network.network_id
        != moonproof_wallet::abstractions::NetworkId::Undeployed
    {
        let hint = moonproof_wallet::session::faucet_url(&network.name)
            .map(|url| format!(" Use the public HTTP faucet: {url}"))
            .unwrap_or_default();
        anyhow::bail!(
            "`moonproof faucet` is local-dev only — the genesis mint wallet \
             is not available on `{}`.{hint}",
            network.name
        );
    }

    let amount = args.amount.unwrap_or(NIGHT_AMOUNT_DEFAULT);
    if args.batch && args.count > MAX_BATCH_COUNT {
        anyhow::bail!(
            "--count {} exceeds MAX_BATCH_COUNT={}",
            args.count,
            MAX_BATCH_COUNT
        );
    }

    let recipients = resolve_recipients(&args, no_keychain, &network)?;
    if recipients.is_empty() {
        anyhow::bail!("no recipients resolved from the given target flags");
    }

    let sender_seed = hex::decode(GENESIS_MINT_WALLET_SEED_HEX)
        .context("decoding GENESIS_MINT_WALLET_SEED_HEX (compile-time constant)")?;
    let sender_wallet = chain::derive_wallet(&sender_seed, &network)?;
    let node = chain::connect_node(&network).await?;
    let sender_session = chain::WalletSession {
        network: network.clone(),
        wallet: sender_wallet,
        node,
    };

    for r in &recipients {
        fund_recipient(&sender_session, r, amount).await?;
    }

    if recipients.iter().any(|r| !r.can_register_dust) {
        println!(
            "note: faucet sent NIGHT but did NOT register DUST for at least one recipient. \
             Testnet has no faucet that registers DUST for you — run \
             `moonproof wallet register-dust --wallet <name>` from the recipient's host."
        );
    }
    Ok(())
}

/// Per-recipient funding plan.
struct Recipient {
    label: String,
    bech32_address: String,
    /// Pre-derived wallet for register-dust submission (only set when
    /// the caller has the recipient's keys; `None` for `--address`).
    wallet: Option<Wallet>,
    /// `true` iff we have the recipient's keys and can submit
    /// `register-dust` on their behalf.
    can_register_dust: bool,
}

fn resolve_recipients(
    args: &FaucetArgs,
    no_keychain: bool,
    network: &chain::NetworkConfig,
) -> Result<Vec<Recipient>> {
    if let Some(name) = &args.keystore {
        return Ok(vec![recipient_from_keystore(name, no_keychain, network)?]);
    }
    if let Some(name) = &args.account {
        return Ok(vec![recipient_from_account(name, no_keychain, network)?]);
    }
    if let Some(addr) = &args.address {
        return Ok(vec![recipient_from_address(addr)?]);
    }
    if args.batch {
        let count = if args.count == 0 {
            DEFAULT_BATCH_COUNT
        } else {
            args.count
        };
        return resolve_batch_recipients(count, no_keychain, network);
    }
    // Clap's ArgGroup guarantees one of the four target flags is set.
    anyhow::bail!("clap should have enforced exactly one faucet target")
}

fn recipient_from_keystore(
    name: &str,
    no_keychain: bool,
    network: &chain::NetworkConfig,
) -> Result<Recipient> {
    let unlocked = ks_unlock::unlock_keystore(name, no_keychain)?;
    let wallet = ks_unlock::with_seed_bytes(&unlocked, |seed| chain::derive_wallet(seed, network))?;
    Ok(Recipient {
        label: format!("wallet '{name}'"),
        bech32_address: wallet.bech32_address.clone(),
        wallet: Some(wallet),
        can_register_dust: true,
    })
}

fn recipient_from_account(
    name: &str,
    no_keychain: bool,
    network: &chain::NetworkConfig,
) -> Result<Recipient> {
    let resolved = resolver::resolve()?;
    let dev = resolved
        .merged
        .dev
        .as_ref()
        .ok_or_else(|| anyhow::anyhow!("no [dev] section in any config layer"))?;
    let acct = dev.accounts.get(name).ok_or_else(|| {
        anyhow::anyhow!("no account named `{name}` in [dev.accounts] across project/user/defaults")
    })?;

    if let Some(mnemonic) = &acct.mnemonic {
        let seed = seed_from_mnemonic(mnemonic.trim())
            .map_err(|e| anyhow::anyhow!("decoding inline mnemonic for {name}: {e}"))?;
        let wallet = seed.expose(|s| chain::derive_wallet(&s.0, network))?;
        return Ok(Recipient {
            label: format!("account '{name}' (inline mnemonic)"),
            bech32_address: wallet.bech32_address.clone(),
            wallet: Some(wallet),
            can_register_dust: true,
        });
    }
    if let Some(env_var) = &acct.mnemonic_env {
        let phrase = std::env::var(env_var).with_context(|| {
            format!("reading mnemonic env var `{env_var}` for account `{name}`")
        })?;
        let seed = seed_from_mnemonic(phrase.trim())
            .map_err(|e| anyhow::anyhow!("decoding env-sourced mnemonic for {name}: {e}"))?;
        let wallet = seed.expose(|s| chain::derive_wallet(&s.0, network))?;
        return Ok(Recipient {
            label: format!("account '{name}' (env: {env_var})"),
            bech32_address: wallet.bech32_address.clone(),
            wallet: Some(wallet),
            can_register_dust: true,
        });
    }
    if let Some(ks_name) = &acct.wallet {
        let mut r = recipient_from_keystore(ks_name, no_keychain, network)?;
        r.label = format!("account '{name}' (wallet '{ks_name}')");
        return Ok(r);
    }
    anyhow::bail!("account `{name}` has no mnemonic / mnemonic-env / wallet source")
}

fn recipient_from_address(bech32_address: &str) -> Result<Recipient> {
    moonproof_wallet::address::UnshieldedAddress::parse(bech32_address)
        .map_err(|e| anyhow::anyhow!("invalid bech32 address `{bech32_address}`: {e}"))?;
    Ok(Recipient {
        label: format!("address {bech32_address}"),
        bech32_address: bech32_address.to_owned(),
        wallet: None,
        can_register_dust: false,
    })
}

fn resolve_batch_recipients(
    count: u32,
    no_keychain: bool,
    network: &chain::NetworkConfig,
) -> Result<Vec<Recipient>> {
    let resolved = resolver::resolve()?;
    let dev = resolved
        .merged
        .dev
        .as_ref()
        .ok_or_else(|| anyhow::anyhow!("no [dev] section in any config layer"))?;
    if dev.accounts.is_empty() {
        anyhow::bail!("[dev.accounts] is empty in every config layer");
    }
    let names: Vec<String> = dev.accounts.keys().cloned().collect();
    let want = count as usize;
    if names.len() < want {
        anyhow::bail!(
            "only {} accounts declared in [dev.accounts]; either reduce --count or add more accounts",
            names.len()
        );
    }

    let mut out = Vec::with_capacity(want);
    for name in names.into_iter().take(want) {
        let r = recipient_from_account(&name, no_keychain, network)?;
        out.push(r);
    }
    Ok(out)
}

async fn fund_recipient(
    sender: &chain::WalletSession,
    recipient: &Recipient,
    amount: u128,
) -> Result<()> {
    let synced = chain::sync_wallet(sender).await?;
    eprintln!(
        "=> funding {label} ({addr}) with {amount} NIGHT",
        label = recipient.label,
        addr = recipient.bech32_address,
    );

    let recipient_owner =
        moonproof_wallet::address::UnshieldedAddress::parse(&recipient.bech32_address)
            .map_err(|e| anyhow::anyhow!("recipient address parse: {e}"))?
            .0;
    let zswap_keys = sender.wallet.zswap_secret_keys();
    let dust_sk = sender.wallet.dust_secret_key();
    let keys = TransferSigningKeys {
        shielded_secret_keys: &zswap_keys,
        dust_secret_key: &dust_sk,
        night_signing_key: &sender.wallet.signing_key,
        night_verifying_key: &sender.wallet.verifying_key,
        sender_owner: sender.wallet.owner_bytes(),
    };
    let outputs = vec![CombinedTokenTransfer::Unshielded(vec![
        UnshieldedTokenTransfer {
            token_type: TokenType::new("native"),
            recipient: recipient_owner,
            amount,
        },
    ])];
    let block_ts = synced.chain_tip_ts();
    let ttl = chain::ttl_from(block_ts);
    let options = TransferOptions {
        ttl,
        current_time: block_ts,
        pay_fees: true,
    };
    let mut rng = rand::rngs::OsRng;
    let (recipe, _) =
        build_facade_transfer_recipe(&mut rng, synced.clone(), &outputs, &keys, &options)
            .map_err(|e| anyhow::anyhow!("build_facade_transfer_recipe: {e}"))?;

    let event = chain::submit_signed_recipe(sender, recipe, SubmissionStage::InBlock).await?;
    eprintln!(
        "   NIGHT transfer landed: tx_hash={} stage={}",
        event.tx_hash(),
        event.stage().as_tag()
    );

    if recipient.can_register_dust {
        let wallet = recipient
            .wallet
            .as_ref()
            .expect("can_register_dust => wallet present");
        register_dust_for_recipient(sender, wallet, &recipient.bech32_address, amount).await?;
    }
    Ok(())
}

async fn register_dust_for_recipient(
    sender: &chain::WalletSession,
    recipient_wallet: &Wallet,
    recipient_label: &str,
    expected_night: u128,
) -> Result<()> {
    use moonproof_ledger::ledger::dust::DustPublicKey;

    let recipient_session = chain::WalletSession {
        network: sender.network.clone(),
        wallet: recipient_wallet.clone(),
        node: sender.node.clone(),
    };
    // Wait for the indexer to surface the just-funded NIGHT UTXO at
    // the recipient's address. InBlock != indexed.
    let mut synced = chain::wait_for_native_balance(&recipient_session, expected_night).await?;

    let dust_sk = recipient_wallet.dust_secret_key();
    let dust_pk = DustPublicKey::from(dust_sk);

    // The chain rejects a registration whose `allow_fee_payment` is
    // less than the tx's actual dust fee. `allow_fee_payment` is
    // computed at recipe-build time from
    // `(current_time - utxo.ctime) * dust_rate * value`. A UTXO that
    // was just funded has ctime ≈ now, so on the first sync after
    // funding the projected dust is too small. Re-sync up to N times
    // with a delay so chain time advances and the next recipe's
    // estimate covers the fee. Each retry rebuilds the recipe against
    // the latest sync.
    const MAX_REGISTRATION_ATTEMPTS: u32 = 5;
    const RETRY_BACKOFF: std::time::Duration = std::time::Duration::from_secs(6);

    let mut last_err: Option<anyhow::Error> = None;
    for attempt in 1..=MAX_REGISTRATION_ATTEMPTS {
        let candidates: Vec<_> = synced
            .unshielded
            .available()
            .filter(|u| !u.meta.registered_for_dust_generation)
            .cloned()
            .collect();
        if candidates.is_empty() {
            eprintln!(
                "   register-dust skipped (no unregistered NIGHT UTXOs for {recipient_label})"
            );
            return Ok(());
        }

        let block_ts = synced.chain_tip_ts();
        let ttl = chain::ttl_from(block_ts);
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
        .map_err(|e| anyhow::anyhow!("build_registration_recipe: {e}"))?;

        match chain::submit_signed_recipe(
            &recipient_session,
            signed.recipe,
            SubmissionStage::InBlock,
        )
        .await
        {
            Ok(event) => {
                eprintln!(
                    "   register-dust landed: tx_hash={} ({} UTXO(s))",
                    event.tx_hash(),
                    candidates.len()
                );
                last_err = None;
                break;
            }
            Err(e) => {
                if attempt < MAX_REGISTRATION_ATTEMPTS {
                    eprintln!("   register-dust attempt {attempt} rejected: {e:#}; retrying");
                }
                last_err = Some(e);
                if attempt < MAX_REGISTRATION_ATTEMPTS {
                    tokio::time::sleep(RETRY_BACKOFF).await;
                    synced = chain::sync_wallet(&recipient_session).await?;
                }
            }
        }
    }
    if let Some(e) = last_err {
        return Err(e.context("register-dust submission rejected after retries"));
    }

    // Wait for at least one DUST coin to accrue against the registered
    // NIGHT. `1` is the smallest meaningful threshold — actual amount
    // depends on chain dust_per_block and registration recency.
    let synced = chain::wait_for_dust_balance(&recipient_session, 1).await?;
    let dust = moonproof_wallet::dust_wallet_balance(&synced.dust, synced.chain_tip_ts());
    eprintln!("   DUST accruing: {dust} smallest units at {recipient_label}");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn night_amount_default_matches_upstream_funding_constant() {
        // 50_000 * 10^6 — locked-in match against
        // midnight-local-dev/src/funding.ts:18.
        assert_eq!(NIGHT_AMOUNT_DEFAULT, 50_000_000_000);
    }

    #[test]
    fn max_batch_count_matches_upstream() {
        // Matches midnight-local-dev/src/funding.ts:19.
        assert_eq!(MAX_BATCH_COUNT, 10);
    }
}
