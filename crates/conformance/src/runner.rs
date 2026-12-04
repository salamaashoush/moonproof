//! Run one compiled contract on `MoonVM` and on the official runtime,
//! with every [`Sample`] of arguments and witness results, and report
//! every disagreement.

use std::fmt;
use std::path::Path;
use std::sync::Arc;

use moonproof_ir::RuntimeValue;
use moonproof_ir::ir::MoonIr;
use moonproof_ledger::Db;
use moonproof_ledger::base_crypto::fab::AlignedValue;
use moonproof_ledger::base_crypto::hash::HashOutput;
use moonproof_ledger::base_crypto::time::Timestamp;
use moonproof_ledger::coin_structure::contract::ContractAddress;
use moonproof_ledger::ledger::structure::INITIAL_PARAMETERS;
use moonproof_ledger::onchain_runtime::state::ContractState;
use moonproof_ledger::serialize::{tagged_deserialize, tagged_serialize};
use moonproof_vm::executable::{CircuitCallContext, ConstructorContext, ExecuteCircuitResult};
use moonproof_vm::types::CoinPublicKey;
use moonproof_vm::{CompactZswapLocalState, MoonVm};
use serde::Serialize;
use serde_json::{Value, json};

use crate::oracle::Oracle;
use crate::values::{FixedWitnesses, SAMPLES, Sample, sample_args, sample_value};

const COIN_PUBLIC_KEY: [u8; 32] = [0x01; 32];
const CONTRACT_ADDRESS: [u8; 32] = [0x77; 32];
const BLOCK_TIME: u64 = 1_000_000;

/// Witnesses the official runtime handles itself; the worker must not
/// stub them.
const RUNTIME_WITNESSES: [&str; 2] = ["createZswapInput", "createZswapOutput"];

/// What went wrong for one constructor or circuit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum FindingKind {
    /// The lifter could not turn `contract/index.js` into `MoonIr`.
    LiftFailed,
    /// The lifted IR does not survive a CBOR round trip.
    CborRoundTrip,
    /// moonproof fails where the official runtime succeeds.
    MoonproofFails,
    /// The official runtime fails where moonproof succeeds.
    OracleFails,
    /// Both succeed with different state or output.
    ResultDiffers,
}

impl fmt::Display for FindingKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::LiftFailed => "lift-failed",
            Self::CborRoundTrip => "cbor-round-trip",
            Self::MoonproofFails => "moonproof-fails",
            Self::OracleFails => "oracle-fails",
            Self::ResultDiffers => "result-differs",
        })
    }
}

/// One disagreement, keyed for the baseline by contract, subject and
/// kind; `detail` carries the error text and is not part of the key.
#[derive(Debug, Clone, Serialize)]
pub struct Finding {
    pub contract: String,
    pub subject: String,
    pub kind: FindingKind,
    pub detail: String,
}

impl Finding {
    /// The baseline key: `<contract> <subject> <kind>`.
    #[must_use]
    pub fn key(&self) -> String {
        format!("{} {} {}", self.contract, self.subject, self.kind)
    }
}

/// Per-contract counts.
#[derive(Debug, Default, Clone, Serialize)]
pub struct Counts {
    pub circuits: usize,
    pub matched: usize,
    pub both_failed: usize,
    /// Calls skipped because an argument or witness type has no value
    /// for the sample.
    pub skipped: usize,
}

/// The outcome of one contract.
#[derive(Debug, Default, Clone, Serialize)]
pub struct ContractReport {
    pub contract: String,
    pub counts: Counts,
    pub findings: Vec<Finding>,
    pub skips: Vec<String>,
}

type Outcome = Result<(Vec<u8>, Vec<String>), String>;

