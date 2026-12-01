//! `moonproof profile` — profile compiled Compact circuits (Halo2 `k`,
//! rows, headroom, key sizes, ZKIR opcode histograms), 5-dimensional
//! block-budget usage, incremental deploy passes, and exact ledger DUST
//! fees, with deterministic `.moonproof-profile` diffing and CI gating.

use std::collections::BTreeMap;
use std::path::Path;

use anyhow::{anyhow, bail, Context, Result};
use moonproof_codegen_core::load_typed_contract_ir;
use moonproof_contracts::profile::{
    diff_snapshots, profile_contract_dir, CircuitDiff, ContractProfile, CostDimension,
    DeployProfile, ProfileOptions, SnapshotDiff, SnapshotFile, SnapshotPolicy,
};
use moonproof_contracts::DEFAULT_MAX_TX_BYTES;
use moonproof_indexer_client::{HttpIndexerClient, PublicDataProvider as _};
use moonproof_ledger::ledger::structure::{LedgerParameters, INITIAL_PARAMETERS};
use moonproof_runtime_ir::ir::TypeDescriptor;
use moonproof_wallet::format_dust;
use sha2::{Digest, Sha256};

use crate::cli::ProfileArgs;
use crate::commands::deploy;
use crate::config::resolver::resolve;
use crate::contract_args::{
    CallSentinels, ResolvedSentinel, SentinelContext, SentinelError, WalletKeys,
};
use crate::wallet::chain;

pub fn run(args: ProfileArgs) -> Result<()> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .context("building tokio runtime")?;
    rt.block_on(run_async(args))
}

async fn run_async(args: ProfileArgs) -> Result<()> {
    let (params, params_source, network_id) =
        resolve_ledger_parameters(args.network.as_deref()).await?;
    let max_tx_bytes = args.max_tx_bytes.unwrap_or(DEFAULT_MAX_TX_BYTES);
    let mut snapshot = SnapshotFile::new(&params_source);

    if let Some(dir) = &args.dir {
        let name = dir
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("contract")
            .to_owned();
        let opts = ProfileOptions {
            params,
            params_source,
            max_tx_bytes,
            constructor_args: None,
            network_id,
            include_opcodes: args.opcodes,
        };
        let profile = profile_contract_dir(&name, dir, &opts)
            .await
            .with_context(|| format!("profiling contract directory {}", dir.display()))?;
        snapshot.contracts.insert(name, profile);
    } else {
        let cfg = resolve()?;
        let project_root = cfg.project_root()?;

        let targets = select_contracts(&cfg.merged.contracts, &args.contracts)?;
        if targets.is_empty() {
            bail!(
                "no contracts declared in [contracts.*] of moonproof.toml \
                 (pass `--dir <managed/contract>` to profile a standalone directory)"
            );
        }

        let sentinels = OfflineSnapshotSentinels::new();
        for (name, section) in &targets {
            let contract_dir = deploy::contract_output_dir(&project_root, name, section);
            if !contract_dir.exists() {
                bail!(
                    "contract output dir not found at {} — run `moonproof build` first",
                    contract_dir.display()
                );
            }
            let constructor_args =
                resolve_offline_constructor_args(name, &contract_dir, section, &sentinels)?;
            let opts = ProfileOptions {
                params: params.clone(),
                params_source: params_source.clone(),
                max_tx_bytes,
                constructor_args,
                network_id: network_id.clone(),
                include_opcodes: args.opcodes,
            };
            let profile = profile_contract_dir(name, &contract_dir, &opts)
                .await
                .with_context(|| format!("profiling `{name}`"))?;
            snapshot.contracts.insert(name.clone(), profile);
        }
    }

    if args.diff || args.check {
        return handle_diff_or_check(&args, &snapshot);
    }

    let write_file = args.dir.is_none() || args.file != Path::new(".moonproof-profile");
    if write_file {
        let json_text = snapshot
            .to_pretty_json()
            .context("serializing profile JSON")?;
        std::fs::write(&args.file, &json_text)
            .with_context(|| format!("writing profile to {}", args.file.display()))?;
    }

    if crate::output::is_json(false) {
        crate::output::print_json(&snapshot)?;
    } else {
        print_snapshot_human(&snapshot, args.opcodes);
        if write_file {
            println!();
            crate::output::success(&format!(
                "wrote profile snapshot to {}",
                crate::output::style::path(&args.file.display().to_string())
            ));
        }
    }

    Ok(())
}

