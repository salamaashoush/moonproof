//! `wallet.*` host functions: address, balance, sync.
//!
//! Closures returning `Object<'js>` bind their input `Ctx<'js>` and
//! return value to the **same** named lifetime so rquickjs's
//! `IntoJsFunc<'js, _>` impl resolves cleanly. Mirrors the pattern
//! the rquickjs `iterable.rs` source uses for nested object-returning
//! closures: introduce `'js` on the surrounding fn and write the
//! closure as `move |ctx: Ctx<'js>| -> Result<Object<'js>>`.

use anyhow::{anyhow, Context as _, Result};
use moonproof_wallet::TokenType;
use rquickjs::function::Opt;
use rquickjs::{BigInt, Ctx, Function, Object};

use crate::session::ReplSession;

use super::{install_namespace, throw};

pub fn install<'js>(ctx: &Ctx<'js>, session: ReplSession) -> Result<()> {
    let address = {
        let session = session.clone();
        Function::new(
            ctx.clone(),
            move |ctx: Ctx<'js>| -> rquickjs::Result<String> {
                let s = session.ensure_wallet().map_err(|e| throw(&ctx, e))?;
                Ok(s.wallet.bech32_address.clone())
            },
        )?
    };

    let balance = {
        let session = session.clone();
        Function::new(
            ctx.clone(),
            move |ctx: Ctx<'js>| -> rquickjs::Result<Object<'js>> {
                let wallet = session.ensure_wallet().map_err(|e| throw(&ctx, e))?;
                let synced = session.ensure_synced().map_err(|e| throw(&ctx, e))?;
                let native = TokenType::new("native");
                let night = synced.unshielded.balance_for(&native);
                let dust = moonproof_wallet::dust_wallet_balance(
                    &synced.dust,
                    synced.chain_tip_ts(),
                );
                let shielded = moonproof_wallet::shielded::wallet_balance(
                    &synced.shielded,
                    &wallet.wallet.zswap_secret_keys(),
                );

                let obj = Object::new(ctx.clone())?;
                obj.set("address", wallet.wallet.bech32_address.clone())?;
                obj.set("network", wallet.network.name.clone())?;
                obj.set("nightAvailable", u128_to_bigint(&ctx, night.available)?)?;
                obj.set("nightPending", u128_to_bigint(&ctx, night.pending)?)?;
                obj.set("dustAvailable", u128_to_bigint(&ctx, dust)?)?;

                let shielded_obj = Object::new(ctx.clone())?;
                for (token, summary) in &shielded {
                    let entry = Object::new(ctx.clone())?;
                    entry.set("available", u128_to_bigint(&ctx, summary.available)?)?;
                    entry.set("pending", u128_to_bigint(&ctx, summary.pending)?)?;
                    shielded_obj.set(hex::encode(token.0 .0).as_str(), entry)?;
                }
                obj.set("shielded", shielded_obj)?;
                Ok(obj)
            },
        )?
    };

    let sync = {
        let session = session.clone();
        Function::new(ctx.clone(), move |ctx: Ctx<'js>| {
            session.refresh_sync().map_err(|e| throw(&ctx, e))?;
            Ok::<bool, rquickjs::Error>(true)
        })?
    };

    let coins = build_coins(ctx, session.clone())?;
    let transfer = build_transfer(ctx, session.clone())?;
    let faucet = build_faucet(ctx, session.clone())?;
    let register_dust = build_register_dust(ctx, session)?;

    install_namespace(
        ctx,
        "wallet",
        &[
            ("address", address),
            ("balance", balance),
            ("sync", sync),
            ("coins", coins),
            ("transfer", transfer),
            ("faucet", faucet),
            ("registerDust", register_dust),
        ],
    )
    .context("binding wallet host fns")?;
    Ok(())
}

fn build_coins<'js>(ctx: &Ctx<'js>, session: ReplSession) -> Result<Function<'js>> {
    Ok(Function::new(
        ctx.clone(),
        move |ctx: Ctx<'js>| -> rquickjs::Result<rquickjs::Array<'js>> {
            let synced = session.ensure_synced().map_err(|e| throw(&ctx, e))?;
            let arr = rquickjs::Array::new(ctx.clone())?;
            let mut idx = 0;
            for (_nullifier, qcoin) in synced.shielded.local().coins.iter() {
                let entry = Object::new(ctx.clone())?;
                entry.set("color", hex::encode(qcoin.type_.0 .0))?;
                entry.set("value", u128_to_bigint(&ctx, qcoin.value)?)?;
                entry.set("nonce", hex::encode(qcoin.nonce.0 .0))?;
                entry.set("mtIndex", qcoin.mt_index)?;
                arr.set(idx, entry)?;
                idx += 1;
            }
            Ok(arr)
        },
    )?)
}