/// Run the contract compiled into `dir` (`contract/index.js` +
/// `compiler/contract-info.json`), naming it `name` in the report.
pub fn run_contract(
    name: &str,
    dir: &Path,
    oracle: &mut Oracle,
    rt: &tokio::runtime::Runtime,
) -> ContractReport {
    let mut report = ContractReport {
        contract: name.to_owned(),
        ..ContractReport::default()
    };
    let ir = match catch(|| moonproof_compact_lift::lift_index_js(dir)) {
        Ok(Ok(ir)) => ir,
        Ok(Err(e)) => {
            report.find("contract", FindingKind::LiftFailed, &e.to_string());
            return report;
        }
        Err(panic) => {
            report.find("contract", FindingKind::LiftFailed, &panic);
            return report;
        }
    };
    if let Err(e) = moonproof_ir::from_cbor_slice(&moonproof_ir::to_cbor_vec(&ir)) {
        report.find("contract", FindingKind::CborRoundTrip, &e.to_string());
    }
    let contract_js = dir
        .join("contract")
        .join("index.js")
        .to_string_lossy()
        .into_owned();
    let mut samples = Vec::with_capacity(SAMPLES.len());
    for sample in SAMPLES {
        match sample_witnesses(&ir, sample) {
            Ok(run) => samples.push(run),
            Err(e) => report
                .skips
                .push(format!("{}: {e}", sample.subject("witnesses"))),
        }
    }
    if samples.first().is_none_or(|s| s.sample != Sample::Zero) {
        return report;
    }
    let run = Run {
        contract_js,
        witness_names: ir
            .witnesses
            .iter()
            .map(|w| w.name.clone())
            .filter(|n| !RUNTIME_WITNESSES.contains(&n.as_str()))
            .collect(),
        samples,
        oracle,
        rt,
    };
    run.contract(&ir, &mut report);
    report
}

/// One sample's witness answers: the executor answering them on
/// moonproof's side, and the worker's queue answering them on the
/// official runtime's.
struct SampleRun {
    sample: Sample,
    exec: MoonVm<FixedWitnesses>,
    queue: serde_json::Map<String, Value>,
}

/// Each witness answers one value per sample, 64 times over; the
/// runtime's own witnesses keep their zero on moonproof's side and are
/// left to the runtime on the worker's.
fn sample_witnesses(ir: &MoonIr, sample: Sample) -> Result<SampleRun, String> {
    let mut ours = std::collections::HashMap::new();
    let mut queue = serde_json::Map::new();
    for w in &ir.witnesses {
        let runtime = RUNTIME_WITNESSES.contains(&w.name.as_str());
        let s = if runtime { Sample::Zero } else { sample };
        let (value, wire) = sample_value(&w.result_type, s, seed(&w.name))
            .map_err(|e| format!("witness {}: {e}", w.name))?;
        ours.insert(w.name.clone(), value);
        if !runtime {
            queue.insert(
                w.name.clone(),
                Value::Array(vec![json!({ "value": wire }); 64]),
            );
        }
    }
    Ok(SampleRun {
        sample,
        exec: MoonVm::new(Arc::new(ir.clone()), Arc::new(FixedWitnesses(ours))),
        queue,
    })
}

/// A seed per name, so each argument and witness draws its own values.
fn seed(name: &str) -> u64 {
    name.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
    })
}

impl ContractReport {
    fn find(&mut self, subject: &str, kind: FindingKind, detail: &str) {
        self.findings.push(Finding {
            contract: self.contract.clone(),
            subject: subject.to_owned(),
            kind,
            detail: truncate(detail),
        });
    }
}

/// One contract's executors and oracle wiring.
struct Run<'a> {
    contract_js: String,
    witness_names: Vec<String>,
    /// The zero sample first.
    samples: Vec<SampleRun>,
    oracle: &'a mut Oracle,
    rt: &'a tokio::runtime::Runtime,
}

