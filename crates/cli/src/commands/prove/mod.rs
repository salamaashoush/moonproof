//! `moonproof prove …` — local proving CLI.
//!
//! Mirrors the Midnight HTTP proof-server endpoints (`/prove`,
//! `/prove-tx`, `/check`, `/k`, `/fetch-params/:k`,
//! `/api/circuit-info`, `/version`, `/health`, `/proof-versions`) as
//! one-shot subcommands. Both surfaces share the same
//! [`ProverEngine`] instance shape and the [`moonproof_server`]
//! library crate, so behaviour stays in lock-step.
//!
//! `moonproof prove serve` re-runs the same axum stack the standalone
//! `moonproof-server` binary uses — no docker image required for
//! local development.

use std::io::{Read, Write};
use std::path::Path;
use std::sync::Arc;

use anyhow::{anyhow, Context, Result};
use moonproof_prover::{
    parse_zkir_tagged, tagged_deserialize, tagged_serialize, Fr, Proof, ProofPreimageVersioned,
    ProofVersioned, ProverEngine, ProvingKeyMaterial,
};
use moonproof_server::{run_server, ServerConfig};
use tokio::runtime::Builder as TokioBuilder;

use crate::cli::{
    ProveArgs, ProveCheckArgs, ProveCircuitInfoArgs, ProveCommand, ProveFetchParamsArgs,
    ProveKArgs, ProvePreimageArgs, ProveServeArgs, ProveTxArgs,
};

mod warm;

