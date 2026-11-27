//! `moonproof tx <sub>` — balance / prove / submit / sign a transaction,
//! plus the finalized-tx status lookup.
//!
//! The granular verbs mirror the wallet's Lace-style API
//! (`balanceTransaction` / `proveTransaction` / `submitTransaction` /
//! `signData`); each reuses an existing wallet primitive — no new
//! crypto. The canonical reference for the wire shapes is the
//! dApp-bridge surface in
//! `apps/moonproof_wallet/bridge/rust/src/api/dapp.rs`.
//!
//! I/O: the transaction flows as a tagged-serialized payload, hex
//! encoded — read from a positional argument, `--file <path>`, or
//! stdin; written as hex to stdout (or `--out <path>`). Pipe-friendly:
//! `build-tx | moonproof tx balance | moonproof tx prove | moonproof tx submit`.

use std::io::Read;
use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};
use moonproof_indexer_client::{
    HttpIndexerClient, IndexerError, PublicDataProvider, Transaction, TransactionOffset,
};
use moonproof_ledger::serialize::{tagged_deserialize, tagged_serialize};
use moonproof_node_client::{SubmissionEvent, SubmissionStage};
use moonproof_wallet::FinalizedTxHandles;

use crate::cli::{
    TxArgs, TxBalanceArgs, TxCommand, TxInspectArgs, TxProveArgs, TxSendArgs, TxSignArgs,
    TxStatusArgs, TxSubmitArgs, WaitMode,
};
use crate::config::resolver::resolve;
use crate::wallet::{chain, unlock as ks_unlock};

/// Poll cadence + budget for `--watch` (submit/send tail the indexer
/// until the tx is indexed). The indexer lags block-inclusion by up to
/// a few minutes on public networks.
const WATCH_POLL_INTERVAL: Duration = Duration::from_secs(5);
const WATCH_TIMEOUT: Duration = Duration::from_secs(300);

pub fn run(args: TxArgs, no_keychain: bool) -> Result<()> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .context("building tokio runtime")?;
    rt.block_on(async move {
        match args.command {
            TxCommand::Status(a) => status(a).await,
            TxCommand::Balance(a) => Box::pin(balance(a, no_keychain)).await,
            TxCommand::Prove(a) => prove(a).await,
            TxCommand::Submit(a) => submit(a).await,
            TxCommand::Sign(a) => sign(&a, no_keychain),
            TxCommand::Send(a) => Box::pin(send(a, no_keychain)).await,
            TxCommand::Inspect(a) => inspect_proven_tx_cmd(&a),
        }
    })
}

// ---------------------------------------------------------------- inspect

