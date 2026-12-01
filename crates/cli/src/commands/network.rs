//! `moonproof network` subcommand handlers.

use std::collections::BTreeMap;
use std::io::{self, BufRead, IsTerminal, Write};

use anyhow::{Context, Result};

use crate::cli::{NetworkArgs, NetworkCommand, NetworkListArgs, NetworkUseArgs, Scope};
use crate::config::{edit as config_edit, paths as config_paths, resolver};
use crate::output;

pub fn run(args: NetworkArgs) -> Result<()> {
    match args.command {
        NetworkCommand::List(a) => list(&a),
        NetworkCommand::Use(a) => use_network(&a),
    }
}

pub(crate) async fn request_public_faucet(
    network: &crate::wallet::chain::NetworkConfig,
    address: Option<String>,
    keystore: Option<String>,
    no_wait: bool,
    timeout: u64,
    no_keychain: bool,
) -> Result<()> {
    use crate::wallet::{chain, unlock as ks_unlock};

    let Some(browser_url) = moonproof_wallet::session::faucet_browser_url(&network.name) else {
        anyhow::bail!(
            "network `{}` has no published public faucet — only preview and preprod \
             are wired in. Use `moonproof faucet` on localdev, or transfer from a \
             funded wallet on mainnet.",
            network.name
        );
    };

    let address = if let Some(addr) = address {
        addr
    } else {
        let name = keystore.ok_or_else(|| {
            anyhow::anyhow!(
                "pass `--address <BECH32>` or `--wallet <NAME>` to resolve the \
                 recipient address."
            )
        })?;
        let unlocked = ks_unlock::unlock_keystore(&name, no_keychain)?;
        let wallet =
            ks_unlock::with_seed_bytes(&unlocked, |seed| chain::derive_wallet(seed, network))?;
        wallet.bech32_address
    };

    // The public faucet endpoints are Cloudflare-Turnstile-gated, so the
    // drip can't be requested headless — the operator solves the
    // challenge in the browser. We hand them the address + URL, then poll
    // the indexer (address-only, no keystore) until the funds land.
    output::banner("Public Faucet", Some(&network.name));
    println!();
    println!(
        "  {} Open:  {}",
        output::style::bold_cyan("1."),
        output::style::underline(&browser_url)
    );
    println!(
        "  {} Paste this recipient address:",
        output::style::bold_cyan("2.")
    );
    println!("     {}", output::style::hash(&address));
    println!(
        "  {} Solve the Cloudflare challenge and submit the drip.",
        output::style::bold_cyan("3.")
    );
    println!();

    if no_wait {
        output::hint(
            "skipping the wait (--no-wait). Run `moonproof faucet` or `moonproof wallet balance` to confirm arrival.",
        );
        return Ok(());
    }

    if !moonproof_session::wallet::confirm::assume_yes() && io::stdin().is_terminal() {
        print!(
            "{} ",
            output::style::dim("Press Enter once the drip is submitted (Ctrl+C to abort)...")
        );
        io::stdout().flush().ok();
        let mut line = String::new();
        io::stdin().lock().read_line(&mut line)?;
    }

    output::einfo(&format!(
        "polling {} for drip {}",
        output::err_style::cyan(&network.indexer_http),
        output::err_style::dim(&format!("(timeout {timeout}s)..."))
    ));
    let balances = poll_unshielded_arrival(
        &network.indexer_http,
        &address,
        std::time::Duration::from_secs(timeout),
    )
    .await?;
    report_arrival(&balances);
    Ok(())
}

/// Native NIGHT's on-the-wire unshielded token type (the all-zero
/// 32-byte token id) as the indexer reports it.
const NIGHT_TOKEN_HEX: &str = "0000000000000000000000000000000000000000000000000000000000000000";

/// Poll the indexer for the address's unshielded balance until any token
/// shows a positive balance or the deadline passes. Address-only — needs
/// no keystore, matching the address-copy faucet flow.
async fn poll_unshielded_arrival(
    indexer_http: &str,
    address: &str,
    timeout: std::time::Duration,
) -> Result<BTreeMap<String, i128>> {
    let deadline = std::time::Instant::now() + timeout;
    loop {
        let balances = drain_unshielded_once(indexer_http, address).await?;
        if balances.values().any(|v| *v > 0) {
            return Ok(balances);
        }
        if std::time::Instant::now() >= deadline {
            anyhow::bail!(
                "no funds detected at {address} within {}s — the drip may still be \
                 pending. Re-run `moonproof faucet` or check \
                 `moonproof wallet balance`.",
                timeout.as_secs()
            );
        }
        tokio::time::sleep(std::time::Duration::from_secs(5)).await;
    }
}