impl Run<'_> {
    fn contract(mut self, ir: &MoonIr, report: &mut ContractReport) {
        let Some((state, state_hex)) = self.constructor(ir, report) else {
            return;
        };
        for circuit in ir.circuits.iter().filter(|c| c.exported) {
            for i in 0..self.samples.len() {
                let sample = self.samples[i].sample;
                let subject = sample.subject(&circuit.name);
                report.counts.circuits += 1;
                let Ok((args, wire_args)) =
                    sample_args(&circuit.arguments, sample, seed(&circuit.name))
                else {
                    report.counts.skipped += 1;
                    report
                        .skips
                        .push(format!("{subject}: argument type has no value"));
                    continue;
                };
                self.circuit(
                    i,
                    &circuit.name,
                    &subject,
                    &state,
                    &state_hex,
                    &args,
                    &wire_args,
                    report,
                );
            }
        }
    }

    /// Initialize both sides; their initial states must agree.
    fn constructor(
        &mut self,
        ir: &MoonIr,
        report: &mut ContractReport,
    ) -> Option<(ContractState<Db>, String)> {
        let Ok((args, wire_args)) = sample_args(&ir.constructor.arguments, Sample::Zero, 0) else {
            report
                .skips
                .push("constructor: argument type has no value".to_owned());
            return None;
        };
        let zero = &self.samples[0];
        let mine = catch(|| {
            self.rt.block_on(
                zero.exec.initialize(
                    ConstructorContext {
                        initial_private_state: RuntimeValue::Null,
                        initial_zswap_local_state: CompactZswapLocalState::empty(CoinPublicKey(
                            COIN_PUBLIC_KEY,
                        )),
                        coin_public_key: CoinPublicKey(COIN_PUBLIC_KEY),
                        signing_key: moonproof_ledger::signatures::schnorr_signing_key(&[0x42; 32])
                            .expect("32 bytes are a schnorr key"),
                        time: Some(Timestamp::from_secs(BLOCK_TIME)),
                    },
                    args,
                ),
            )
        })
        .and_then(|r| r.map_err(|e| e.to_string()));
        let theirs = answer_state(self.oracle.request(&json!({
            "cmd": "init",
            "contractJs": self.contract_js,
            "coinPkHex": hex::encode(COIN_PUBLIC_KEY),
            "privateState": null,
            "ctorArgs": wire_args,
            "witnessNames": self.witness_names,
            "witnessQueue": zero.queue,
        })));
        match (mine, theirs) {
            (Ok(init), Ok((hex_state, bytes))) => {
                if state_bytes(&init.initial_contract_state) == bytes {
                    Some((init.initial_contract_state, hex_state))
                } else {
                    report.find(
                        "constructor",
                        FindingKind::ResultDiffers,
                        "initial state differs from compact-runtime's",
                    );
                    None
                }
            }
            (Err(_), Err(_)) => None,
            (Err(e), Ok(_)) => {
                report.find("constructor", FindingKind::MoonproofFails, &e);
                None
            }
            (Ok(_), Err(e)) => {
                report.find("constructor", FindingKind::OracleFails, &e);
                None
            }
        }
    }

    /// Run `name` under sample `i` on `MoonVM` and the official runtime
    /// from the same state, filing any disagreement under `subject`.
    #[expect(clippy::too_many_arguments, reason = "one call's whole setup")]
    fn circuit(
        &mut self,
        i: usize,
        name: &str,
        subject: &str,
        state: &ContractState<Db>,
        state_hex: &str,
        args: &RuntimeValue,
        wire_args: &[Value],
        report: &mut ContractReport,
    ) {
        let ctx = || CircuitCallContext {
            contract_address: ContractAddress(HashOutput(CONTRACT_ADDRESS)),
            contract_state: state.clone(),
            private_state: RuntimeValue::Null,
            ledger_parameters: INITIAL_PARAMETERS.clone(),
            coin_public_key: CoinPublicKey(COIN_PUBLIC_KEY),
            tblock: Timestamp::from_secs(BLOCK_TIME),
        };
        let mine = outcome(catch(|| {
            self.rt.block_on(
                self.samples[i]
                    .exec
                    .execute_circuit(name, ctx(), args.clone()),
            )
        }));
        let theirs = self.oracle_call(i, name, state_hex, wire_args);
        match (&mine, theirs) {
            (Ok((state, output)), Ok((their_state, their_output))) => {
                let same_output = their_output.as_ref().is_none_or(|o| o == output);
                if *state == their_state && same_output {
                    report.counts.matched += 1;
                } else {
                    report.find(
                        subject,
                        FindingKind::ResultDiffers,
                        &format!(
                            "state equal: {}, output {output:?} vs {their_output:?}",
                            *state == their_state
                        ),
                    );
                }
            }
            (Err(_), Err(_)) => report.counts.both_failed += 1,
            (Err(e), Ok(_)) => report.find(subject, FindingKind::MoonproofFails, e),
            (Ok(_), Err(e)) => report.find(subject, FindingKind::OracleFails, &e),
        }
    }

    fn oracle_call(
        &mut self,
        i: usize,
        name: &str,
        state_hex: &str,
        wire_args: &[Value],
    ) -> Result<(Vec<u8>, Option<Vec<String>>), String> {
        let answer = self
            .oracle
            .request(&json!({
                "cmd": "call",
                "contractJs": self.contract_js,
                "circuit": name,
                "stateHex": state_hex,
                "contractAddressHex": hex::encode(CONTRACT_ADDRESS),
                "coinPkHex": hex::encode(COIN_PUBLIC_KEY),
                "time": BLOCK_TIME,
                "privateState": null,
                "args": wire_args,
                "witnessNames": self.witness_names,
                "witnessQueue": self.samples[i].queue,
            }))
            .map_err(|e| e.to_string())?;
        if answer["ok"].as_bool() != Some(true) {
            return Err(answer["error"].as_str().unwrap_or("failed").to_owned());
        }
        let bytes = decode_state(answer["stateHex"].as_str().unwrap_or_default())?;
        let output = answer["output"]["atoms"].as_array().map(|atoms| {
            atoms
                .iter()
                .map(|a| a.as_str().unwrap_or_default().to_owned())
                .collect()
        });
        Ok((bytes, output))
    }
}