/// Decode and inspect a tagged-serialized `ProvenTx` from hex, a file path
/// (hex text or raw binary), or stdin (`-`).
pub fn inspect_proven_tx_cmd(args: &TxInspectArgs) -> Result<()> {
    let raw_bytes = read_proven_tx_input(args.tx.as_deref(), args.file.as_deref())?;
    let tx = moonproof_dapp::tx::decode_proven_tx_bytes(&raw_bytes)
        .map_err(|e| anyhow!("decode ProvenTx: {e}"))?;
    let inspection = moonproof_dapp::tx::inspect_proven_tx(&tx);
    let json = crate::output::is_json(args.json);

    if json {
        let intents_json: Vec<serde_json::Value> = inspection
            .intents
            .iter()
            .enumerate()
            .map(|(index, intent)| {
                let actions: Vec<serde_json::Value> = intent
                    .actions
                    .iter()
                    .map(|a| match a {
                        moonproof_dapp::tx::TxActionSummary::Call {
                            address,
                            entry_point,
                        } => serde_json::json!({
                            "kind": "call",
                            "contract_address": hex::encode(address),
                            "entry_point": entry_point,
                        }),
                        moonproof_dapp::tx::TxActionSummary::Deploy => {
                            serde_json::json!({ "kind": "deploy" })
                        }
                        moonproof_dapp::tx::TxActionSummary::Maintain => {
                            serde_json::json!({ "kind": "maintain" })
                        }
                    })
                    .collect();
                serde_json::json!({
                    "index": index,
                    "has_unshielded_offer": intent.has_unshielded_offer,
                    "has_dust_actions": intent.has_dust_actions,
                    "actions": actions,
                })
            })
            .collect();
        crate::output::print_json(&serde_json::json!({
            "kind": "ProvenTx",
            "byte_len": raw_bytes.len(),
            "is_claim_rewards": inspection.is_claim_rewards,
            "has_shielded_offers": inspection.has_shielded_offers,
            "intent_count": inspection.intents.len(),
            "intents": intents_json,
        }))?;
        return Ok(());
    }

    let mut kv = crate::output::Kv::new();
    kv.row("kind", "ProvenTx");
    kv.row("bytes", raw_bytes.len().to_string());
    kv.row("claim_rewards", inspection.is_claim_rewards.to_string());
    kv.row(
        "shielded_offers",
        inspection.has_shielded_offers.to_string(),
    );
    kv.row("intents", inspection.intents.len().to_string());
    kv.print();

    for (intent_idx, intent) in inspection.intents.iter().enumerate() {
        println!();
        crate::output::section(&format!(
            "Intent #{intent_idx} ({} action(s), unshielded_offer={}, dust_actions={})",
            intent.actions.len(),
            intent.has_unshielded_offer,
            intent.has_dust_actions,
        ));
        for (idx, action) in intent.actions.iter().enumerate() {
            match action {
                moonproof_dapp::tx::TxActionSummary::Call {
                    address,
                    entry_point,
                } => {
                    let ep = entry_point.as_deref().unwrap_or("<non-utf8>");
                    println!(
                        "  [{idx}] call {}::{}",
                        crate::output::style::bold(&hex::encode(address)),
                        ep
                    );
                }
                moonproof_dapp::tx::TxActionSummary::Deploy => {
                    println!("  [{idx}] deploy");
                }
                moonproof_dapp::tx::TxActionSummary::Maintain => {
                    println!("  [{idx}] maintain");
                }
            }
        }
    }
    Ok(())
}

fn read_proven_tx_input(
    positional: Option<&str>,
    file: Option<&std::path::Path>,
) -> Result<Vec<u8>> {
    if let Some(path) = file {
        let raw = std::fs::read(path)
            .with_context(|| format!("reading proven tx from {}", path.display()))?;
        return decode_hex_or_raw(&raw);
    }
    match positional {
        Some("-") | None => {
            let mut buf = Vec::new();
            std::io::stdin()
                .read_to_end(&mut buf)
                .context("reading proven tx from stdin")?;
            if buf.is_empty() {
                bail!("no transaction provided — pass hex, a file path, --file <path>, or stdin");
            }
            decode_hex_or_raw(&buf)
        }
        Some(value) => {
            let path = std::path::Path::new(value);
            if path.is_file() {
                let raw = std::fs::read(path)
                    .with_context(|| format!("reading proven tx from {}", path.display()))?;
                return decode_hex_or_raw(&raw);
            }
            let trimmed = value.trim().trim_start_matches("0x");
            hex::decode(trimmed)
                .map_err(|e| anyhow!("input is neither an existing file nor valid hex: {e}"))
        }
    }
}

fn decode_hex_or_raw(raw: &[u8]) -> Result<Vec<u8>> {
    if let Ok(text) = std::str::from_utf8(raw) {
        let trimmed = text.trim().trim_start_matches("0x");
        if !trimmed.is_empty()
            && trimmed.len().is_multiple_of(2)
            && trimmed.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return hex::decode(trimmed).context("decoding hex transaction payload");
        }
    }
    Ok(raw.to_vec())
}

// ---------------------------------------------------------------- status

async fn status(args: TxStatusArgs) -> Result<()> {
    let network = chain::resolve_network(args.network.as_deref())?;
    let client = HttpIndexerClient::new(&network.indexer_http)
        .map_err(|e| anyhow!("build indexer client: {e}"))?;
    let needle = read_needle(&args.hash)?;

    let tx = if args.watch {
        wait_for_transaction(&client, &needle, args.timeout, &network.name).await?
    } else {
        lookup_transaction(&client, &needle, &network.name).await?
    };

    render_tx(&tx, crate::output::is_json(args.json))
}