fn handle_diff_or_check(args: &ProfileArgs, current: &SnapshotFile) -> Result<()> {
    let raw = std::fs::read_to_string(&args.file).with_context(|| {
        format!(
            "reading baseline profile at {} — run `moonproof profile` first to generate one",
            args.file.display()
        )
    })?;
    let baseline = SnapshotFile::from_json(&raw)
        .with_context(|| format!("parsing baseline profile at {}", args.file.display()))?;

    let policy = SnapshotPolicy {
        max_row_growth_pct: Some(args.max_row_growth_pct),
        max_dust_growth_pct: args.max_dust_growth_pct,
        allow_k_increase: args.allow_k_increase,
        allow_pass_increase: args.allow_pass_increase,
    };
    let diff = diff_snapshots(&baseline, current, &policy);

    if crate::output::is_json(false) {
        crate::output::print_json(&serde_json::json!({
            "baseline": args.file.display().to_string(),
            "passed": diff.passed(),
            "diff": diff,
        }))?;
    } else {
        print_diff_human(&diff, &args.file);
    }

    if args.check && !diff.passed() {
        bail!(
            "snapshot check failed with {} regression(s)",
            diff.regressions.len()
        );
    }
    Ok(())
}

async fn resolve_ledger_parameters(
    network_name: Option<&str>,
) -> Result<(LedgerParameters, String, String)> {
    let Some(name) = network_name else {
        return Ok((
            INITIAL_PARAMETERS.clone(),
            "initial-parameters".to_owned(),
            "local-test".to_owned(),
        ));
    };

    let network = chain::resolve_network(Some(name))?;
    let client = HttpIndexerClient::new(&network.indexer_http).map_err(|e| {
        anyhow!(
            "connecting to indexer `{}` for network `{}`: {e}",
            network.indexer_http,
            network.name
        )
    })?;
    let block = client
        .block(None)
        .await
        .map_err(|e| anyhow!("querying latest block from `{}`: {e}", network.indexer_http))?
        .ok_or_else(|| anyhow!("indexer `{}` returned no blocks", network.indexer_http))?;
    let raw_bytes = hex::decode(block.ledger_parameters.trim_start_matches("0x"))
        .context("decoding hex ledgerParameters from indexer block")?;
    let params: LedgerParameters =
        moonproof_ledger::serialize::tagged_deserialize(&mut raw_bytes.as_slice())
            .context("deserializing LedgerParameters from indexer block")?;
    let source = format!("network:{}@height:{}", network.name, block.height);
    Ok((params, source, network.network_id.to_string()))
}

fn select_contracts(
    all: &BTreeMap<String, crate::config::schema::ContractSection>,
    requested: &[String],
) -> Result<Vec<(String, crate::config::schema::ContractSection)>> {
    if requested.is_empty() {
        return Ok(all.iter().map(|(k, v)| (k.clone(), v.clone())).collect());
    }
    let mut out = Vec::with_capacity(requested.len());
    for name in requested {
        let Some(section) = all.get(name) else {
            bail!("contract `{name}` is not declared in [contracts.*] of moonproof.toml");
        };
        out.push((name.clone(), section.clone()));
    }
    Ok(out)
}

