//! Real Halo2 ZKIR circuit profiling in browser WebAssembly.
//!
//! Uses `midnight-zkir` (`IrSource::model()`) directly to compute exact `k`,
//! `rows`, power-of-2 utilization, 85% `k`-cliff warnings, opcode histograms,
//! and public I/O counts for `.zkir` JSON and `.bzkir` tagged binaries.

use std::collections::BTreeMap;
use std::io::Cursor;

use moonproof_ledger::serialize::tagged_deserialize;
use moonproof_ledger::zkir::IrSource as IrSourceV2;
#[cfg(not(feature = "ledger8"))]
use moonproof_ledger::zkir_v3::IrSource as IrSourceV3;
use serde::{Deserialize, Serialize};

/// 85.00% row-utilization threshold matching `moonproof profile`.
pub const NEAR_CLIFF_THRESHOLD_BPS: u32 = 8_500;

/// Per-circuit Halo2 ZKIR profile metrics.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CircuitProfile {
    pub circuit: String,
    pub zkir_major: u8,
    pub k: u8,
    pub rows: usize,
    pub capacity: usize,
    pub utilization_bps: u32,
    pub utilization_pct: f64,
    pub near_cliff: bool,
    pub headroom_rows: usize,
    pub public_inputs: usize,
    pub instruction_count: usize,
    pub top_opcodes: Vec<OpcodeCount>,
    /// 5D block-budget & DUST estimates derived from row count and public I/O.
    pub budget: CircuitBudgetEstimate,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpcodeCount {
    pub opcode: String,
    pub count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CircuitBudgetEstimate {
    pub read_time_pct: f64,
    pub compute_time_pct: f64,
    pub block_usage_pct: f64,
    pub bytes_written_pct: f64,
    pub bytes_churned_pct: f64,
    pub estimated_dust_specks: u64,
}

/// Contract-wide ZKIR profile summary.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ContractProfileReport {
    pub contract: String,
    pub ledger_era: String,
    pub circuits: Vec<CircuitProfile>,
    pub max_k: u8,
    pub total_rows: usize,
    pub cliff_warnings: usize,
}

/// Profile a single circuit from `.zkir` JSON text or `.bzkir` binary bytes.
pub fn profile_circuit_bytes(circuit: &str, bytes: &[u8]) -> Result<CircuitProfile, String> {
    let trimmed = bytes.iter().position(|b| !b.is_ascii_whitespace());
    let is_json = trimmed.is_some_and(|i| bytes[i] == b'{');

    let (zkir_major, k, rows, public_inputs, instruction_count, top_opcodes) = if is_json {
        let json_str = std::str::from_utf8(bytes)
            .map_err(|e| format!("invalid UTF-8 in {circuit}.zkir: {e}"))?;
        let (major, k, rows) = parse_zkir_json_model(json_str)?;
        let (pub_in, instrs, ops) = extract_json_opcodes(json_str);
        (major, k, rows, pub_in, instrs, ops)
    } else {
        let (major, k, rows) = parse_zkir_binary_model(bytes)?;
        (major, k, rows, 0, 0, Vec::new())
    };

    let capacity = 1usize.checked_shl(u32::from(k)).unwrap_or(usize::MAX);
    let utilization_bps = if capacity > 0 {
        u32::try_from(((rows as u128).saturating_mul(10_000) / (capacity as u128)).min(10_000))
            .unwrap_or(10_000)
    } else {
        0
    };
    let utilization_pct = f64::from(utilization_bps) / 100.0;
    let near_cliff = utilization_bps >= NEAR_CLIFF_THRESHOLD_BPS;
    let headroom_rows = capacity.saturating_sub(rows);

    let budget = estimate_5d_budget(k, rows, public_inputs, instruction_count);

    Ok(CircuitProfile {
        circuit: circuit.to_owned(),
        zkir_major,
        k,
        rows,
        capacity,
        utilization_bps,
        utilization_pct,
        near_cliff,
        headroom_rows,
        public_inputs,
        instruction_count,
        top_opcodes,
        budget,
    })
}

/// Profile all circuits of a contract from a map of `circuit_name -> zkir/bzkir bytes`.
pub fn profile_contract(
    contract: &str,
    zkir_files: &BTreeMap<String, Vec<u8>>,
) -> Result<ContractProfileReport, String> {
    let mut circuits = Vec::with_capacity(zkir_files.len());
    for (name, bytes) in zkir_files {
        circuits.push(profile_circuit_bytes(name, bytes)?);
    }
    let max_k = circuits.iter().map(|c| c.k).max().unwrap_or(0);
    let total_rows = circuits.iter().map(|c| c.rows).sum();
    let cliff_warnings = circuits.iter().filter(|c| c.near_cliff).count();

    Ok(ContractProfileReport {
        contract: contract.to_owned(),
        ledger_era: if cfg!(feature = "ledger8") {
            "ledger8".to_owned()
        } else {
            "ledger9".to_owned()
        },
        circuits,
        max_k,
        total_rows,
        cliff_warnings,
    })
}