fn answer_state(answer: anyhow::Result<Value>) -> Result<(String, Vec<u8>), String> {
    let answer = answer.map_err(|e| e.to_string())?;
    if answer["ok"].as_bool() != Some(true) {
        return Err(answer["error"].as_str().unwrap_or("failed").to_owned());
    }
    let hex_state = answer["stateHex"].as_str().unwrap_or_default().to_owned();
    let bytes = decode_state(&hex_state)?;
    Ok((hex_state, bytes))
}

/// compact-runtime answers a whole `ContractState`; compare its data,
/// re-serialized by moonproof, with moonproof's.
fn decode_state(hex_state: &str) -> Result<Vec<u8>, String> {
    let raw = hex::decode(hex_state).map_err(|e| format!("state hex: {e}"))?;
    let state: ContractState<Db> =
        tagged_deserialize(&mut raw.as_slice()).map_err(|e| format!("state decode: {e}"))?;
    Ok(state_bytes(&state))
}

fn state_bytes(state: &ContractState<Db>) -> Vec<u8> {
    let mut out = Vec::new();
    tagged_serialize(&state.data, &mut out).expect("serializing to a Vec cannot fail");
    out
}

fn atoms(av: &AlignedValue) -> Vec<String> {
    av.value.0.iter().map(|a| hex::encode(&a.0)).collect()
}

fn outcome(r: Result<moonproof_vm::Result<ExecuteCircuitResult>, String>) -> Outcome {
    match r {
        Err(panic) => Err(panic),
        Ok(Err(e)) => Err(e.to_string()),
        Ok(Ok(r)) => Ok((state_bytes(&r.next_contract_state), atoms(&r.output))),
    }
}

/// Run `f`, turning a panic into its message.
fn catch<T>(f: impl FnOnce() -> T) -> Result<T, String> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).map_err(|p| {
        let msg = p
            .downcast_ref::<String>()
            .cloned()
            .or_else(|| p.downcast_ref::<&str>().map(|s| (*s).to_owned()))
            .unwrap_or_default();
        format!("panic: {msg}")
    })
}

fn truncate(s: &str) -> String {
    s.chars().take(300).collect()
}