fn resolve_offline_constructor_args(
    name: &str,
    contract_dir: &Path,
    section: &crate::config::schema::ContractSection,
    sentinels: &OfflineSnapshotSentinels,
) -> Result<Option<moonproof_runtime_ir::RuntimeValue>> {
    let ir_path = deploy::locate_runtime_ir(contract_dir);
    if !ir_path.exists() {
        return Ok(None);
    }
    let typed = load_typed_contract_ir(name, contract_dir)
        .with_context(|| format!("loading typed IR for `{name}`"))?;
    if typed.runtime_ir.constructor.arguments.is_empty() {
        return Ok(Some(moonproof_runtime_ir::RuntimeValue::Null));
    }
    if section.constructor_args.is_empty() {
        return Ok(None);
    }
    let val = deploy::build_constructor_args(section, &typed, sentinels)?;
    Ok(Some(val))
}

/// Offline sentinel resolver so contracts whose `moonproof.toml`
/// `[contracts.<name>.constructor_args]` reference `@wallet`,
/// `@contract:<name>`, or `@now` can be sized and priced deterministically
/// without unlocking a keystore or talking to a chain.
struct OfflineSnapshotSentinels;

impl OfflineSnapshotSentinels {
    fn new() -> Self {
        Self
    }

    fn deterministic_bytes(label: &str) -> [u8; 32] {
        let digest = Sha256::digest(label.as_bytes());
        let mut out = [0u8; 32];
        out.copy_from_slice(&digest);
        out
    }
}

impl SentinelContext for OfflineSnapshotSentinels {
    fn resolve(
        &self,
        raw: &str,
        descriptor: &TypeDescriptor,
    ) -> std::result::Result<ResolvedSentinel, SentinelError> {
        let mut named_wallets = BTreeMap::new();
        let mut contracts: BTreeMap<String, BTreeMap<String, [u8; 32]>> = BTreeMap::new();
        let current_network = "offline".to_owned();

        if let Some(tail) = raw.strip_prefix("@wallet:") {
            let key_bytes = Self::deterministic_bytes(&format!("wallet:{tail}"));
            named_wallets.insert(
                tail.to_owned(),
                WalletKeys {
                    coin_pk: key_bytes,
                    enc_pk: Self::deterministic_bytes(&format!("wallet-enc:{tail}")),
                },
            );
        } else if let Some(tail) = raw.strip_prefix("@contract:") {
            let (name, net) = tail
                .split_once('@')
                .map_or((tail.trim(), current_network.as_str()), |(n, net)| {
                    (n.trim(), net.trim())
                });
            let addr = Self::deterministic_bytes(&format!("contract:{net}:{name}"));
            contracts
                .entry(net.to_owned())
                .or_default()
                .insert(name.to_owned(), addr);
        }

        let inner = CallSentinels {
            primary: WalletKeys {
                coin_pk: Self::deterministic_bytes("wallet:primary:coin"),
                enc_pk: Self::deterministic_bytes("wallet:primary:enc"),
            },
            named_wallets,
            contracts,
            current_network,
            block_ts_secs: 1_700_000_000,
        };
        inner.resolve(raw, descriptor)
    }
}

// =====================================================================
// Human presentation
// =====================================================================

fn print_snapshot_human(snapshot: &SnapshotFile, show_opcodes: bool) {
    for (idx, contract) in snapshot.contracts.values().enumerate() {
        if idx > 0 {
            println!();
            crate::output::rule();
            println!();
        }
        print_contract_human(
            contract,
            &snapshot.ledger_era,
            &snapshot.params_source,
            show_opcodes,
        );
    }
}