// ---------------------------------------------------------------- balance

async fn balance(args: TxBalanceArgs, no_keychain: bool) -> Result<()> {
    use moonproof_wallet::{balance_dust_fee, has_dust_balancing_intent, UnprovenTransaction};

    let bytes = read_tx_bytes(args.tx.as_deref(), args.file.as_deref())?;
    let tx: UnprovenTransaction =
        tagged_deserialize(&bytes[..]).map_err(|e| anyhow!("deserialize unproven tx: {e}"))?;

    // A tx that already carries a dust-fee intent (e.g. a contract-
    // runtime call, which balances its own fee at the preimage stage)
    // must not be balanced again — double-balancing produces a
    // node-rejected tx. Pass it through untouched. `tx balance` is for
    // the wallet/dApp unproven shape that has no fee intent yet.
    if has_dust_balancing_intent(&tx) {
        eprintln!(
            "note: transaction already carries a dust-fee intent; passing through unchanged \
             (contract-runtime calls balance their own fee — `tx balance` targets wallet/dApp txs)"
        );
        return emit_tx_artifact(
            &hex::encode(&bytes),
            args.out.as_deref(),
            crate::output::is_json(args.json),
        );
    }

    let cfg = resolve()?;
    let name = super::deploy::resolve_keystore_name(&cfg, args.keystore.as_deref())?;
    let unlocked = ks_unlock::unlock_keystore(&name, no_keychain)?;
    let network = chain::resolve_network(args.network.as_deref())?;
    let wallet =
        ks_unlock::with_seed_bytes(&unlocked, |seed| chain::derive_wallet(seed, &network))?;
    let node = chain::connect_node(&network).await?;
    let session = chain::WalletSession {
        network,
        wallet,
        node,
    };
    let synced = chain::sync_wallet(&session).await?;

    let mut rng = rand::rngs::OsRng;
    let block_ts = synced.chain_tip_ts();
    let dust_sk = session.wallet.dust_secret_key();
    let network_label = session.network.network_id.as_str().to_owned();
    let (_new_dust, balanced) = balance_dust_fee(
        &mut rng,
        synced.dust.clone(),
        &dust_sk,
        &tx,
        &moonproof_wallet::FeeContext {
            current_time: block_ts,
            ttl: chain::ttl_from(block_ts),
            network_id: &network_label,
            ledger_parameters: synced.ledger_parameters(),
        },
    )
    .map_err(|e| anyhow!("balance_dust_fee: {e}"))?;

    let mut out = Vec::with_capacity(bytes.len() + 1024);
    tagged_serialize(&balanced, &mut out).map_err(|e| anyhow!("serialize balanced tx: {e}"))?;
    emit_tx_artifact(
        &hex::encode(out),
        args.out.as_deref(),
        crate::output::is_json(args.json),
    )
}

// ---------------------------------------------------------------- prove

async fn prove(args: TxProveArgs) -> Result<()> {
    use moonproof_wallet::session::{finalize_with_backend, ProvingBackend};
    use moonproof_wallet::{serialize_finalized, UnprovenTransaction, UnprovenTransactionRecipe};

    let bytes = read_tx_bytes(args.tx.as_deref(), args.file.as_deref())?;
    let network = chain::resolve_network(args.network.as_deref())?;

    let tx: UnprovenTransaction =
        tagged_deserialize(&bytes[..]).map_err(|e| anyhow!("deserialize unproven tx: {e}"))?;
    let recipe = UnprovenTransactionRecipe { transaction: tx };

    let backend = ProvingBackend::for_network(&network);
    let finalized = finalize_with_backend(recipe, &backend)
        .await
        .context("prove transaction")?;
    let out =
        serialize_finalized(&finalized).map_err(|e| anyhow!("serialize finalized tx: {e}"))?;
    emit_tx_artifact(
        &hex::encode(out),
        args.out.as_deref(),
        crate::output::is_json(args.json),
    )
}

