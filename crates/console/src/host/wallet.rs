//! `wallet.*` host functions: address, balances, coins, transfers,
//! the local-chain faucet, DUST registration, message signing and the
//! on-disk tx history.
//!
//! Everything that needs the unlocked wallet, the node or the indexer
//! answers a `Promise`; `wallet.verify` is pure and answers directly.

use anyhow::{anyhow, Context as _, Result};
use ferrijs::rquickjs::{self, function::Opt, Ctx, Function, Object, Promise, Value};
use moonproof_wallet::TokenType;

use crate::session::ReplSession;

use super::{install_namespace, throw, u128_to_bigint};

pub fn install<'js>(ctx: &Ctx<'js>) -> rquickjs::Result<()> {
    install_namespace(
        ctx,
        "wallet",
        &[
            ("address", Function::new(ctx.clone(), address)?),
            ("account", Function::new(ctx.clone(), |ctx: Ctx<'js>| -> rquickjs::Result<Promise<'js>> { account(&ctx) })?),
            ("balance", Function::new(ctx.clone(), balance)?),
            ("sync", Function::new(ctx.clone(), sync)?),
            ("coins", Function::new(ctx.clone(), coins)?),
            ("transfer", Function::new(ctx.clone(), transfer)?),
            ("faucet", Function::new(ctx.clone(), faucet)?),
            ("registerDust", Function::new(ctx.clone(), register_dust)?),
            ("sign", Function::new(ctx.clone(), sign)?),
            ("verify", Function::new(ctx.clone(), verify)?),
            ("history", Function::new(ctx.clone(), history)?),
        ],
    )
}

fn address(ctx: Ctx<'_>) -> rquickjs::Result<Promise<'_>> {
    let session = super::session(&ctx)?;
    super::promise(
        &ctx,
        async move { Ok(session.ensure_wallet().await?.wallet.bech32_address.clone()) },
        |ctx, address| super::to_js(ctx, &address),
    )
}

/// `{ name, address, coinPublicKey }` for the unlocked wallet: the
/// account a network chain deploys and calls as.
fn account<'js>(ctx: &Ctx<'js>) -> rquickjs::Result<Promise<'js>> {
    let session = super::session(ctx)?;
    super::promise(
        ctx,
        async move {
            let name = session.wallet_name()?;
            let wallet = session.ensure_wallet().await?;
            let coin_public_key = hex::encode(wallet.wallet.zswap_secret_keys().coin_public_key().0 .0);
            Ok((name, wallet.wallet.bech32_address.clone(), coin_public_key))
        },
        |ctx, (name, address, coin_public_key): (String, String, String)| {
            let obj = Object::new(ctx.clone())?;
            obj.set("name", name)?;
            obj.set("address", address)?;
            obj.set("coinPublicKey", coin_public_key)?;
            Ok(obj.into_value())
        },
    )
}

fn balance(ctx: Ctx<'_>) -> rquickjs::Result<Promise<'_>> {
    let session = super::session(&ctx)?;
    super::promise(
        &ctx,
        async move {
            let wallet = session.ensure_wallet().await?;
            let synced = session.ensure_synced().await?;
            Ok((wallet, synced))
        },
        |ctx, (wallet, synced)| {
            let native = TokenType::new("native");
            let night = synced.unshielded.balance_for(&native);
            let dust = moonproof_wallet::dust_wallet_balance(&synced.dust, synced.chain_tip_ts());
            let shielded = moonproof_wallet::shielded::wallet_balance(
                &synced.shielded,
                &wallet.wallet.zswap_secret_keys(),
            );

            let obj = Object::new(ctx.clone())?;
            obj.set("address", wallet.wallet.bech32_address.clone())?;
            obj.set("network", wallet.network.name.clone())?;
            obj.set("nightAvailable", u128_to_bigint(ctx, night.available)?)?;
            obj.set("nightPending", u128_to_bigint(ctx, night.pending)?)?;
            obj.set("dustAvailable", u128_to_bigint(ctx, dust)?)?;

            let shielded_obj = Object::new(ctx.clone())?;
            for (token, summary) in &shielded {
                let entry = Object::new(ctx.clone())?;
                entry.set("available", u128_to_bigint(ctx, summary.available)?)?;
                entry.set("pending", u128_to_bigint(ctx, summary.pending)?)?;
                shielded_obj.set(hex::encode(token.0 .0).as_str(), entry)?;
            }
            obj.set("shielded", shielded_obj)?;
            Ok(obj.into_value())
        },
    )
}

fn sync(ctx: Ctx<'_>) -> rquickjs::Result<Promise<'_>> {
    let session = super::session(&ctx)?;
    super::promise(
        &ctx,
        async move { session.refresh_sync().await.map(drop) },
        |ctx, ()| Ok(Value::new_bool(ctx.clone(), true)),
    )
}

fn sign<'js>(
    ctx: Ctx<'js>,
    message: String,
    encoding: Opt<String>,
) -> rquickjs::Result<Promise<'js>> {
    use moonproof_wallet::signing::{sign_data, signing_key_from_seed};

    let payload = decode_payload(&ctx, &message, encoding.0.as_deref())?;
    let session = super::session(&ctx)?;
    super::promise(
        &ctx,
        async move {
            session.ensure_wallet().await?;
            session.with_seed_bytes(|seed| {
                let sk = signing_key_from_seed(seed, 0, 0)
                    .map_err(|e| anyhow!("derive signing key: {e}"))?;
                sign_data(&sk, &payload).map_err(|e| anyhow!("sign_data: {e}"))
            })?
        },
        |ctx, signed| {
            let obj = Object::new(ctx.clone())?;
            obj.set("dataHex", signed.data_hex)?;
            obj.set("signatureHex", signed.signature_hex)?;
            obj.set("verifyingKeyHex", signed.verifying_key_hex)?;
            obj.set("scheme", signed.scheme)?;
            Ok(obj.into_value())
        },
    )
}