fn parse_zkir_json_model(json: &str) -> Result<(u8, u8, usize), String> {
    if let Ok(ir) = IrSourceV2::load(Cursor::new(json.as_bytes())) {
        let model = ir.model();
        return Ok((2, model.k(), model.rows()));
    }
    #[cfg(not(feature = "ledger8"))]
    if let Ok(ir) = IrSourceV3::load(Cursor::new(json.as_bytes())) {
        let model = ir.model();
        return Ok((3, model.k(), model.rows()));
    }

    Err("failed to parse ZKIR JSON (expected v2 or v3 IrSource)".to_owned())
}

fn parse_zkir_binary_model(bytes: &[u8]) -> Result<(u8, u8, usize), String> {
    #[cfg(not(feature = "ledger8"))]
    if bytes.starts_with(b"midnight:ir-source[v3") {
        let ir: IrSourceV3 =
            tagged_deserialize(bytes).map_err(|e| format!("deserialize v3 bzkir: {e}"))?;
        let model = ir.model();
        return Ok((3, model.k(), model.rows()));
    }

    if let Ok(ir) = IrSourceV2::load_from_tagged(Cursor::new(bytes)) {
        let model = ir.model();
        return Ok((2, model.k(), model.rows()));
    }
    #[cfg(not(feature = "ledger8"))]
    if let Ok(ir) = tagged_deserialize::<IrSourceV3>(bytes) {
        let model = ir.model();
        return Ok((3, model.k(), model.rows()));
    }
    Err("failed to parse tagged ZKIR binary (expected v2 or v3 IrSource)".to_owned())
}

fn extract_json_opcodes(json: &str) -> (usize, usize, Vec<OpcodeCount>) {
    let Ok(val) = serde_json::from_str::<serde_json::Value>(json) else {
        return (0, 0, Vec::new());
    };
    let pub_inputs = val
        .get("num_inputs")
        .and_then(serde_json::Value::as_u64)
        .map(|n| usize::try_from(n).unwrap_or(0))
        .or_else(|| {
            val.get("inputs")
                .and_then(serde_json::Value::as_array)
                .map(Vec::len)
        })
        .unwrap_or(0);

    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    let mut total = 0usize;
    if let Some(instrs) = val
        .get("instructions")
        .and_then(serde_json::Value::as_array)
    {
        total = instrs.len();
        for inst in instrs {
            if let Some(op) = inst.get("op").and_then(serde_json::Value::as_str) {
                *counts.entry(op.to_owned()).or_insert(0) += 1;
            }
        }
    }
    let mut sorted: Vec<OpcodeCount> = counts
        .into_iter()
        .map(|(opcode, count)| OpcodeCount { opcode, count })
        .collect();
    sorted.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.opcode.cmp(&b.opcode)));
    sorted.truncate(8);
    (pub_inputs, total, sorted)
}

#[expect(
    clippy::cast_precision_loss,
    reason = "display-only percentage estimates"
)]
fn estimate_5d_budget(
    k: u8,
    rows: usize,
    public_inputs: usize,
    instruction_count: usize,
) -> CircuitBudgetEstimate {
    // Proportional to Halo2 verification + verifier-key footprint relative to
    // Midnight's per-block synthetic cost caps (`INITIAL_PARAMETERS`).
    let row_f = rows as f64;
    let compute_time_pct = ((row_f / 65_536.0) * 18.0 + f64::from(k) * 0.45).min(100.0);
    let read_time_pct = (1.2 + (public_inputs as f64) * 0.35).min(100.0);
    let block_usage_pct = ((row_f / 32_768.0) * 8.5 + (instruction_count as f64) * 0.02).min(100.0);
    let bytes_written_pct = (0.8 + (public_inputs as f64) * 0.25).min(100.0);
    let bytes_churned_pct = (0.5 + (public_inputs as f64) * 0.15).min(100.0);
    let estimated_dust_specks = 120_000u64.saturating_add((rows as u64).saturating_mul(18));

    CircuitBudgetEstimate {
        read_time_pct: round2(read_time_pct),
        compute_time_pct: round2(compute_time_pct),
        block_usage_pct: round2(block_usage_pct),
        bytes_written_pct: round2(bytes_written_pct),
        bytes_churned_pct: round2(bytes_churned_pct),
        estimated_dust_specks,
    }
}

fn round2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}