// ---------------------------------------------------------------- submit

async fn submit(args: TxSubmitArgs) -> Result<()> {
    use moonproof_wallet::{submit_finalized, SubmissionOptions};

    let bytes = read_tx_bytes(args.tx.as_deref(), args.file.as_deref())?;
    let network = chain::resolve_network(args.network.as_deref())?;
    moonproof_session::wallet::confirm::confirm_irreversible_op(
        &network,
        "submit transaction on mainnet",
    )?;
    let node = chain::connect_node(&network).await?;
    let stage = resolve_stage(args.wait, &network);
    let event = submit_finalized(node.as_ref(), bytes, SubmissionOptions { stage })
        .await
        .map_err(|e| anyhow!("submit_finalized: {e}"))?;
    moonproof_wallet::session::wait_until_indexed(&network.indexer_http, &event).await?;

    report_submission(
        &event,
        &network,
        args.watch,
        crate::output::is_json(args.json),
    )
    .await
}

// ---------------------------------------------------------------- sign

fn sign(args: &TxSignArgs, no_keychain: bool) -> Result<()> {
    use moonproof_wallet::signing::signing_key_from_seed;
    use moonproof_wallet::{sign_data, DataEncoding};

    if args.key_type != "unshielded" {
        bail!(
            "unsupported --key-type `{}` (only `unshielded` is supported)",
            args.key_type
        );
    }
    let payload = read_source(args.payload.as_deref(), args.file.as_deref())?;
    let decoded = DataEncoding::from_label(&args.encoding)
        .decode(&payload)
        .map_err(|e| anyhow!("decode payload ({}): {e}", args.encoding))?;

    let cfg = resolve()?;
    let name = super::deploy::resolve_keystore_name(&cfg, args.keystore.as_deref())?;
    let unlocked = ks_unlock::unlock_keystore(&name, no_keychain)?;
    let output = ks_unlock::with_seed_bytes(&unlocked, |seed| {
        let sk =
            signing_key_from_seed(seed, 0, 0).map_err(|e| anyhow!("derive signing key: {e}"))?;
        sign_data(&sk, &decoded).map_err(|e| anyhow!("sign_data: {e}"))
    })?;

    // Output is identical to `wallet sign` — same operation, same keys.
    if crate::output::is_json(args.json) {
        println!(
            "{}",
            serde_json::json!({
                "data_hex": output.data_hex,
                "signature_hex": output.signature_hex,
                "verifying_key_hex": output.verifying_key_hex,
                "scheme": output.scheme,
            })
        );
    } else {
        println!("data_hex          {}", output.data_hex);
        println!("signature_hex     {}", output.signature_hex);
        println!("verifying_key_hex {}", output.verifying_key_hex);
        println!("scheme            {}", output.scheme);
    }
    Ok(())
}

// ---------------------------------------------------------------- send