fn verify<'js>(
    ctx: Ctx<'js>,
    message: String,
    signature_hex: String,
    verifying_key_hex: String,
    encoding: Opt<String>,
    scheme: Opt<String>,
) -> rquickjs::Result<bool> {
    use moonproof_wallet::signing::verify_data;

    let payload = decode_payload(&ctx, &message, encoding.0.as_deref())?;
    verify_data(
        &verifying_key_hex,
        &payload,
        &signature_hex,
        scheme.0.as_deref(),
    )
    .map_err(|e| throw(&ctx, anyhow!("verify_data: {e}")))
}

/// The bytes a `sign` / `verify` message stands for. A `file` message
/// is a path, read under the realm's `read` grant.
fn decode_payload(
    ctx: &Ctx<'_>,
    message: &str,
    encoding: Option<&str>,
) -> rquickjs::Result<Vec<u8>> {
    use moonproof_wallet::signing::DataEncoding;
    let decoded = match encoding.unwrap_or("text") {
        "text" | "Text" | "utf8" => Ok(message.as_bytes().to_vec()),
        "hex" | "Hex" => DataEncoding::Hex
            .decode(message)
            .map_err(|e| anyhow!("hex decode: {e}")),
        "base64" | "Base64" => DataEncoding::Base64
            .decode(message)
            .map_err(|e| anyhow!("base64 decode: {e}")),
        "file" | "File" => {
            ferrijs::std::permissions::check_read(ctx, std::path::Path::new(message))?;
            std::fs::read(message).with_context(|| format!("read message file {message}"))
        }
        other => Err(anyhow!("unknown encoding `{other}` (expected text/hex/base64/file)")),
    };
    decoded.map_err(|e| throw(ctx, e))
}

fn history(ctx: Ctx<'_>) -> rquickjs::Result<Promise<'_>> {
    use moonproof_contracts::providers::{DiskTransactionHistoryConfig, DiskTransactionHistoryStorage};
    use moonproof_session::wallet::private_state as wallet_private_state;
    use moonproof_wallet::tx_history::TransactionHistoryStorage;

    let session = super::session(&ctx)?;
    super::promise(
        &ctx,
        async move {
            let s = session.ensure_wallet().await?;
            let cfg = moonproof_config::resolver::resolve()
                .map_err(|e| anyhow!("loading config: {e}"))?;
            let project_root = cfg
                .project_path
                .as_ref()
                .and_then(|p| p.parent().map(std::path::Path::to_path_buf))
                .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| ".".into()));
            let private_state_cfg = cfg.merged.private_state.clone();
            let account_id = private_state_cfg
                .as_ref()
                .and_then(|c| c.account_id.clone())
                .unwrap_or_else(|| wallet_private_state::default_account_id(&s));
            let db_path = wallet_private_state::resolve_wallet_disk_path(
                &project_root,
                private_state_cfg.as_ref(),
                &account_id,
            );
            let password = wallet_private_state::session_password(&s)
                .map_err(|e| anyhow!("derive session password: {e}"))?;
            let store = DiskTransactionHistoryStorage::open(DiskTransactionHistoryConfig {
                db_path,
                account_id,
                password,
            })
            .map_err(|e| anyhow!("open tx-history store: {e}"))?;
            store.get_all().await.map_err(|e| anyhow!("get_all: {e}"))
        },
        |ctx, entries| {
            let arr = rquickjs::Array::new(ctx.clone())?;
            for (i, entry) in entries.into_iter().enumerate() {
                let obj = Object::new(ctx.clone())?;
                obj.set("hash", entry.hash)?;
                obj.set("status", format!("{:?}", entry.status))?;
                if let Some(ts) = entry.timestamp_ms {
                    obj.set("timestampMs", ts)?;
                }
                if let Some(fees) = entry.fees {
                    obj.set("fees", u128_to_bigint(ctx, fees)?)?;
                }
                arr.set(i, obj)?;
            }
            Ok(arr.into_value())
        },
    )
}

