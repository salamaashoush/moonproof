//! Run one compiled contract three ways and report every disagreement.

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
use moonproof_vm::{CompactZswapLocalState, MoonVm, TraceLevel};
use serde::Serialize;
use serde_json::{Value, json};

use crate::oracle::Oracle;
use crate::values::{DefaultWitnesses, default_args, default_wire, default_wire_args};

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
    /// The bytecode VM and the AST interpreter disagree.
    ExecutorsDisagree,
}

impl fmt::Display for FindingKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::LiftFailed => "lift-failed",
            Self::CborRoundTrip => "cbor-round-trip",
            Self::MoonproofFails => "moonproof-fails",
            Self::OracleFails => "oracle-fails",
            Self::ResultDiffers => "result-differs",
            Self::ExecutorsDisagree => "executors-disagree",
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
    /// Calls skipped because an argument or witness type has no default.
    pub skipped: usize,
}

/// The outcome of one contract.
#[derive(Debug, Default, Clone, Serialize)]
pub struct ContractReport {
    pub contract: String,
    pub counts: Counts,
    pub findings: Vec<Finding>,
    pub skips: Vec<String>,
    /// Circuits `MoonVM` runs on the interpreter because the bytecode
    /// compiler cannot take them.
    pub interpreted: Vec<String>,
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
    let Some(witness_queue) = witness_queue(&ir, &mut report) else {
        return report;
    };
    let exec = exec_for(&ir);
    report.interpreted = exec.interpreted_circuits();
    let run = Run {
        contract_js: dir
            .join("contract")
            .join("index.js")
            .to_string_lossy()
            .into_owned(),
        witness_names: ir
            .witnesses
            .iter()
            .map(|w| w.name.clone())
            .filter(|n| !RUNTIME_WITNESSES.contains(&n.as_str()))
            .collect(),
        witness_queue,
        exec,
        oracle,
        rt,
    };
    run.contract(&ir, &mut report);
    report
}

fn exec_for(ir: &MoonIr) -> MoonVm<DefaultWitnesses> {
    MoonVm::new(
        Arc::new(ir.clone()),
        Arc::new(DefaultWitnesses(
            ir.witnesses
                .iter()
                .map(|w| (w.name.clone(), w.result_type.clone()))
                .collect(),
        )),
    )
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
    witness_queue: serde_json::Map<String, Value>,
    exec: MoonVm<DefaultWitnesses>,
    oracle: &'a mut Oracle,
    rt: &'a tokio::runtime::Runtime,
}

impl Run<'_> {
    fn contract(mut self, ir: &MoonIr, report: &mut ContractReport) {
        let Some((state, state_hex)) = self.constructor(ir, report) else {
            return;
        };
        for circuit in ir.circuits.iter().filter(|c| c.exported) {
            report.counts.circuits += 1;
            let (Ok(args), Ok(wire_args)) = (
                default_args(&circuit.arguments),
                default_wire_args(&circuit.arguments),
            ) else {
                report.counts.skipped += 1;
                report
                    .skips
                    .push(format!("{}: argument type has no default", circuit.name));
                continue;
            };
            self.circuit(&circuit.name, &state, &state_hex, &args, &wire_args, report);
        }
    }

    /// Initialize both sides; their initial states must agree.
    fn constructor(
        &mut self,
        ir: &MoonIr,
        report: &mut ContractReport,
    ) -> Option<(ContractState<Db>, String)> {
        let (Ok(args), Ok(wire_args)) = (
            default_args(&ir.constructor.arguments),
            default_wire_args(&ir.constructor.arguments),
        ) else {
            report
                .skips
                .push("constructor: argument type has no default".to_owned());
            return None;
        };
        let mine = catch(|| {
            self.rt.block_on(
                self.exec.initialize(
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
            "witnessQueue": self.witness_queue,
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

    /// Run `name` on the bytecode VM, the AST interpreter and the
    /// official runtime from the same state.
    fn circuit(
        &mut self,
        name: &str,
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
        let bytecode = outcome(catch(|| {
            self.rt
                .block_on(self.exec.execute_circuit(name, ctx(), args.clone()))
        }));
        let ast = outcome(catch(|| {
            self.rt.block_on(self.exec.execute_circuit_traced(
                name,
                ctx(),
                args.clone(),
                TraceLevel::Calls,
                None,
            ))
        }));
        // Both failing agrees, whatever each error says.
        if bytecode.is_ok() != ast.is_ok() || (bytecode.is_ok() && bytecode != ast) {
            report.find(
                name,
                FindingKind::ExecutorsDisagree,
                &format!("bytecode: {} | ast: {}", summary(&bytecode), summary(&ast)),
            );
        }
        let theirs = self.oracle_call(name, state_hex, wire_args);
        match (&bytecode, theirs) {
            (Ok((state, output)), Ok((their_state, their_output))) => {
                let same_output = their_output.as_ref().is_none_or(|o| o == output);
                if *state == their_state && same_output {
                    report.counts.matched += 1;
                } else {
                    report.find(
                        name,
                        FindingKind::ResultDiffers,
                        &format!(
                            "state equal: {}, output {output:?} vs {their_output:?}",
                            *state == their_state
                        ),
                    );
                }
            }
            (Err(_), Err(_)) => report.counts.both_failed += 1,
            (Err(e), Ok(_)) => report.find(name, FindingKind::MoonproofFails, e),
            (Ok(_), Err(e)) => report.find(name, FindingKind::OracleFails, &e),
        }
    }

    fn oracle_call(
        &mut self,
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
                "witnessQueue": self.witness_queue,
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

/// Every non-runtime witness answers its zero value, 64 times over.
fn witness_queue(
    ir: &MoonIr,
    report: &mut ContractReport,
) -> Option<serde_json::Map<String, Value>> {
    let mut queue = serde_json::Map::new();
    for w in ir
        .witnesses
        .iter()
        .filter(|w| !RUNTIME_WITNESSES.contains(&w.name.as_str()))
    {
        match default_wire(&w.result_type) {
            Ok(v) => {
                queue.insert(
                    w.name.clone(),
                    Value::Array(vec![json!({ "value": v }); 64]),
                );
            }
            Err(e) => {
                report.skips.push(format!("witness {}: {e}", w.name));
                return None;
            }
        }
    }
    Some(queue)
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

fn summary(o: &Outcome) -> String {
    match o {
        Ok(_) => "ok".to_owned(),
        Err(e) => truncate(e),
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