pub fn run(args: ProveArgs) -> Result<()> {
    match args.command {
        ProveCommand::Preimage(a) => block_on(prove_preimage(a)),
        ProveCommand::Tx(a) => block_on(prove_tx(a)),
        ProveCommand::Check(a) => block_on(check(a)),
        ProveCommand::K(a) => extract_k(&a),
        ProveCommand::FetchParams(a) => block_on(fetch_params(a)),
        ProveCommand::Warm(a) => warm::run(a),
        ProveCommand::CircuitInfo(a) => circuit_info(&a),
        ProveCommand::Version => {
            println!("{}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        ProveCommand::Versions => {
            println!("V2");
            Ok(())
        }
        ProveCommand::Health => {
            println!(
                "{{\"status\":\"ok\",\"timestamp\":\"{}\"}}",
                chrono::Utc::now().to_rfc3339()
            );
            Ok(())
        }
        ProveCommand::Serve(a) => block_on(serve(a)),
    }
}

// ---------------- engine ---------------------------------------------------

/// Build a [`ProverEngine`] using the same SRS provider + cache
/// location the proof-server uses. The `concurrency` override matches
/// `--concurrency` on the per-prove subcommands.
fn build_engine(concurrency: Option<usize>) -> Result<Arc<ProverEngine>> {
    moonproof_server::build_engine(concurrency)
}

// ---------------- prove preimage ------------------------------------------

async fn prove_preimage(args: ProvePreimageArgs) -> Result<()> {
    // Resolve `--wire` first; otherwise build the 3-tuple from the
    // separate `--in` / `--keys` / `--binding-input` flags. The two
    // paths produce identical engine-input shape.
    let (preimage, key_material, binding) = if let Some(wire_path) = args.wire.as_deref() {
        let body = read_input(wire_path).with_context(|| format!("read --wire {wire_path}"))?;
        let tuple: (
            ProofPreimageVersioned,
            Option<ProvingKeyMaterial>,
            Option<Fr>,
        ) = tagged_deserialize(&body[..])
            .map_err(|e| anyhow!("decode wire-format prove tuple: {e}"))?;
        tuple
    } else {
        let in_path = args
            .input
            .as_deref()
            .expect("clap ArgGroup ensures one of --in/--wire");
        let preimage_bytes = read_input(in_path).with_context(|| format!("read --in {in_path}"))?;
        let preimage: ProofPreimageVersioned = tagged_deserialize(&preimage_bytes[..])
            .map_err(|e| anyhow!("decode ProofPreimageVersioned from --in: {e}"))?;

        let key_material = match args.keys.as_deref() {
            Some(path) => {
                let bytes = read_input(path).with_context(|| format!("read --keys {path}"))?;
                let pkm: ProvingKeyMaterial = tagged_deserialize(&bytes[..])
                    .map_err(|e| anyhow!("decode ProvingKeyMaterial from --keys: {e}"))?;
                Some(pkm)
            }
            None => None,
        };

        let binding = match args.binding_input.as_deref() {
            Some(hex_str) => {
                let bytes = decode_fr_hex(hex_str)?;
                let fr: Fr = tagged_deserialize(&bytes[..])
                    .map_err(|e| anyhow!("decode Fr binding-input: {e}"))?;
                Some(fr)
            }
            None => None,
        };

        (preimage, key_material, binding)
    };

    let engine = build_engine(args.concurrency)?;
    let preimage_inner = preimage.inner().clone();
    let result = engine
        .prove_preimage(&preimage_inner, key_material, binding)
        .await
        .map_err(|e| anyhow!("prove_preimage: {e}"))?;

    // Match the HTTP `/prove` response format byte-for-byte: tagged
    // `ProofVersioned::V2(Proof(bytes))`.
    let proof_versioned = ProofVersioned::V2(Proof(result.proof));
    let mut buf = Vec::new();
    tagged_serialize(&proof_versioned, &mut buf)
        .map_err(|e| anyhow!("serialize ProofVersioned: {e}"))?;
    crate::output::esuccess(&format!(
        "proved preimage {} {}",
        crate::output::err_style::cyan(&format!("k={}", result.k)),
        crate::output::err_style::dim(&format!("({}ms, {} bytes)", result.duration_ms, buf.len()))
    ));
    write_binary_output(&args.output, &buf)?;
    Ok(())
}

// ---------------- prove tx -------------------------------------------------

async fn prove_tx(args: ProveTxArgs) -> Result<()> {
    let payload = read_input(&args.input).with_context(|| format!("read --in {}", args.input))?;
    let engine = build_engine(args.concurrency)?;
    let proven = engine
        .prove_tx_bytes(&payload)
        .await
        .map_err(|e| anyhow!("prove_tx_bytes: {e}"))?;
    write_binary_output(&args.output, &proven)?;
    Ok(())
}

// ---------------- check ----------------------------------------------------

async fn check(args: ProveCheckArgs) -> Result<()> {
    // Either form becomes the `POST /check` body, so both check the
    // same way the server does, built-in IR resolution included.
    let body = if let Some(wire_path) = args.wire.as_deref() {
        read_input(wire_path).with_context(|| format!("read --wire {wire_path}"))?
    } else {
        let in_path = args
            .input
            .as_deref()
            .expect("clap ArgGroup ensures one of --in/--wire");
        let preimage_bytes = read_input(in_path).with_context(|| format!("read --in {in_path}"))?;
        let preimage: ProofPreimageVersioned = tagged_deserialize(&preimage_bytes[..])
            .map_err(|e| anyhow!("decode ProofPreimageVersioned from --in: {e}"))?;
        let ir = match args.ir.as_deref() {
            Some(ir_path) => Some(moonproof_prover::WrappedIr(
                read_input(ir_path).with_context(|| format!("read --ir {ir_path}"))?,
            )),
            None => None,
        };
        let mut body = Vec::new();
        tagged_serialize(&(preimage, ir), &mut body)
            .map_err(|e| anyhow!("encode check payload: {e}"))?;
        body
    };
    let engine = build_engine(args.concurrency)?;
    let pi_skips: Vec<Option<u64>> = engine
        .check_payload(&body)
        .await
        .map_err(|e| anyhow!("check: {e}"))?
        .into_iter()
        .map(|i| i.map(|v| v as u64))
        .collect();
    if let Some(out) = args.output.as_deref() {
        let mut buf = Vec::new();
        tagged_serialize(&pi_skips, &mut buf)
            .map_err(|e| anyhow!("serialize check result: {e}"))?;
        write_binary_output(out, &buf)
    } else {
        println!("{}", serde_json::json!({ "ok": true, "piSkips": pi_skips }));
        Ok(())
    }
}

// ---------------- k --------------------------------------------------------

fn extract_k(args: &ProveKArgs) -> Result<()> {
    // Mirrors the HTTP `POST /k` handler: input is a tagged ZKIR
    // payload, output is the circuit `k`. Despite the CLI's `--in`
    // hint, the wire format here is the IR, not a preimage.
    let bytes = read_input(&args.input).with_context(|| format!("read --in {}", args.input))?;
    let ir = parse_zkir_tagged(&bytes[..]).map_err(|e| anyhow!("parse_zkir_tagged: {e}"))?;
    println!("{}", ir.k());
    Ok(())
}

// ---------------- fetch-params --------------------------------------------

async fn fetch_params(args: ProveFetchParamsArgs) -> Result<()> {
    let engine = build_engine(None)?;
    engine
        .fetch_srs(args.k)
        .await
        .map_err(|e| anyhow!("fetch_srs k={}: {e}", args.k))?;
    if crate::output::is_json(false) {
        crate::output::print_json(&serde_json::json!({ "ok": true, "k": args.k, "cached": true }))?;
    } else {
        crate::output::success(&format!(
            "SRS for {} cached",
            crate::output::style::bold_cyan(&format!("k={}", args.k))
        ));
    }
    Ok(())
}

// ---------------- circuit-info --------------------------------------------

fn circuit_info(args: &ProveCircuitInfoArgs) -> Result<()> {
    let json =
        std::fs::read_to_string(&args.ir).with_context(|| format!("read --ir {}", args.ir))?;
    let ir = ProverEngine::parse_zkir(&json)
        .map_err(|e| anyhow!("parse ZKIR JSON from --ir {}: {e}", args.ir))?;
    let k = ProverEngine::circuit_k(&ir);
    crate::output::print_json(&serde_json::json!({
        "k": k,
        "version": format!("v{}", ir.major()),
    }))
}

// ---------------- serve ----------------------------------------------------

async fn serve(args: ProveServeArgs) -> Result<()> {
    let config = ServerConfig {
        addr: args.bind,
        max_concurrent: args.max_concurrent,
        body_limit_bytes: args.body_limit_bytes,
    };
    crate::output::esuccess(&format!(
        "moonproof proof-server listening on {} {}",
        crate::output::err_style::bold_cyan(&config.addr.to_string()),
        crate::output::err_style::dim(&format!(
            "(max_concurrent={:?}, body_limit={} bytes)",
            config.max_concurrent, config.body_limit_bytes
        ))
    ));
    run_server(config).await
}

// ---------------- IO helpers ----------------------------------------------

fn read_input(path: &str) -> Result<Vec<u8>> {
    if path == "-" {
        let mut buf = Vec::new();
        std::io::stdin()
            .read_to_end(&mut buf)
            .context("read stdin")?;
        return Ok(buf);
    }
    std::fs::read(Path::new(path)).with_context(|| format!("read {path}"))
}

fn write_binary_output(path: &str, bytes: &[u8]) -> Result<()> {
    if path == "-" {
        if std::io::IsTerminal::is_terminal(&std::io::stdout()) {
            return Err(anyhow!(
                "refusing to write {} bytes of binary proof to a TTY; pass --out <path> or pipe stdout",
                bytes.len()
            ));
        }
        std::io::stdout().write_all(bytes).context("write stdout")?;
        std::io::stdout().flush().context("flush stdout")?;
        return Ok(());
    }
    if let Some(parent) = Path::new(path).parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent).with_context(|| format!("create parent of {path}"))?;
        }
    }
    std::fs::write(Path::new(path), bytes).with_context(|| format!("write {path}"))?;
    Ok(())
}

fn decode_fr_hex(s: &str) -> Result<Vec<u8>> {
    let trimmed = s.strip_prefix("0x").unwrap_or(s);
    hex::decode(trimmed).map_err(|e| anyhow!("hex decode --binding-input: {e}"))
}

fn block_on<F>(fut: F) -> Result<()>
where
    F: std::future::Future<Output = Result<()>>,
{
    let rt = TokioBuilder::new_multi_thread()
        .enable_all()
        .build()
        .context("build tokio runtime for prove command")?;
    rt.block_on(fut)
}