fn coins(ctx: Ctx<'_>) -> rquickjs::Result<Promise<'_>> {
    let session = super::session(&ctx)?;
    super::promise(
        &ctx,
        async move { session.ensure_synced().await },
        |ctx, synced| {
            let arr = rquickjs::Array::new(ctx.clone())?;
            for (idx, (_nullifier, qcoin)) in synced.shielded.local().coins.iter().enumerate() {
                let entry = Object::new(ctx.clone())?;
                entry.set("color", hex::encode(qcoin.type_.0 .0))?;
                entry.set("value", u128_to_bigint(ctx, qcoin.value)?)?;
                entry.set("nonce", hex::encode(qcoin.nonce.0 .0))?;
                entry.set("mtIndex", qcoin.mt_index)?;
                arr.set(idx, entry)?;
            }
            Ok(arr.into_value())
        },
    )
}

fn transfer<'js>(
    ctx: Ctx<'js>,
    addr: String,
    amount: Value<'js>,
    token: Opt<String>,
) -> rquickjs::Result<Promise<'js>> {
    let amount = value_to_u128(&amount).map_err(|e| throw(&ctx, e))?;
    let token_label = token.0.unwrap_or_else(|| "NIGHT".to_owned());
    let session = super::session(&ctx)?;
    super::promise(
        &ctx,
        async move { submit_transfer(&session, &addr, amount, &token_label).await },
        submission_to_js,
    )
}

fn faucet<'js>(ctx: Ctx<'js>, amount: Opt<Value<'js>>) -> rquickjs::Result<Promise<'js>> {
    let amount = match amount.0 {
        Some(v) => value_to_u128(&v).map_err(|e| throw(&ctx, e))?,
        None => DEFAULT_FAUCET_AMOUNT,
    };
    let session = super::session(&ctx)?;
    super::promise(
        &ctx,
        async move { submit_faucet(&session, amount).await },
        submission_to_js,
    )
}