async fn send(args: TxSendArgs, no_keychain: bool) -> Result<()> {
    use moonproof_wallet::{balance_dust_fee, UnprovenTransaction, UnprovenTransactionRecipe};

    let bytes = read_tx_bytes(args.tx.as_deref(), args.file.as_deref())?;
    let cfg = resolve()?;
    let name = super::deploy::resolve_keystore_name(&cfg, args.keystore.as_deref())?;
    let unlocked = ks_unlock::unlock_keystore(&name, no_keychain)?;
    let network = chain::resolve_network(args.network.as_deref())?;
    moonproof_session::wallet::confirm::confirm_irreversible_op(
        &network,
        "balance, prove, and submit transaction on mainnet",
    )?;
    let wallet =
        ks_unlock::with_seed_bytes(&unlocked, |seed| chain::derive_wallet(seed, &network))?;
    let node = chain::connect_node(&network).await?;
    let session = chain::WalletSession {
        network,
        wallet,
        node,
    };
    let synced = chain::sync_wallet(&session).await?;

    let tx: UnprovenTransaction =
        tagged_deserialize(&bytes[..]).map_err(|e| anyhow!("deserialize unproven tx: {e}"))?;

    let mut rng = rand::rngs::OsRng;
    let block_ts = synced.chain_tip_ts();
    let dust_sk = session.wallet.dust_secret_key();
    let network_label = session.network.network_id.as_str().to_owned();
    let (_new_dust, balanced) = balance_dust_fee(
        &mut rng,
        synced.dust.clone(),
        &dust_sk,
        &tx,
        &moonproof_wallet::FeeContext {
            current_time: block_ts,
            ttl: chain::ttl_from(block_ts),
            network_id: &network_label,
            ledger_parameters: synced.ledger_parameters(),
        },
    )
    .map_err(|e| anyhow!("balance_dust_fee: {e}"))?;

    // `submit_signed_recipe` runs the rest of the wallet's pipeline —
    // sign_recipe → finalize (in-process prover) → submit → record into
    // the pending-tx + tx-history stores — exactly as `wallet transfer`.
    let recipe = UnprovenTransactionRecipe {
        transaction: balanced,
    };
    let stage = resolve_stage(args.wait, &session.network);
    let event = chain::submit_signed_recipe(&session, recipe, stage).await?;

    report_submission(
        &event,
        &session.network,
        args.watch,
        crate::output::is_json(args.json),
    )
    .await
}

// ---------------------------------------------------------------- output

/// Print a submission result with indexer-resolvable handles, then —
/// when `watch` — poll the indexer until the tx is indexed and print
/// its decoded status. Stdout stays single-valued: without `--watch`
/// the submission summary is the payload; with `--watch` the summary
/// goes to stderr and the decoded transaction becomes the payload.
async fn report_submission(
    event: &SubmissionEvent,
    network: &chain::NetworkConfig,
    watch: bool,
    json: bool,
) -> Result<()> {
    let handles = moonproof_wallet::finalized_tx_handles(event.tx_bytes())
        .map_err(|e| anyhow!("compute tx handles: {e}"))?;

    if !watch {
        render_submission(event, &handles, &network.name, json);
        return Ok(());
    }

    // Watching: the decoded, indexed transaction is the real payload.
    eprintln!("{}", submission_summary(event, &handles));
    eprintln!(
        "waiting for the indexer to index tx 0x{} (up to {}s)...",
        handles.tx_hash,
        WATCH_TIMEOUT.as_secs()
    );
    let client = HttpIndexerClient::new(&network.indexer_http)
        .map_err(|e| anyhow!("build indexer client: {e}"))?;
    let tx = wait_for_transaction(&client, &handles.tx_hash, WATCH_TIMEOUT, &network.name).await?;
    render_tx(&tx, json)
}

/// Human-readable one-liner for the `--watch` stderr note.
fn submission_summary(event: &SubmissionEvent, handles: &FinalizedTxHandles) -> String {
    match event.block() {
        Some((block_hash, height)) => format!(
            "{}: tx 0x{} (extrinsic {}, block {block_hash} height {height})",
            event.stage().as_tag(),
            handles.tx_hash,
            event.tx_hash(),
        ),
        None => format!(
            "{}: tx 0x{} (extrinsic {})",
            event.stage().as_tag(),
            handles.tx_hash,
            event.tx_hash(),
        ),
    }
}

/// Full submission output (used when not watching). JSON hashes are
/// bare hex (no `0x`, matching the indexer + deployment cache); human
/// output prefixes `0x`.
fn render_submission(
    event: &SubmissionEvent,
    handles: &FinalizedTxHandles,
    network_name: &str,
    json: bool,
) {
    let stage = event.stage().as_tag();
    let block = event.block();
    if json {
        let mut obj = serde_json::json!({
            "stage": stage,
            "network": network_name,
            "tx_hash": handles.tx_hash,
            "identifiers": handles.identifiers,
            "extrinsic_hash": event.tx_hash().trim_start_matches("0x"),
        });
        if let Some((block_hash, height)) = block {
            obj["block_hash"] =
                serde_json::Value::String(block_hash.trim_start_matches("0x").to_owned());
            obj["block_height"] = serde_json::Value::Number(height.into());
        }
        println!("{}", serde_json::to_string_pretty(&obj).unwrap_or_default());
        return;
    }
    println!("submitted ({stage}):");
    println!(
        "  tx hash:    0x{}   (look up with `moonproof tx status`)",
        handles.tx_hash.trim_start_matches("0x")
    );
    if !handles.identifiers.is_empty() {
        println!("  identifiers:");
        for id in &handles.identifiers {
            println!("    - 0x{}", id.trim_start_matches("0x"));
        }
    }
    println!(
        "  extrinsic:  0x{}",
        event.tx_hash().trim_start_matches("0x")
    );
    if let Some((block_hash, height)) = block {
        println!(
            "  block:      0x{} (height {height})",
            block_hash.trim_start_matches("0x")
        );
    }
}