fn build_transfer<'js>(ctx: &Ctx<'js>, session: ReplSession) -> Result<Function<'js>> {
    Ok(Function::new(
        ctx.clone(),
        move |ctx: Ctx<'js>,
              addr: String,
              amount: rquickjs::Value<'js>,
              token: Opt<String>|
              -> rquickjs::Result<Object<'js>> {
            let amount_u128 = match value_to_u128(&amount) {
                Ok(v) => v,
                Err(e) => return Err(throw(&ctx, e)),
            };
            let token_label = token.0.unwrap_or_else(|| "NIGHT".to_owned());
            let event =
                match submit_transfer(&session, &addr, amount_u128, &token_label) {
                    Ok(e) => e,
                    Err(e) => return Err(throw(&ctx, e)),
                };
            submission_to_js(ctx, &event)
        },
    )?)
}

fn build_faucet<'js>(ctx: &Ctx<'js>, session: ReplSession) -> Result<Function<'js>> {
    Ok(Function::new(
        ctx.clone(),
        move |ctx: Ctx<'js>, amount: Opt<rquickjs::Value<'js>>| -> rquickjs::Result<Object<'js>> {
            let amount_u128 = match amount.0 {
                Some(v) => match value_to_u128(&v) {
                    Ok(n) => n,
                    Err(e) => return Err(throw(&ctx, e)),
                },
                None => DEFAULT_FAUCET_AMOUNT,
            };
            let event = match submit_faucet(&session, amount_u128) {
                Ok(e) => e,
                Err(e) => return Err(throw(&ctx, e)),
            };
            submission_to_js(ctx, &event)
        },
    )?)
}

fn build_register_dust<'js>(ctx: &Ctx<'js>, session: ReplSession) -> Result<Function<'js>> {
    Ok(Function::new(
        ctx.clone(),
        move |ctx: Ctx<'js>| -> rquickjs::Result<Object<'js>> {
            let event = match submit_register_dust(&session) {
                Ok(e) => e,
                Err(e) => return Err(throw(&ctx, e)),
            };
            submission_to_js(ctx, &event)
        },
    )?)
}

const DEFAULT_FAUCET_AMOUNT: u128 = 50_000 * 1_000_000;

fn value_to_u128(v: &rquickjs::Value<'_>) -> Result<u128> {
    use rquickjs::{Coerced, FromJs};
    // `Coerced<String>` invokes JS `String(value)` conversion, which
    // handles bigint / number / string uniformly. The decimal output
    // strips the trailing `n` bigint literal suffix when present.
    let coerced = Coerced::<String>::from_js(v.ctx(), v.clone())
        .map_err(|e| anyhow!("coercing amount to string: {e}"))?;
    let raw = coerced.0;
    let trimmed = raw.trim().trim_end_matches('n');
    trimmed
        .parse::<u128>()
        .with_context(|| format!("amount `{raw}` is not a valid u128"))
}