/// Drain one full historical replay of the address's
/// `unshieldedTransactions` subscription and net created − spent value
/// per token type.
///
/// The indexer interleaves `UnshieldedTransactionsProgress` sentinels
/// with the real ticks and may emit a progress sentinel *before* the
/// historical transactions (observed on preview). So we mirror the
/// wallet sync's watermark: track the highest seen tip and the highest
/// applied tx id, and stop only once we've caught up (`last_applied >=
/// highest_seen`) — falling back to an idle read-timeout. Breaking on
/// the first progress tick would miss funds that arrive in later ticks.
async fn drain_unshielded_once(
    indexer_http: &str,
    address: &str,
) -> Result<BTreeMap<String, i128>> {
    use futures::StreamExt;

    let mut stream =
        moonproof_indexer_client::subscribe_unshielded_transactions(indexer_http, address, None)
            .await
            .context("open unshieldedTransactions subscription")?;
    let mut balances: BTreeMap<String, i128> = BTreeMap::new();
    let mut highest_seen: i64 = 0;
    let mut last_applied: i64 = 0;
    loop {
        // Bound each read so a quiet server can't hang the poll; an idle
        // read-timeout means "caught up" and returns what we accrued.
        let next = tokio::time::timeout(std::time::Duration::from_secs(8), stream.next()).await;
        let event = match next {
            Ok(Some(item)) => item.context("unshieldedTransactions stream")?,
            Ok(None) | Err(_) => break,
        };
        if event.is_progress() {
            if let Some(h) = event.highest_transaction_id {
                highest_seen = highest_seen.max(h);
            }
            if highest_seen > 0 && last_applied >= highest_seen {
                break;
            }
            continue;
        }
        if let Some(id) = event.transaction_id {
            last_applied = last_applied.max(id);
        }
        if event.status.as_deref() != Some("FAILURE") {
            for utxo in &event.created_utxos {
                if let Ok(v) = utxo.value.parse::<i128>() {
                    *balances.entry(utxo.token_type.clone()).or_default() += v;
                }
            }
            for utxo in &event.spent_utxos {
                if let Ok(v) = utxo.value.parse::<i128>() {
                    *balances.entry(utxo.token_type.clone()).or_default() -= v;
                }
            }
        }
        if highest_seen > 0 && last_applied >= highest_seen {
            break;
        }
    }
    Ok(balances)
}

fn report_arrival(balances: &BTreeMap<String, i128>) {
    output::success("funds confirmed");
    let mut kv = output::Kv::new().indent(2);
    for (token, amount) in balances {
        if *amount <= 0 {
            continue;
        }
        if token == NIGHT_TOKEN_HEX {
            // Indexer reports raw Stars (1 NIGHT = 1e6); show the NIGHT value.
            let stars = u128::try_from(*amount).unwrap_or(0);
            kv.row(
                "NIGHT",
                output::style::amount(&format!("{} NIGHT", moonproof_wallet::format_night(stars))),
            );
        } else {
            kv.row(token, output::style::amount(&amount.to_string()));
        }
    }
    kv.print();
}

fn list(_args: &NetworkListArgs) -> Result<()> {
    let cfg = resolver::resolve()?;
    let active = cfg.merged.default_network.clone();

    if output::is_json(false) {
        let entries: Vec<_> = cfg
            .merged
            .networks
            .iter()
            .map(|(name, sec)| {
                serde_json::json!({
                    "name": name,
                    "active": active.as_deref() == Some(name.as_str()),
                    "node_ws": sec.node_ws,
                    "indexer_http": sec.indexer_http,
                    "proof_server_url": sec.proof_server_url,
                    "chain_kind": sec.chain_kind,
                })
            })
            .collect();
        output::print_json(&entries)?;
        return Ok(());
    }

    if cfg.merged.networks.is_empty() {
        output::hint("no networks configured");
        return Ok(());
    }
    let mut table = output::Table::new(&["", "network", "kind", "node", "indexer"]);
    for (name, sec) in &cfg.merged.networks {
        let is_active = active.as_deref() == Some(name.as_str());
        let mark = if is_active {
            output::style::green("*")
        } else {
            " ".to_owned()
        };
        let styled_name = if is_active {
            output::style::bold(name)
        } else {
            name.clone()
        };
        let kind = sec.chain_kind.as_deref().unwrap_or("?");
        let node = sec.node_ws.as_deref().unwrap_or("—");
        let indexer = sec.indexer_http.as_deref().unwrap_or("—");
        table.row([
            mark,
            styled_name,
            output::style::dim(kind),
            node.to_owned(),
            output::style::dim(indexer),
        ]);
    }
    table.print();
    Ok(())
}

fn use_network(args: &NetworkUseArgs) -> Result<()> {
    let cfg = resolver::resolve()?;
    if !cfg.merged.networks.contains_key(&args.name) {
        let known: Vec<&String> = cfg.merged.networks.keys().collect();
        anyhow::bail!(
            "no network named {} in [networks.*] (known: {:?}); \
             declare it under [networks.{}] in moonproof.toml first",
            args.name,
            known,
            args.name
        );
    }
    let target = match args.scope {
        Scope::User => config_paths::user_path()?,
        Scope::Project => config_paths::project_path()?.ok_or_else(|| {
            anyhow::anyhow!(
                "no project moonproof.toml found in current dir or any ancestor; \
                 run `moonproof network use --scope user {}` to set a user-scope default",
                args.name
            )
        })?,
    };
    config_edit::set(&target, "default_network", &args.name)
        .with_context(|| format!("writing default_network in {}", target.display()))?;
    if output::is_json(false) {
        output::print_json(&serde_json::json!({
            "network": args.name,
            "scope": format!("{:?}", args.scope).to_lowercase(),
            "config_path": target.display().to_string(),
        }))?;
    } else {
        output::success(&format!(
            "active network set to {} {}",
            output::style::bold(&args.name),
            output::style::dim(&format!("({})", target.display()))
        ));
    }
    Ok(())
}
