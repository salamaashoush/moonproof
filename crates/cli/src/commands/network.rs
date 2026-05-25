//! `moonproof network` subcommand handlers.

use anyhow::{Context, Result};

use crate::cli::{
    NetworkArgs, NetworkCommand, NetworkFaucetArgs, NetworkListArgs, NetworkUseArgs, Scope,
};
use crate::config::{edit as config_edit, paths as config_paths, resolver};

pub fn run(args: NetworkArgs) -> Result<()> {
    match args.command {
        NetworkCommand::List(a) => list(&a),
        NetworkCommand::Use(a) => use_network(&a),
        NetworkCommand::Faucet(a) => faucet_request(a),
    }
}

fn faucet_request(args: NetworkFaucetArgs) -> Result<()> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .context("building tokio runtime")?;
    rt.block_on(faucet_request_async(args))
}

async fn faucet_request_async(args: NetworkFaucetArgs) -> Result<()> {
    use crate::wallet::{chain, unlock as ks_unlock};

    let network = chain::resolve_network(args.network.as_deref())?;
    let Some(api_url) = moonproof_wallet::session::faucet_url(&network.name) else {
        anyhow::bail!(
            "network `{}` has no published public faucet — only preview and preprod \
             are wired in. Use `moonproof faucet` on local-dev, or transfer from a \
             funded wallet on mainnet.",
            network.name
        );
    };
    let browser_url = moonproof_wallet::session::faucet_browser_url(&network.name)
        .unwrap_or_else(|| api_url.clone());

    if args.print_url {
        println!("Open the faucet in your browser:");
        println!("  {browser_url}");
        println!();
        println!("After solving the Cloudflare Turnstile challenge there, copy the");
        println!("`X-Captcha-Token` header from DevTools (Network → /api/drips request)");
        println!("and re-run with: moonproof network faucet --captcha <TOKEN>");
        return Ok(());
    }

    let captcha = args.captcha.ok_or_else(|| {
        anyhow::anyhow!(
            "`--captcha <TOKEN>` is required — the faucet endpoint is Cloudflare \
             Turnstile-gated. Run `moonproof network faucet --print-url` for the \
             browser page where you can solve the challenge and copy the token."
        )
    })?;

    let address = if let Some(addr) = args.address {
        addr
    } else {
        let name = args.keystore.ok_or_else(|| {
            anyhow::anyhow!(
                "pass `--address <BECH32>` or `--wallet <KEYSTORE>` to resolve the \
                 recipient address."
            )
        })?;
        let unlocked = ks_unlock::unlock_keystore(&name, false)?;
        let wallet =
            ks_unlock::with_seed_bytes(&unlocked, |seed| chain::derive_wallet(seed, &network))?;
        wallet.bech32_address
    };

    // Live-faucet API shape mirrors `faucet.<NETWORK>.midnight.network`'s
    // SPA — `POST /api/drips` with `{recipientAddress, amount}` + an
    // `X-Captcha-Token` header carrying a solved Cloudflare Turnstile
    // token. midnight-js's `testkit-js/src/client/faucet-client.ts`
    // documents an older shape (`{address, captchaToken}` + an
    // `x-turnstile-token` header) — the public faucet returns 404 for
    // that path now, so we follow the SPA's wire format.
    let body = serde_json::json!({
        "recipientAddress": address,
        "amount": args.amount,
    });
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(30))
        .build()
        .context("build reqwest client")?;
    let resp = client
        .post(&api_url)
        .header("Content-Type", "application/json")
        .header("X-Captcha-Token", &captcha)
        .body(body.to_string())
        .send()
        .await
        .context("POST to faucet")?;
    let status = resp.status();
    let text = resp.text().await.unwrap_or_default();
    if !status.is_success() {
        anyhow::bail!("faucet rejected request: HTTP {status} — {text}");
    }
    let parsed: serde_json::Value = serde_json::from_str(&text)
        .with_context(|| format!("faucet returned non-JSON body: {text}"))?;
    let drip_id = parsed
        .get("dripId")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| anyhow::anyhow!("faucet response missing `dripId`: {text}"))?
        .to_owned();
    println!("faucet drip submitted: dripId={drip_id}");
    println!("polling for confirmation (Ctrl+C to abort)...");
    poll_drip(&client, &api_url, &drip_id).await
}

async fn poll_drip(client: &reqwest::Client, api_url: &str, drip_id: &str) -> Result<()> {
    let status_url = format!("{api_url}/{drip_id}");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(180);
    loop {
        tokio::time::sleep(std::time::Duration::from_secs(5)).await;
        let resp = client
            .get(&status_url)
            .send()
            .await
            .context("GET drip status")?;
        let body = resp.text().await.unwrap_or_default();
        let parsed: serde_json::Value = match serde_json::from_str(&body) {
            Ok(v) => v,
            Err(_) => {
                eprintln!("non-JSON poll body, retrying: {body}");
                if std::time::Instant::now() > deadline {
                    anyhow::bail!("drip poll timed out before confirmation");
                }
                continue;
            }
        };
        match parsed.get("status").and_then(serde_json::Value::as_str) {
            Some("PENDING") => {
                if std::time::Instant::now() > deadline {
                    anyhow::bail!("drip poll timed out before confirmation");
                }
                continue;
            }
            Some("CONFIRMED") => {
                let tx_hash = parsed
                    .get("transactionHash")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("<unknown>");
                println!("drip confirmed: txHash={tx_hash}");
                return Ok(());
            }
            Some("FAILED") => {
                let err = parsed
                    .get("error")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("<no error message>");
                anyhow::bail!("drip failed: {err}");
            }
            other => anyhow::bail!("unexpected drip status {other:?}: {body}"),
        }
    }
}

fn list(args: &NetworkListArgs) -> Result<()> {
    let cfg = resolver::resolve()?;
    let active = cfg
        .merged
        .dev
        .as_ref()
        .and_then(|d| d.default_network.clone());

    if args.json {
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
        println!("{}", serde_json::to_string_pretty(&entries)?);
        return Ok(());
    }

    if cfg.merged.networks.is_empty() {
        println!("no networks configured");
        return Ok(());
    }
    for (name, sec) in &cfg.merged.networks {
        let mark = if active.as_deref() == Some(name.as_str()) {
            "*"
        } else {
            " "
        };
        let kind = sec.chain_kind.as_deref().unwrap_or("?");
        let node = sec.node_ws.as_deref().unwrap_or("-");
        println!("{mark} {name} ({kind}) {node}");
    }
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
    config_edit::set(&target, "dev.default_network", &args.name)
        .with_context(|| format!("writing dev.default_network in {}", target.display()))?;
    println!(
        "set [dev] default_network = {} in {}",
        args.name,
        target.display()
    );
    Ok(())
}