fn print_contract_human(
    contract: &ContractProfile,
    ledger_era: &str,
    params_source: &str,
    show_opcodes: bool,
) {
    use crate::output::{self, style};

    output::banner(
        &format!("Contract: {}", contract.name),
        Some(&format!("{ledger_era} · params: {params_source}")),
    );
    println!();

    output::section(&format!("Circuits ({})", contract.circuits.len()));
    let mut table = output::Table::new(&[
        "circuit",
        "zkir",
        "k",
        "rows / 2^k",
        "util",
        "headroom",
        "pk",
        "vk",
    ])
    .indent(2)
    .align_right(&[2, 3, 5, 6, 7])
    .with_rule();

    let mut any_near_cliff = false;
    for c in contract.circuits.values() {
        if c.near_cliff {
            any_near_cliff = true;
        }
        let pct = f64::from(c.utilization_bps) / 100.0;
        let bar = output::progress_bar(pct, 8);
        let pct_str = format!("{pct:>5.1}%");
        let styled_pct = if c.near_cliff {
            style::bold_yellow(&format!("{pct_str}!"))
        } else if pct >= 75.0 {
            style::yellow(&pct_str)
        } else {
            style::green(&pct_str)
        };
        let rows_domain = format!(
            "{} / {}",
            format_int(c.rows as u64),
            format_int(c.domain_size)
        );
        table.row([
            style::bold(&c.name),
            style::dim(&format!("v{}", c.zkir_version)),
            style::bold_cyan(&c.k.to_string()),
            rows_domain,
            format!("{bar} {styled_pct}"),
            if c.near_cliff {
                style::bold_yellow(&format_int(c.headroom_rows))
            } else {
                style::dim(&format_int(c.headroom_rows))
            },
            format_bytes(c.prover_key_bytes),
            style::dim(&format_bytes(c.verifier_key_bytes)),
        ]);
    }
    table.print();

    if show_opcodes {
        for c in contract.circuits.values() {
            if !c.opcode_histogram.is_empty() {
                let mut ops: Vec<(&String, &usize)> = c.opcode_histogram.iter().collect();
                ops.sort_by(|a, b| b.1.cmp(a.1).then_with(|| a.0.cmp(b.0)));
                let summary: Vec<String> = ops
                    .into_iter()
                    .take(8)
                    .map(|(op, count)| format!("{}={}", style::cyan(op), count))
                    .collect();
                let total = c.instruction_count.unwrap_or(0);
                println!(
                    "  {} {} {}",
                    style::bold(&c.name),
                    style::dim(&format!("({total} ops):")),
                    summary.join(", ")
                );
            }
        }
    }

    if any_near_cliff {
        output::hint("! = >=85% of 2^k domain; close to next Halo2 k cliff");
    }

    println!();
    match (&contract.deploy, &contract.deploy_note) {
        (Some(deploy), _) => print_deploy_human(deploy),
        (None, Some(note)) => {
            output::section("Deploy Budget");
            output::hint(&format!("skipped ({note})"));
        }
        (None, None) => {
            output::section("Deploy Budget");
            output::hint("unavailable");
        }
    }
}