fn register_dust(ctx: Ctx<'_>) -> rquickjs::Result<Promise<'_>> {
    let session = super::session(&ctx)?;
    super::promise(
        &ctx,
        async move { submit_register_dust(&session).await },
        submission_to_js,
    )
}

const DEFAULT_FAUCET_AMOUNT: u128 = 50_000 * 1_000_000;

fn value_to_u128(v: &rquickjs::Value<'_>) -> Result<u128> {
    use ferrijs::rquickjs::{Coerced, FromJs};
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

async fn submit_transfer(
    session: &ReplSession,
    addr: &str,
    amount: u128,
    token_label: &str,
) -> Result<moonproof_node_client::SubmissionEvent> {
    use moonproof_session::wallet::chain;
    use moonproof_wallet::{
        build_combined_outputs, build_facade_transfer_recipe, TransferOptions,
        TransferSigningKeys,
    };

    let _turn = session.signing_turn().await?;
    let s = session.ensure_wallet().await?;
    let synced = session.refresh_sync().await?;
    let zswap_keys = s.wallet.zswap_secret_keys();
    let dust_sk = s.wallet.dust_secret_key();
    let keys = TransferSigningKeys {
        shielded_secret_keys: &zswap_keys,
        dust_secret_key: &dust_sk,
        night_signing_key: &s.wallet.signing_key,
        night_verifying_key: &s.wallet.verifying_key,
        sender_owner: s.wallet.owner_bytes(),
    };

    let outputs = build_combined_outputs(addr, amount, token_label)?;

    let block_ts = synced.chain_tip_ts();
    let ttl = chain::ttl_from(block_ts);
    let options = TransferOptions {
        ttl,
        current_time: block_ts,
        pay_fees: true,
    };

    let mut rng = session.next_rng();
    let (recipe, _) = build_facade_transfer_recipe(&mut rng, synced.clone(), &outputs, &keys, &options)
        .map_err(|e| anyhow!("build_facade_transfer_recipe: {e}"))?;

    let stage = moonproof_node_client::SubmissionStage::InBlock;
    let event = chain::submit_signed_recipe(&s, recipe, stage).await;
    session.forget_sync();
    let event = event?;
    Ok(event)
}

async fn submit_faucet(
    session: &ReplSession,
    amount: u128,
) -> Result<moonproof_node_client::SubmissionEvent> {
    use moonproof_session::wallet::chain;
    use moonproof_wallet::{
        build_facade_transfer_recipe, CombinedTokenTransfer, TransferOptions,
        TransferSigningKeys, UnshieldedTokenTransfer, GENESIS_MINT_WALLET_SEED_HEX,
    };

    let _turn = session.genesis_turn().await?;
    let s = session.ensure_wallet().await?;
    let recipient = s.wallet.owner_bytes();

    let sender_seed = hex::decode(GENESIS_MINT_WALLET_SEED_HEX)
        .context("decoding GENESIS_MINT_WALLET_SEED_HEX")?;
    let sender_wallet = chain::derive_wallet(&sender_seed, &s.network)?;
    let sender_node = chain::connect_node(&s.network).await?;
    let sender_session = chain::WalletSession {
        network: s.network.clone(),
        wallet: sender_wallet,
        node: sender_node,
    };
    let synced = chain::sync_wallet(&sender_session).await?;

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

    let mut rng = session.next_rng();
    let (recipe, _) = build_facade_transfer_recipe(&mut rng, synced, &outputs, &keys, &options)
        .map_err(|e| anyhow!("build_facade_transfer_recipe: {e}"))?;

    let stage = moonproof_node_client::SubmissionStage::InBlock;
    let event = chain::submit_signed_recipe(&sender_session, recipe, stage).await;
    session.forget_sync();
    let event = event?;
    Ok(event)
}

async fn submit_register_dust(
    session: &ReplSession,
) -> Result<moonproof_node_client::SubmissionEvent> {
    use moonproof_session::wallet::chain;

    let _turn = session.signing_turn().await?;
    let s = session.ensure_wallet().await?;
    let synced = session.refresh_sync().await?;
    let registration = chain::register_unregistered_night(
        &s,
        synced,
        moonproof_node_client::SubmissionStage::InBlock,
    )
    .await;
    session.forget_sync();
    match registration? {
        chain::DustRegistration::Registered { event, .. } => {
            // Resolve once the registered NIGHT has generated spendable
            // dust, as `moonproof wallet register-dust` does, so the
            // next deploy or call can pay its fee.
            chain::wait_for_dust_balance(&s, 1).await?;
            Ok(event)
        }
        chain::DustRegistration::NothingToRegister => Err(anyhow!(
            "nothing to register: every available NIGHT UTXO is already generating DUST"
        )),
    }
}

#[derive(serde::Serialize)]
#[serde(tag = "stage", rename_all_fields = "camelCase")]
enum SubmissionView {
    #[serde(rename = "submitted")]
    Submitted { tx_hash: String },
    #[serde(rename = "in-block")]
    InBlock {
        tx_hash: String,
        block_hash: String,
        block_height: u64,
    },
    #[serde(rename = "finalized")]
    Finalized {
        tx_hash: String,
        block_hash: String,
        block_height: u64,
    },
}

fn submission_to_js<'js>(
    ctx: &Ctx<'js>,
    event: moonproof_node_client::SubmissionEvent,
) -> rquickjs::Result<Value<'js>> {
    use moonproof_node_client::SubmissionEvent;
    let view = match event {
        SubmissionEvent::Submitted { tx_hash, .. } => SubmissionView::Submitted { tx_hash },
        SubmissionEvent::InBlock {
            tx_hash,
            block_hash,
            block_height,
            ..
        } => SubmissionView::InBlock {
            tx_hash,
            block_hash,
            block_height,
        },
        SubmissionEvent::Finalized {
            tx_hash,
            block_hash,
            block_height,
            ..
        } => SubmissionView::Finalized {
            tx_hash,
            block_hash,
            block_height,
        },
    };
    super::to_js(ctx, &view)
}