fn submit_transfer(
    session: &ReplSession,
    addr: &str,
    amount: u128,
    token_label: &str,
) -> Result<moonproof_node_client::SubmissionEvent> {
    use moonproof_session::wallet::chain;
    use moonproof_wallet::{
        build_facade_transfer_recipe, CombinedTokenTransfer, TransferOptions,
        TransferSigningKeys, UnshieldedTokenTransfer,
    };

    let token = match token_label {
        "NIGHT" | "night" | "native" => TokenType::new("native"),
        "DUST" | "dust" => {
            return Err(anyhow!(
                "dust transfers are paid as fees, not user-initiated transfers; \
                 pass `token: \"NIGHT\"` (default)"
            ))
        }
        other => {
            return Err(anyhow!(
                "custom token transfers are not yet wired (got `{other}`); \
                 only NIGHT is supported in this REPL build"
            ))
        }
    };
    let recipient_owner = decode_unshielded_recipient(addr)?;

    let s = session.ensure_wallet()?;
    let synced = session.refresh_sync()?;
    let zswap_keys = s.wallet.zswap_secret_keys();
    let dust_sk = s.wallet.dust_secret_key();
    let keys = TransferSigningKeys {
        shielded_secret_keys: &zswap_keys,
        dust_secret_key: &dust_sk,
        night_signing_key: &s.wallet.signing_key,
        night_verifying_key: &s.wallet.verifying_key,
        sender_owner: s.wallet.owner_bytes(),
    };
    let outputs = vec![CombinedTokenTransfer::Unshielded(vec![
        UnshieldedTokenTransfer {
            token_type: token,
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
    let (recipe, _) = build_facade_transfer_recipe(&mut rng, synced.clone(), &outputs, &keys, &options)
        .map_err(|e| anyhow!("build_facade_transfer_recipe: {e}"))?;

    let stage = moonproof_node_client::SubmissionStage::InBlock;
    let event = session
        .runtime()
        .block_on(chain::submit_signed_recipe(&s, recipe, stage))?;
    Ok(event)
}

fn submit_faucet(
    session: &ReplSession,
    amount: u128,
) -> Result<moonproof_node_client::SubmissionEvent> {
    use moonproof_session::wallet::chain;
    use moonproof_wallet::{
        build_facade_transfer_recipe, CombinedTokenTransfer, TransferOptions,
        TransferSigningKeys, UnshieldedTokenTransfer, GENESIS_MINT_WALLET_SEED_HEX,
    };

    let s = session.ensure_wallet()?;
    let recipient = s.wallet.owner_bytes();

    let sender_seed = hex::decode(GENESIS_MINT_WALLET_SEED_HEX)
        .context("decoding GENESIS_MINT_WALLET_SEED_HEX")?;
    let sender_wallet = chain::derive_wallet(&sender_seed, &s.network)?;
    let sender_node = session
        .runtime()
        .block_on(chain::connect_node(&s.network))?;
    let sender_session = chain::WalletSession {
        network: s.network.clone(),
        wallet: sender_wallet,
        node: sender_node,
    };
    let synced = session
        .runtime()
        .block_on(chain::sync_wallet(&sender_session))?;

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
            recipient,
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
    let (recipe, _) = build_facade_transfer_recipe(&mut rng, synced, &outputs, &keys, &options)
        .map_err(|e| anyhow!("build_facade_transfer_recipe: {e}"))?;

    let stage = moonproof_node_client::SubmissionStage::InBlock;
    let event = session
        .runtime()
        .block_on(chain::submit_signed_recipe(&sender_session, recipe, stage))?;
    Ok(event)
}

fn submit_register_dust(
    session: &ReplSession,
) -> Result<moonproof_node_client::SubmissionEvent> {
    use midnight_ledger::dust::DustPublicKey;
    use moonproof_session::wallet::chain;
    use moonproof_wallet::{build_registration_recipe, RegistrationParams};

    let s = session.ensure_wallet()?;
    let synced = session.refresh_sync()?;

    let candidates: Vec<_> = synced
        .unshielded
        .available()
        .filter(|u| !u.meta.registered_for_dust_generation)
        .cloned()
        .collect();
    if candidates.is_empty() {
        return Err(anyhow!(
            "nothing to register: every available NIGHT UTXO is already generating DUST"
        ));
    }

    let dust_sk = s.wallet.dust_secret_key();
    let dust_pk = DustPublicKey::from(dust_sk);
    let block_ts = synced.chain_tip_ts();
    let ttl = chain::ttl_from(block_ts);
    let params = RegistrationParams {
        night_signing_key: &s.wallet.signing_key,
        night_verifying_key: &s.wallet.verifying_key,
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

    let event = session
        .runtime()
        .block_on(chain::submit_signed_recipe(
            &s,
            signed.recipe,
            moonproof_node_client::SubmissionStage::InBlock,
        ))?;
    Ok(event)
}

fn decode_unshielded_recipient(addr: &str) -> Result<[u8; 32]> {
    let parsed = moonproof_wallet::address::UnshieldedAddress::parse(addr)
        .map_err(|e| anyhow!("recipient `{addr}` is not a valid unshielded bech32 address: {e}"))?;
    Ok(parsed.0)
}

fn submission_to_js<'js>(
    ctx: Ctx<'js>,
    event: &moonproof_node_client::SubmissionEvent,
) -> rquickjs::Result<Object<'js>> {
    use moonproof_node_client::SubmissionEvent;
    let obj = Object::new(ctx.clone())?;
    match event {
        SubmissionEvent::Submitted { tx_hash, .. } => {
            obj.set("stage", "submitted")?;
            obj.set("txHash", tx_hash.clone())?;
        }
        SubmissionEvent::InBlock {
            tx_hash,
            block_hash,
            block_height,
            ..
        } => {
            obj.set("stage", "in-block")?;
            obj.set("txHash", tx_hash.clone())?;
            obj.set("blockHash", block_hash.clone())?;
            obj.set("blockHeight", *block_height)?;
        }
        SubmissionEvent::Finalized {
            tx_hash,
            block_hash,
            block_height,
            ..
        } => {
            obj.set("stage", "finalized")?;
            obj.set("txHash", tx_hash.clone())?;
            obj.set("blockHash", block_hash.clone())?;
            obj.set("blockHeight", *block_height)?;
        }
    }
    Ok(obj)
}

/// `u128 → bigint`. Native wallet amounts (NIGHT, DUST, shielded
/// coin values) routinely exceed `Number.MAX_SAFE_INTEGER`, so the
/// REPL surfaces them as `bigint` to keep arithmetic precise.
/// rquickjs's `BigInt::from_*` only takes 64-bit ints, so we route
/// through the JS `BigInt(decimalString)` constructor for the full
/// 128-bit range.
fn u128_to_bigint<'js>(ctx: &Ctx<'js>, n: u128) -> rquickjs::Result<BigInt<'js>> {
    let ctor: Function<'js> = ctx.globals().get("BigInt")?;
    ctor.call((n.to_string(),))
}