fn print_deploy_human(d: &DeployProfile) {
    use crate::output::{self, style};

    output::section("Deploy Budget (single-shot vs incremental)");
    let mut kv = output::Kv::new().indent(2);
    if d.single_shot_fits {
        kv.row(
            "Fits single tx",
            format!("{} {}", style::tag_ok("YES"), style::dim("(1 transaction)")),
        );
    } else {
        kv.row(
            "Fits single tx",
            format!(
                "{} {} {} transactions {}",
                style::tag_warn("NO"),
                output::badge::arrow(),
                style::bold(&d.total_transactions.to_string()),
                style::dim(&format!(
                    "(1 deploy + {} maintenance pass(es))",
                    d.maintenance_passes
                ))
            ),
        );
    }
    let b_pct = bottleneck_pct(d);
    let b_str = format!("{b_pct:.1}% of per-tx node cap");
    kv.row(
        "Bottleneck",
        format!(
            "{} ({})",
            style::bold(&d.bottleneck_dimension),
            if b_pct > 100.0 {
                style::bold_red(&b_str)
            } else if b_pct >= 80.0 {
                style::yellow(&b_str)
            } else {
                style::dim(&b_str)
            }
        ),
    );
    kv.row("tx_bytes", format_dim_bytes(&d.tx_bytes));
    kv.row("compute_time", format_dim_time(&d.compute_time_ps));
    kv.row("read_time", format_dim_time(&d.read_time_ps));
    kv.row("block_usage", format_dim_bytes(&d.block_usage));
    kv.row("bytes_written", format_dim_bytes(&d.bytes_written));
    if d.bytes_churned.used > 0 {
        kv.row("bytes_churned", format_dim_bytes(&d.bytes_churned));
    }
    let scope = if d.single_shot_fits {
        "single-shot"
    } else {
        "total across planned passes"
    };
    kv.row(
        "Deploy DUST",
        format!(
            "{} {}",
            style::amount(&format!("{} DUST", format_dust(d.estimated_dust_specks))),
            style::dim(&format!(
                "({} Specks, 0-block margin, {scope})",
                format_u128(d.estimated_dust_specks)
            ))
        ),
    );
    kv.row(
        "With 5-blk mgn",
        format!(
            "{} {}",
            style::amount(&format!(
                "{} DUST",
                format_dust(d.estimated_dust_with_margin_specks)
            )),
            style::dim(&format!(
                "({} Specks)",
                format_u128(d.estimated_dust_with_margin_specks)
            ))
        ),
    );
    kv.print();
}

fn bottleneck_pct(d: &DeployProfile) -> f64 {
    let max_bps = [
        d.tx_bytes.pct_bps,
        d.read_time_ps.pct_bps,
        d.compute_time_ps.pct_bps,
        d.block_usage.pct_bps,
        d.bytes_written.pct_bps,
        d.bytes_churned.pct_bps,
    ]
    .into_iter()
    .max()
    .unwrap_or(0);
    f64::from(max_bps) / 100.0
}

fn format_dim_bytes(dim: &CostDimension) -> String {
    use crate::output::{self, style};

    let pct = f64::from(dim.pct_bps) / 100.0;
    let bar = output::progress_bar(pct, 10);
    let pct_s = format!("{pct:>5.1}%");
    let styled_pct = if dim.exceeded() {
        format!(
            "{} {}",
            style::bold_red(&pct_s),
            style::tag_fail("EXCEEDED")
        )
    } else if pct >= 75.0 {
        style::yellow(&pct_s)
    } else {
        style::green(&pct_s)
    };
    format!(
        "{:>10} / {:>10} B  {bar} {styled_pct}",
        format_int(dim.used),
        format_int(dim.limit),
    )
}

#[allow(clippy::cast_precision_loss)]
fn format_dim_time(dim: &CostDimension) -> String {
    use crate::output::{self, style};

    let pct = f64::from(dim.pct_bps) / 100.0;
    let bar = output::progress_bar(pct, 10);
    let used_ms = (dim.used as f64) / 1_000_000_000.0;
    let limit_ms = (dim.limit as f64) / 1_000_000_000.0;
    let pct_s = format!("{pct:>5.1}%");
    let styled_pct = if dim.exceeded() {
        format!(
            "{} {}",
            style::bold_red(&pct_s),
            style::tag_fail("EXCEEDED")
        )
    } else if pct >= 75.0 {
        style::yellow(&pct_s)
    } else {
        style::green(&pct_s)
    };
    format!("{used_ms:>8.2} ms / {limit_ms:>7.1} ms  {bar} {styled_pct}")
}