/// Print a decoded indexer transaction (human or JSON). Shared by
/// `tx status` and the `--watch` tail.
fn render_tx(tx: &Transaction, json: bool) -> Result<()> {
    if json {
        println!("{}", serde_json::to_string_pretty(tx)?);
        return Ok(());
    }
    println!("tx 0x{}", tx.hash);
    println!("  kind:             {:?}", tx.kind);
    println!(
        "  block:            {} (hash 0x{})",
        tx.block.height, tx.block.hash
    );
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

// ---------------------------------------------------------------- lookup

/// Try to resolve a transaction by its 32-byte ledger hash, then by a
/// 33-byte identifier — mirrors the block explorer
/// (`midnight-explorer/src/lib/indexer.ts`). Returns the first match,
/// or `(None, last indexer error)` when neither offset matched.
///
/// Note: this resolves the **ledger** tx hash / identifiers, not the
/// Substrate extrinsic hash — those live in different hash domains.
/// The submission verbs print the ledger hash precisely so it round-
/// trips through here.
async fn try_lookup(
    client: &HttpIndexerClient,
    needle: &str,
) -> (Option<Transaction>, Option<IndexerError>) {
    let mut last_err = None;
    for offset in [
        TransactionOffset::Hash(needle.to_owned()),
        TransactionOffset::Identifier(needle.to_owned()),
    ] {
        match client.transactions(offset).await {
            Ok(txs) => {
                if let Some(first) = txs.into_iter().next() {
                    return (Some(first), None);
                }
            }
            // Wrong width for this offset kind (or a transient query
            // error) — remember it and try the next kind.
            Err(e) => last_err = Some(e),
        }
    }
    (None, last_err)
}

async fn lookup_transaction(
    client: &HttpIndexerClient,
    raw: &str,
    network_name: &str,
) -> Result<Transaction> {
    let needle = normalize(raw);
    match try_lookup(client, &needle).await {
        (Some(tx), _) => Ok(tx),
        (None, Some(e)) => bail!(
            "no transaction found for {raw} on network `{network_name}` \
             (looked up by hash and identifier); last indexer error: {e}"
        ),
        (None, None) => bail!(
            "no transaction found for {raw} on network `{network_name}` \
             (looked up by hash and identifier)"
        ),
    }
}

async fn wait_for_transaction(
    client: &HttpIndexerClient,
    raw: &str,
    timeout: Duration,
    network_name: &str,
) -> Result<Transaction> {
    let needle = normalize(raw);
    let deadline = tokio::time::Instant::now() + timeout;
    loop {
        let (found, err) = try_lookup(client, &needle).await;
        if let Some(tx) = found {
            return Ok(tx);
        }
        if tokio::time::Instant::now() >= deadline {
            let suffix = err.map_or_default(|e| format!("; last indexer error: {e}"));
            bail!(
                "timed out after {}s waiting for {raw} to be indexed on `{network_name}`{suffix}",
                timeout.as_secs()
            );
        }
        tokio::time::sleep(WATCH_POLL_INTERVAL).await;
    }
}

fn normalize(raw: &str) -> String {
    raw.trim().trim_start_matches("0x").to_owned()
}

// ---------------------------------------------------------------- helpers

/// Map the CLI `--wait` flag to a node-client submission stage,
/// defaulting to the network-appropriate stage when omitted.
fn resolve_stage(wait: Option<WaitMode>, network: &chain::NetworkConfig) -> SubmissionStage {
    match wait {
        Some(WaitMode::Submitted) => SubmissionStage::Submitted,
        Some(WaitMode::InBlock) => SubmissionStage::InBlock,
        Some(WaitMode::Finalized) => SubmissionStage::Finalized,
        None => moonproof_wallet::session::default_submission_stage(network),
    }
}

/// Resolve a status needle from the argument, reading stdin when it is
/// `-` (so `tx submit --json | jq -r .tx_hash | tx status -` works).
fn read_needle(hash: &str) -> Result<String> {
    if hash.trim() == "-" {
        let mut buf = String::new();
        std::io::stdin()
            .read_to_string(&mut buf)
            .context("read hash from stdin")?;
        return Ok(buf.trim().to_owned());
    }
    Ok(hash.to_owned())
}

/// Resolve a text payload from the positional argument, `--file`
/// (`-` = stdin), or — when neither is given — stdin. Pipe-friendly:
/// the default source is stdin so transactions can be streamed between
/// `tx` verbs.
fn read_source(arg: Option<&str>, file: Option<&str>) -> Result<String> {
    if let Some(a) = arg {
        return Ok(a.to_owned());
    }
    match file {
        Some(f) if f != "-" => std::fs::read_to_string(f).with_context(|| format!("read {f}")),
        _ => {
            let mut buf = String::new();
            std::io::stdin()
                .read_to_string(&mut buf)
                .context("read stdin")?;
            Ok(buf)
        }
    }
}

/// Read a transaction from arg / `--file` / stdin and return its raw
/// bytes. A positional argument is always hex. File / stdin input is
/// auto-detected: ASCII-hex text is hex-decoded, anything else is used
/// verbatim — so `contract call --emit-tx - | moonproof tx submit`
/// (raw tagged bytes) and `... | tx balance` (hex) both just work.
fn read_tx_bytes(arg: Option<&str>, file: Option<&str>) -> Result<Vec<u8>> {
    if let Some(a) = arg {
        return hex::decode(normalize(a)).context("decode transaction hex");
    }
    let raw = match file {
        Some(f) if f != "-" => std::fs::read(f).with_context(|| format!("read {f}"))?,
        _ => {
            let mut buf = Vec::new();
            std::io::stdin()
                .read_to_end(&mut buf)
                .context("read stdin")?;
            buf
        }
    };
    Ok(decode_maybe_hex(raw))
}

/// Decode `raw` as hex when it is ASCII-hex text (optionally `0x`-
/// prefixed, whitespace-trimmed); otherwise return it verbatim. Tagged
/// transaction bytes begin with the ASCII `midnight:` tag, whose
/// non-hex characters keep raw payloads from false-positiving as hex.
fn decode_maybe_hex(raw: Vec<u8>) -> Vec<u8> {
    if let Ok(s) = std::str::from_utf8(&raw) {
        let trimmed = s.trim();
        let body = trimmed.strip_prefix("0x").unwrap_or(trimmed);
        if !body.is_empty() && body.len() % 2 == 0 && body.bytes().all(|b| b.is_ascii_hexdigit()) {
            if let Ok(decoded) = hex::decode(body) {
                return decoded;
            }
        }
    }
    raw
}

/// Emit a hex transaction artifact: write raw hex to `--out` (`-` =
/// stdout) when given, else print to stdout — bare hex, or
/// `{ "tx": "<hex>" }` under `--json`.
fn emit_tx_artifact(hex_str: &str, out: Option<&str>, json: bool) -> Result<()> {
    if let Some(path) = out {
        if path != "-" {
            std::fs::write(path, hex_str).with_context(|| format!("write {path}"))?;
            eprintln!("wrote {} hex char(s) to {path}", hex_str.len());
            return Ok(());
        }
    }
    if json {
        println!("{}", serde_json::json!({ "tx": hex_str }));
    } else {
        println!("{hex_str}");
    }
    Ok(())
}