fn print_diff_human(diff: &SnapshotDiff, baseline_path: &Path) {
    use crate::output::{self, style};

    output::banner(
        "Profile Snapshot Diff",
        Some(&baseline_path.display().to_string()),
    );
    for contract in &diff.contracts {
        println!();
        output::section(&format!("Contract: {}", contract.contract));
        for c in &contract.circuits {
            print_circuit_diff_line(c);
        }
        if let Some(d) = &contract.deploy {
            let dust_pct = d
                .dust_pct_change
                .map_or_else(String::new, |p| format!(" ({p:+.2}%)"));
            let line = format!(
                "deploy: txs {} -> {} ({:+}), bytes {:+}, bytes_written {:+}, dust {:+} Specks{dust_pct}",
                d.baseline_transactions,
                d.current_transactions,
                d.transactions_delta,
                d.tx_bytes_delta,
                d.bytes_written_delta,
                d.dust_delta_specks,
            );
            let styled = if d.transactions_delta > 0 || d.bytes_written_delta > 0 {
                style::yellow(&line)
            } else if d.transactions_delta < 0 || d.bytes_written_delta < 0 {
                style::green(&line)
            } else {
                style::dim(&line)
            };
            println!("  {} {styled}", output::badge::info());
        }
    }
    println!();
    if diff.regressions.is_empty() {
        output::success(&format!(
            "{} {}",
            style::tag_ok("OK"),
            style::dim("(0 regressions)")
        ));
    } else {
        output::fail(&format!(
            "{} regression(s) detected:",
            diff.regressions.len()
        ));
        for r in &diff.regressions {
            match &r.circuit {
                Some(circ) => output::fail(&format!(
                    "{}:{} — {}",
                    output::err_style::bold(&r.contract),
                    output::err_style::cyan(circ),
                    r.message
                )),
                None => output::fail(&format!(
                    "{} — {}",
                    output::err_style::bold(&r.contract),
                    r.message
                )),
            }
        }
    }
}

fn print_circuit_diff_line(c: &CircuitDiff) {
    use crate::output::style;

    match c.status.as_str() {
        "added" => println!(
            "  {} {} {}",
            style::bold_green("+"),
            style::bold(&c.circuit),
            style::green(&format!(
                "(k={}, rows={})",
                c.current_k.unwrap_or(0),
                c.current_rows.unwrap_or(0)
            ))
        ),
        "removed" => println!(
            "  {} {} {}",
            style::bold_red("-"),
            style::bold(&c.circuit),
            style::red(&format!(
                "(was k={}, rows={})",
                c.baseline_k.unwrap_or(0),
                c.baseline_rows.unwrap_or(0)
            ))
        ),
        "unchanged" => println!(
            "  {} {}",
            style::dim("="),
            style::dim(&format!(
                "{} (k={}, rows={})",
                c.circuit,
                c.current_k.unwrap_or(0),
                c.current_rows.unwrap_or(0)
            ))
        ),
        _ => {
            let pct = c
                .rows_pct_change
                .map_or_else(String::new, |p| format!(" ({p:+.2}%)"));
            let detail = format!(
                "(k {}->{}, rows {}->{} ({:+}){pct}, vk {:+} B)",
                c.baseline_k.unwrap_or(0),
                c.current_k.unwrap_or(0),
                c.baseline_rows.unwrap_or(0),
                c.current_rows.unwrap_or(0),
                c.rows_delta,
                c.vk_bytes_delta,
            );
            let styled_detail = if c.current_k > c.baseline_k || c.rows_delta > 0 {
                style::yellow(&detail)
            } else {
                style::green(&detail)
            };
            println!(
                "  {} {} {styled_detail}",
                style::bold_yellow("~"),
                style::bold(&c.circuit),
            );
        }
    }
}

fn format_int(n: u64) -> String {
    format_u128(u128::from(n))
}

fn format_u128(n: u128) -> String {
    let s = n.to_string();
    let bytes = s.as_bytes();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    for (i, &b) in bytes.iter().enumerate() {
        if i > 0 && (bytes.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(b as char);
    }
    out
}

#[allow(clippy::cast_precision_loss)]
fn format_bytes(n: u64) -> String {
    if n >= 1_048_576 {
        format!("{:.2} MB", (n as f64) / 1_048_576.0)
    } else if n >= 1024 {
        format!("{:.1} KB", (n as f64) / 1024.0)
    } else {
        format!("{n} B")
    }
}
