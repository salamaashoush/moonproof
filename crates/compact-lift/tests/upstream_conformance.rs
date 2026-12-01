//! 3-way differential conformance suite:
//!
//!   Upstream `contract/index.js` (`@midnight-ntwrk/compact-runtime` 0.21.0)
//!     == Moonproof Fork IR (`runtime-ir.cbor` on `IrExecutable`)
//!     == Moonproof Lifted IR (`moonproof_compact_lift::lift_index_js` on `IrExecutable`)
//!
//! For every constructor and stateful circuit call (including revert boundary
//! cases), all three engines receive identical inputs, initial state, caller
//! key, contract address, block timestamp, and scripted witness queues, and
//! must match byte-for-byte on:
//!
//! 1. Success vs. revert outcome
//! 2. On-chain `ContractState.data.state` (`tagged_serialize` bytes)
//! 3. Circuit `input` and `output` `AlignedValue` (atoms + alignment)
//! 4. `privateTranscriptOutputs` (`Vec<AlignedValue>`)
//! 5. `publicTranscript` op sequence and `popeq` read results
//! 6. `ZswapLocalState` (`currentIndex`, `inputs`, `outputs`)
//! 7. Witness invocation order

use std::collections::{BTreeMap, VecDeque};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::{Arc, Mutex, OnceLock};

use moonproof_ledger::base_crypto::fab::{AlignedValue, AlignmentAtom, AlignmentSegment};
use moonproof_ledger::base_crypto::hash::HashOutput;
use moonproof_ledger::base_crypto::time::Timestamp;
use moonproof_ledger::coin_structure::contract::ContractAddress;
use moonproof_ledger::coin_structure::transfer::Recipient;
use moonproof_ledger::ledger::structure::INITIAL_PARAMETERS;
use moonproof_ledger::onchain_runtime::ops::Op;
use moonproof_ledger::onchain_runtime::result_mode::ResultModeGather;
use moonproof_ledger::onchain_runtime::state::ContractState;
use moonproof_ledger::serialize::{tagged_deserialize, tagged_serialize};
use moonproof_ledger::storage::db::InMemoryDB;
use moonproof_ledger::transient_crypto::curve::{EmbeddedFr, EmbeddedGroupAffine, Fr};
use moonproof_runtime::executable::{CircuitCallContext, ConstructorContext, ExecuteCircuitResult};
use moonproof_runtime::types::CoinPublicKey;
use moonproof_runtime::witnesses::WitnessResult;
use moonproof_runtime::{CompactZswapLocalState, IrDriverError, IrExecutable, Witnesses};
use moonproof_runtime_ir::RuntimeValue as Value;
use rand::SeedableRng;
use rand::rngs::StdRng;
use serde::Deserialize;
use serde_json::{Value as JsonValue, json};

const DEFAULT_COIN_PK: [u8; 32] = [0x01; 32];
const DEFAULT_CONTRACT_ADDR: [u8; 32] = [0x77; 32];
const DEFAULT_SIGNING_KEY: [u8; 32] = [0x42; 32];

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("crates/")
        .parent()
        .expect("repo root")
        .to_path_buf()
}

fn fixture_dir(name: &str) -> PathBuf {
    repo_root()
        .join("crates/test-fixtures/contracts")
        .join(name)
}

// =====================================================================
// Typed wire encoding for the NDJSON worker
// =====================================================================

/// Encode a `RuntimeValue` into the worker's unambiguous typed wire JSON.
///
/// NOTE: On the JS side, Compact `Field` and `Uint` values are `bigint`
/// (`{ "$bi": "..." }`) whereas Compact `Bytes<N>` are `Uint8Array`
/// (`{ "$u8": "<hex>" }`). Callers constructing `WireVal` specify exact
/// JS vs Rust types explicitly when a value is a `Field` (which Rust
/// accepts as either `Int` or 32-byte LE `Bytes`, while JS requires `bigint`).
#[derive(Debug, Clone)]
enum DualVal {
    Null,
    Bool(bool),
    /// Unsigned integer / `Uint` / `Field` passed as `bigint` in JS and `Int` (or LE bytes for >u128) in Rust.
    BigUint {
        decimal: String,
        rust_val: Value,
    },
    /// Byte vector (`Bytes<N>`) passed as `Uint8Array` in JS and `Value::Bytes` in Rust.
    Bytes(Vec<u8>),
    Array(Vec<DualVal>),
    Object(Vec<(String, DualVal)>),
}

impl DualVal {
    fn uint(n: u128) -> Self {
        Self::BigUint {
            decimal: n.to_string(),
            rust_val: Value::Int(i128::try_from(n).expect("u128 fits i128")),
        }
    }

    fn field_u64(n: u64) -> Self {
        Self::BigUint {
            decimal: n.to_string(),
            rust_val: Value::Int(i128::from(n)),
        }
    }

    fn field_fr(fr: Fr) -> Self {
        let mut le = fr.as_le_bytes();
        le.resize(32, 0);
        let decimal = le_bytes_to_decimal(&le);
        Self::BigUint {
            decimal,
            rust_val: Value::Bytes(le),
        }
    }

    fn bytes32(fill: u8) -> Self {
        Self::Bytes(vec![fill; 32])
    }

    fn struct_bytes32(fill: u8) -> Self {
        Self::Object(vec![("bytes".to_owned(), Self::bytes32(fill))])
    }

    fn jubjub_point(p: EmbeddedGroupAffine) -> Self {
        let x = p.x().expect("non-identity jubjub point");
        let y = p.y().expect("non-identity jubjub point");
        Self::Object(vec![
            ("x".to_owned(), Self::field_fr(x)),
            ("y".to_owned(), Self::field_fr(y)),
        ])
    }

    fn to_wire_json(&self) -> JsonValue {
        match self {
            Self::Null => JsonValue::Null,
            Self::Bool(b) => JsonValue::Bool(*b),
            Self::BigUint { decimal, .. } => json!({ "$bi": decimal }),
            Self::Bytes(b) => json!({ "$u8": hex::encode(b) }),
            Self::Array(items) => JsonValue::Array(items.iter().map(Self::to_wire_json).collect()),
            Self::Object(entries) => {
                let mut m = serde_json::Map::new();
                for (k, v) in entries {
                    m.insert(k.clone(), v.to_wire_json());
                }
                JsonValue::Object(m)
            }
        }
    }

    fn to_rust_value(&self) -> Value {
        match self {
            Self::Null => Value::Null,
            Self::Bool(b) => Value::Bool(*b),
            Self::BigUint { rust_val, .. } => rust_val.clone(),
            Self::Bytes(b) => Value::Bytes(b.clone()),
            Self::Array(items) => Value::Array(items.iter().map(Self::to_rust_value).collect()),
            Self::Object(entries) => {
                let mut m = BTreeMap::new();
                for (k, v) in entries {
                    m.insert(k.clone(), v.to_rust_value());
                }
                Value::Object(m)
            }
        }
    }
}

/// Convert arbitrary-length little-endian unsigned bytes to a base-10 string.
fn le_bytes_to_decimal(le: &[u8]) -> String {
    let mut limbs: Vec<u32> = vec![0];
    for &byte in le.iter().rev() {
        let mut carry = u32::from(byte);
        for d in &mut limbs {
            let val = (*d) * 256 + carry;
            *d = val % 10;
            carry = val / 10;
        }
        while carry > 0 {
            limbs.push(carry % 10);
            carry /= 10;
        }
    }
    while limbs.len() > 1 && *limbs.last().unwrap() == 0 {
        limbs.pop();
    }
    limbs
        .into_iter()
        .rev()
        .map(|d| char::from(b'0' + u8::try_from(d).unwrap()))
        .collect()
}

// =====================================================================
// Canonical normalized comparison types
// =====================================================================

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
struct NormAlignedValue {
    atoms: Vec<String>,
    alignment: Vec<String>,
}

impl NormAlignedValue {
    fn from_rust(av: &AlignedValue) -> Self {
        let atoms = av.value.0.iter().map(|a| hex::encode(&a.0)).collect();
        let alignment = av
            .alignment
            .0
            .iter()
            .map(|seg| match seg {
                AlignmentSegment::Atom(AlignmentAtom::Field) => "field".to_owned(),
                AlignmentSegment::Atom(AlignmentAtom::Bytes { length }) => {
                    format!("bytes:{length}")
                }
                AlignmentSegment::Atom(AlignmentAtom::Compress) => "compress".to_owned(),
                other => format!("{other:?}"),
            })
            .collect();
        Self { atoms, alignment }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
struct NormTranscriptOp {
    op: String,
    #[serde(default)]
    popeq_result: Option<NormAlignedValue>,
}

fn rust_op_tag(op: &Op<ResultModeGather, InMemoryDB>) -> &'static str {
    match op {
        Op::Noop { .. } => "noop",
        Op::Lt => "lt",
        Op::Eq => "eq",
        Op::Type => "type",
        Op::Size => "size",
        Op::New => "new",
        Op::And => "and",
        Op::Or => "or",
        Op::Neg => "neg",
        Op::Log => "log",
        Op::Root => "root",
        Op::Pop => "pop",
        Op::Popeq { .. } => "popeq",
        Op::Addi { .. } => "addi",
        Op::Subi { .. } => "subi",
        Op::Push { .. } => "push",
        Op::Branch { .. } => "branch",
        Op::Jmp { .. } => "jmp",
        Op::Add => "add",
        Op::Sub => "sub",
        Op::Concat { .. } => "concat",
        Op::Member => "member",
        Op::Rem { .. } => "rem",
        Op::Dup { .. } => "dup",
        Op::Swap { .. } => "swap",
        Op::Idx { .. } => "idx",
        Op::Ins { .. } => "ins",
        Op::Ckpt => "ckpt",
        _ => "unknown",
    }
}

fn normalize_rust_transcript(res: &ExecuteCircuitResult) -> Vec<NormTranscriptOp> {
    let mut popeq_iter = res.popeq_read_results.iter();
    res.public_transcript
        .iter()
        .map(|op| {
            let tag = rust_op_tag(op).to_owned();
            let popeq_result = if matches!(op, Op::Popeq { .. }) {
                popeq_iter.next().map(NormAlignedValue::from_rust)
            } else {
                None
            };
            NormTranscriptOp {
                op: tag,
                popeq_result,
            }
        })
        .collect()
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
struct NormCoin {
    nonce: String,
    color: String,
    value: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
struct NormZswapInput {
    coin: NormCoin,
    #[serde(default)]
    mt_index: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
struct NormZswapOutput {
    coin: NormCoin,
    recipient_is_left: bool,
    recipient_left: String,
    recipient_right: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
struct NormZswap {
    current_index: u64,
    inputs: Vec<NormZswapInput>,
    outputs: Vec<NormZswapOutput>,
}

impl NormZswap {
    fn from_rust(z: &CompactZswapLocalState) -> Self {
        let inputs = z
            .inputs
            .iter()
            .map(|q| NormZswapInput {
                coin: NormCoin {
                    nonce: hex::encode(q.nonce.0.0),
                    color: hex::encode(q.type_.0.0),
                    value: q.value.to_string(),
                },
                mt_index: Some(q.mt_index.to_string()),
            })
            .collect();
        let outputs = z
            .outputs
            .iter()
            .map(|o| {
                let (is_left, left, right) = match o.recipient {
                    Recipient::User(pk) => (true, hex::encode(pk.0.0), hex::encode([0u8; 32])),
                    Recipient::Contract(addr) => {
                        (false, hex::encode([0u8; 32]), hex::encode(addr.0.0))
                    }
                };
                NormZswapOutput {
                    coin: NormCoin {
                        nonce: hex::encode(o.coin_info.nonce.0.0),
                        color: hex::encode(o.coin_info.type_.0.0),
                        value: o.coin_info.value.to_string(),
                    },
                    recipient_is_left: is_left,
                    recipient_left: left,
                    recipient_right: right,
                }
            })
            .collect();
        Self {
            current_index: z.current_index,
            inputs,
            outputs,
        }
    }
}

fn canonical_state_data_bytes(state: &ContractState<InMemoryDB>) -> Vec<u8> {
    let mut buf = Vec::new();
    tagged_serialize(&state.data, &mut buf).expect("tagged_serialize(ChargedState)");
    buf
}

fn state_data_bytes_from_upstream_hex(hex_str: &str) -> Vec<u8> {
    let raw = hex::decode(hex_str).expect("valid upstream stateHex");
    let cs: ContractState<InMemoryDB> =
        tagged_deserialize(&mut raw.as_slice()).expect("deserialize upstream ContractState");
    canonical_state_data_bytes(&cs)
}

// =====================================================================
// Scripted witnesses shared identically across JS & Rust
// =====================================================================

#[derive(Debug, Clone)]
struct ScriptedWitnessEntry {
    value: DualVal,
    next_private_state: Option<DualVal>,
}

impl ScriptedWitnessEntry {
    fn pure(value: DualVal) -> Self {
        Self {
            value,
            next_private_state: None,
        }
    }

    fn rotating(value: DualVal, next_private_state: DualVal) -> Self {
        Self {
            value,
            next_private_state: Some(next_private_state),
        }
    }
}

#[derive(Debug, Clone, Default)]
struct WitnessScript {
    queues: BTreeMap<String, Vec<ScriptedWitnessEntry>>,
}

impl WitnessScript {
    fn push(mut self, name: &str, entry: ScriptedWitnessEntry) -> Self {
        self.queues.entry(name.to_owned()).or_default().push(entry);
        self
    }

    fn to_worker_json(&self) -> JsonValue {
        let mut map = serde_json::Map::new();
        for (name, entries) in &self.queues {
            let arr = entries
                .iter()
                .map(|e| {
                    let mut obj = serde_json::Map::new();
                    obj.insert("value".to_owned(), e.value.to_wire_json());
                    if let Some(ps) = &e.next_private_state {
                        obj.insert("nextPrivateState".to_owned(), ps.to_wire_json());
                    }
                    JsonValue::Object(obj)
                })
                .collect();
            map.insert(name.clone(), JsonValue::Array(arr));
        }
        JsonValue::Object(map)
    }
}

#[derive(Debug, Default)]
struct WitnessState {
    queues: BTreeMap<String, VecDeque<ScriptedWitnessEntry>>,
    calls: Vec<String>,
}

#[derive(Debug, Default)]
struct SharedScriptedWitnesses {
    inner: Mutex<WitnessState>,
}

impl SharedScriptedWitnesses {
    fn load(&self, script: &WitnessScript) {
        let mut guard = self.inner.lock().unwrap();
        guard.queues.clear();
        guard.calls.clear();
        for (k, v) in &script.queues {
            guard.queues.insert(k.clone(), v.iter().cloned().collect());
        }
    }

    fn take_calls(&self) -> Vec<String> {
        let mut guard = self.inner.lock().unwrap();
        std::mem::take(&mut guard.calls)
    }
}

impl Witnesses for SharedScriptedWitnesses {
    fn invoke(
        &self,
        witness_name: &str,
        _args: &Value,
        private_state: &Value,
    ) -> Result<WitnessResult, IrDriverError> {
        // Zswap built-in kernel witnesses are internal to `IrExecutable`
        // (upstream handles zswap inside `@midnight-ntwrk/compact-runtime`
        // directly without calling user `witnesses`).
        if matches!(witness_name, "createZswapInput" | "createZswapOutput") {
            return Ok(WitnessResult {
                observed: Value::Array(Vec::new()),
                next_private_state: private_state.clone(),
            });
        }
        let mut guard = self.inner.lock().unwrap();
        guard.calls.push(witness_name.to_owned());
        let entry = guard
            .queues
            .get_mut(witness_name)
            .and_then(VecDeque::pop_front)
            .ok_or_else(|| {
                IrDriverError::Witness(format!(
                    "conformance rust witness: no scripted response queued for '{witness_name}'"
                ))
            })?;
        let next_private_state = entry
            .next_private_state
            .map_or_else(|| private_state.clone(), |v| v.to_rust_value());
        Ok(WitnessResult {
            observed: entry.value.to_rust_value(),
            next_private_state,
        })
    }
}

// =====================================================================
// Persistent Bun/Node worker client
// =====================================================================

struct WorkerProcess {
    _child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct WorkerInitResp {
    ok: bool,
    #[serde(default)]
    error: Option<String>,
    #[serde(default)]
    state_hex: Option<String>,
    #[serde(default)]
    witness_calls: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct WorkerCallResp {
    ok: bool,
    #[serde(default)]
    has_proof_trace: bool,
    #[serde(default)]
    error: Option<String>,
    #[serde(default)]
    state_hex: Option<String>,
    #[serde(default)]
    result: JsonValue,
    #[serde(default)]
    input: Option<NormAlignedValue>,
    #[serde(default)]
    output: Option<NormAlignedValue>,
    #[serde(default)]
    private_transcript_outputs: Vec<NormAlignedValue>,
    #[serde(default)]
    public_transcript: Vec<NormTranscriptOp>,
    #[serde(default)]
    zswap: Option<NormZswap>,
    #[serde(default)]
    witness_calls: Vec<String>,
}

fn find_compact_runtime_node_path() -> Option<PathBuf> {
    if let Ok(explicit) = std::env::var("MOONPROOF_COMPACT_RUNTIME_NODE_PATH") {
        let p = PathBuf::from(explicit);
        if p.exists() {
            return Some(p);
        }
    }
    let root = repo_root();
    let bun_pkg =
        root.join("node_modules/.bun/@midnight-ntwrk+compact-runtime@0.21.0/node_modules");
    if bun_pkg.join("@midnight-ntwrk/compact-runtime").exists() {
        return Some(bun_pkg);
    }
    let direct = root.join("node_modules");
    if direct.join("@midnight-ntwrk/compact-runtime").exists() {
        return Some(direct);
    }
    None
}

fn spawn_worker() -> Result<WorkerProcess, String> {
    let Some(node_path) = find_compact_runtime_node_path() else {
        return Err(
            "@midnight-ntwrk/compact-runtime@0.21.0 not found under node_modules".to_owned(),
        );
    };
    let worker_script = repo_root().join("scripts/conformance-worker.mjs");
    let mut child = Command::new("bun")
        .arg(&worker_script)
        .env("NODE_PATH", &node_path)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .map_err(|e| format!("failed to spawn `bun {}`: {e}", worker_script.display()))?;

    let stdin = child.stdin.take().ok_or("worker stdin unavailable")?;
    let stdout = BufReader::new(child.stdout.take().ok_or("worker stdout unavailable")?);
    let mut proc = WorkerProcess {
        _child: child,
        stdin,
        stdout,
    };

    let ping: JsonValue = proc.request(&json!({ "cmd": "ping" }))?;
    if ping["ok"].as_bool() != Some(true) {
        return Err(format!("conformance worker ping failed: {ping}"));
    }
    Ok(proc)
}

impl WorkerProcess {
    fn request<T: for<'de> Deserialize<'de>>(&mut self, req: &JsonValue) -> Result<T, String> {
        let line = serde_json::to_string(req).map_err(|e| e.to_string())?;
        writeln!(self.stdin, "{line}").map_err(|e| format!("write to worker: {e}"))?;
        self.stdin
            .flush()
            .map_err(|e| format!("flush worker stdin: {e}"))?;

        let mut resp_line = String::new();
        let n = self
            .stdout
            .read_line(&mut resp_line)
            .map_err(|e| format!("read from worker: {e}"))?;
        if n == 0 {
            return Err("conformance worker exited unexpectedly".to_owned());
        }
        serde_json::from_str(&resp_line)
            .map_err(|e| format!("parse worker JSON `{resp_line}`: {e}"))
    }
}

fn shared_worker() -> Option<&'static Mutex<WorkerProcess>> {
    static WORKER: OnceLock<Result<Mutex<WorkerProcess>, String>> = OnceLock::new();
    let res = WORKER.get_or_init(|| spawn_worker().map(Mutex::new));
    match res {
        Ok(m) => Some(m),
        Err(reason) => {
            assert!(
                std::env::var("MOONPROOF_REQUIRE_CONFORMANCE").as_deref() != Ok("1"),
                "MOONPROOF_REQUIRE_CONFORMANCE=1 but conformance worker failed: {reason}"
            );
            eprintln!("skipping upstream conformance test: {reason}");
            None
        }
    }
}

// =====================================================================
// 3-Way Conformance Session (Upstream JS == Fork IR == Lifted IR)
// =====================================================================

struct ConformanceSession {
    fixture_name: String,
    contract_js: PathBuf,
    witness_names: Vec<String>,
    fork_exec: IrExecutable<SharedScriptedWitnesses>,
    fork_wits: Arc<SharedScriptedWitnesses>,
    lifted_exec: IrExecutable<SharedScriptedWitnesses>,
    lifted_wits: Arc<SharedScriptedWitnesses>,
    upstream_state_hex: String,
    fork_state: ContractState<InMemoryDB>,
    lifted_state: ContractState<InMemoryDB>,
    upstream_private_state: JsonValue,
    fork_private_state: Value,
    lifted_private_state: Value,
    coin_pk: [u8; 32],
    contract_addr: [u8; 32],
}

impl ConformanceSession {
    #[allow(clippy::too_many_lines)]
    async fn init(
        fixture: &str,
        ctor_args: &[DualVal],
        initial_private_state: DualVal,
        witness_script: WitnessScript,
    ) -> Option<Self> {
        let worker = shared_worker()?;
        let dir = fixture_dir(fixture);
        let contract_js = dir.join("contract/index.js");
        let fork_ir_path = dir.join("runtime-ir.cbor");

        let fork_wits = Arc::new(SharedScriptedWitnesses::default());
        let lifted_wits = Arc::new(SharedScriptedWitnesses::default());
        let fork_exec = IrExecutable::from_path(&fork_ir_path, Arc::clone(&fork_wits))
            .unwrap_or_else(|e| panic!("{fixture}: load fork IR: {e}"));
        let lifted_ir = moonproof_compact_lift::lift_index_js(&dir)
            .unwrap_or_else(|e| panic!("{fixture}: lift index.js: {e}"));
        let lifted_exec = IrExecutable::new(Arc::new(lifted_ir), Arc::clone(&lifted_wits));

        // User-declared witnesses only (exclude internal zswap hooks).
        let witness_names: Vec<String> = fork_exec
            .ir()
            .witnesses
            .iter()
            .map(|w| w.name.clone())
            .filter(|n| !matches!(n.as_str(), "createZswapInput" | "createZswapOutput"))
            .collect();

        // 1. Upstream JS `initialState`
        let js_ctor_args: Vec<JsonValue> = ctor_args.iter().map(DualVal::to_wire_json).collect();
        let js_init_req = json!({
            "cmd": "init",
            "contractJs": contract_js.to_string_lossy(),
            "coinPkHex": hex::encode(DEFAULT_COIN_PK),
            "privateState": initial_private_state.to_wire_json(),
            "ctorArgs": js_ctor_args,
            "witnessNames": witness_names,
            "witnessQueue": witness_script.to_worker_json(),
        });
        let js_resp: WorkerInitResp = worker
            .lock()
            .unwrap()
            .request(&js_init_req)
            .unwrap_or_else(|e| panic!("{fixture}: worker init RPC error: {e}"));
        assert!(
            js_resp.ok,
            "{fixture}: upstream initialState failed: {:?}",
            js_resp.error
        );
        let upstream_state_hex = js_resp.state_hex.expect("upstream init stateHex");
        let upstream_data = state_data_bytes_from_upstream_hex(&upstream_state_hex);

        // 2. Fork IR `initialize`
        let rust_ctor_arg = match ctor_args {
            [] => Value::Null,
            [single] => single.to_rust_value(),
            many => Value::Array(many.iter().map(DualVal::to_rust_value).collect()),
        };
        let make_ctor_ctx = || ConstructorContext {
            initial_private_state: initial_private_state.to_rust_value(),
            initial_zswap_local_state: CompactZswapLocalState::empty(CoinPublicKey(
                DEFAULT_COIN_PK,
            )),
            coin_public_key: CoinPublicKey(DEFAULT_COIN_PK),
            signing_key: moonproof_ledger::signatures::schnorr_signing_key(&DEFAULT_SIGNING_KEY)
                .expect("signing key"),
            time: None,
        };

        fork_wits.load(&witness_script);
        let fork_init = fork_exec
            .initialize(make_ctor_ctx(), rust_ctor_arg.clone())
            .await
            .unwrap_or_else(|e| panic!("{fixture}: fork IR initialize failed: {e}"));
        let fork_data = canonical_state_data_bytes(&fork_init.initial_contract_state);
        assert_eq!(
            fork_data, upstream_data,
            "{fixture}: initial StateValue bytes diverge (fork IR vs upstream JS)"
        );
        assert_eq!(
            fork_wits.take_calls(),
            js_resp.witness_calls,
            "{fixture}: init witness call log diverges (fork IR vs upstream JS)"
        );

        // 3. Lifted IR `initialize`
        lifted_wits.load(&witness_script);
        let lifted_init = lifted_exec
            .initialize(make_ctor_ctx(), rust_ctor_arg)
            .await
            .unwrap_or_else(|e| panic!("{fixture}: lifted IR initialize failed: {e}"));
        let lifted_data = canonical_state_data_bytes(&lifted_init.initial_contract_state);
        assert_eq!(
            lifted_data, upstream_data,
            "{fixture}: initial StateValue bytes diverge (lifted IR vs upstream JS)"
        );
        assert_eq!(
            lifted_wits.take_calls(),
            js_resp.witness_calls,
            "{fixture}: init witness call log diverges (lifted IR vs upstream JS)"
        );

        Some(Self {
            fixture_name: fixture.to_owned(),
            contract_js,
            witness_names,
            fork_exec,
            fork_wits,
            lifted_exec,
            lifted_wits,
            upstream_state_hex,
            fork_state: fork_init.initial_contract_state,
            lifted_state: lifted_init.initial_contract_state,
            upstream_private_state: initial_private_state.to_wire_json(),
            fork_private_state: fork_init.initial_private_state,
            lifted_private_state: lifted_init.initial_private_state,
            coin_pk: DEFAULT_COIN_PK,
            contract_addr: DEFAULT_CONTRACT_ADDR,
        })
    }

    #[allow(clippy::too_many_lines)]
    async fn step(
        &mut self,
        circuit: &str,
        args: &[DualVal],
        tblock_secs: u64,
        witness_script: WitnessScript,
        expect_ok: bool,
    ) {
        let worker = shared_worker().expect("worker initialized");
        let label = format!("{}::{circuit}", self.fixture_name);

        // 1. Upstream JS call
        let js_args: Vec<JsonValue> = args.iter().map(DualVal::to_wire_json).collect();
        let js_req = json!({
            "cmd": "call",
            "contractJs": self.contract_js.to_string_lossy(),
            "circuit": circuit,
            "stateHex": self.upstream_state_hex,
            "contractAddressHex": hex::encode(self.contract_addr),
            "coinPkHex": hex::encode(self.coin_pk),
            "time": tblock_secs,
            "privateState": self.upstream_private_state,
            "args": js_args,
            "witnessNames": self.witness_names,
            "witnessQueue": witness_script.to_worker_json(),
        });
        let js_resp: WorkerCallResp = worker
            .lock()
            .unwrap()
            .request(&js_req)
            .unwrap_or_else(|e| panic!("{label}: worker call RPC error: {e}"));

        // 2. Fork IR call
        let rust_args = match args {
            [] => Value::Null,
            [single] => single.to_rust_value(),
            many => Value::Array(many.iter().map(DualVal::to_rust_value).collect()),
        };
        self.fork_wits.load(&witness_script);
        let fork_res = self
            .fork_exec
            .execute_circuit(
                circuit,
                CircuitCallContext {
                    contract_address: ContractAddress(HashOutput(self.contract_addr)),
                    contract_state: self.fork_state.clone(),
                    private_state: self.fork_private_state.clone(),
                    ledger_parameters: INITIAL_PARAMETERS,
                    coin_public_key: CoinPublicKey(self.coin_pk),
                    tblock: Timestamp::from_secs(tblock_secs),
                },
                rust_args.clone(),
            )
            .await;

        // 3. Lifted IR call
        self.lifted_wits.load(&witness_script);
        let lifted_res = self
            .lifted_exec
            .execute_circuit(
                circuit,
                CircuitCallContext {
                    contract_address: ContractAddress(HashOutput(self.contract_addr)),
                    contract_state: self.lifted_state.clone(),
                    private_state: self.lifted_private_state.clone(),
                    ledger_parameters: INITIAL_PARAMETERS,
                    coin_public_key: CoinPublicKey(self.coin_pk),
                    tblock: Timestamp::from_secs(tblock_secs),
                },
                rust_args,
            )
            .await;

        assert_eq!(
            js_resp.ok, expect_ok,
            "{label}: upstream JS ok={} != expected ok={} (err={:?})",
            js_resp.ok, expect_ok, js_resp.error
        );
        assert_eq!(
            fork_res.is_ok(),
            expect_ok,
            "{label}: fork IR ok={} != expected ok={} (err={:?})",
            fork_res.is_ok(),
            expect_ok,
            fork_res.as_ref().err()
        );
        assert_eq!(
            lifted_res.is_ok(),
            expect_ok,
            "{label}: lifted IR ok={} != expected ok={} (err={:?})",
            lifted_res.is_ok(),
            expect_ok,
            lifted_res.as_ref().err()
        );

        if !expect_ok {
            return;
        }

        let fork_out = fork_res.unwrap();
        let lifted_out = lifted_res.unwrap();
        let js_state_hex = js_resp.state_hex.expect("upstream next stateHex");
        let js_data = state_data_bytes_from_upstream_hex(&js_state_hex);
        let js_zswap = js_resp.zswap.expect("upstream zswap");

        for (engine, out, wits) in [
            ("fork IR", &fork_out, &self.fork_wits),
            ("lifted IR", &lifted_out, &self.lifted_wits),
        ] {
            // (a) On-chain ledger StateValue bytes
            assert_eq!(
                canonical_state_data_bytes(&out.next_contract_state),
                js_data,
                "{label}: next StateValue bytes diverge ({engine} vs upstream JS)"
            );
            if js_resp.has_proof_trace {
                let js_input = js_resp.input.as_ref().expect("upstream input");
                let js_output = js_resp.output.as_ref().expect("upstream output");
                // (b) Circuit input AlignedValue
                assert_eq!(
                    &NormAlignedValue::from_rust(&out.input),
                    js_input,
                    "{label}: circuit input AlignedValue diverges ({engine} vs upstream JS)"
                );
                // (c) Circuit output AlignedValue
                assert_eq!(
                    &NormAlignedValue::from_rust(&out.output),
                    js_output,
                    "{label}: circuit output AlignedValue diverges ({engine} vs upstream JS)"
                );
                // (d) Private transcript outputs
                let rust_priv: Vec<NormAlignedValue> = out
                    .private_transcript_outputs
                    .iter()
                    .map(NormAlignedValue::from_rust)
                    .collect();
                assert_eq!(
                    rust_priv, js_resp.private_transcript_outputs,
                    "{label}: privateTranscriptOutputs diverge ({engine} vs upstream JS)"
                );
                // (e) Public transcript opcodes + popeq read results
                assert_eq!(
                    normalize_rust_transcript(out),
                    js_resp.public_transcript,
                    "{label}: publicTranscript diverges ({engine} vs upstream JS)"
                );
            } else {
                // Pure circuits skip `callProofDataTrace` in upstream JS;
                // verify scalar/bool return parity + Fork vs Lifted AlignedValue parity.
                if let Some(js_bool) = js_resp.result.as_bool() {
                    assert_eq!(
                        out.result,
                        Value::Bool(js_bool),
                        "{label}: pure circuit bool result diverges ({engine} vs upstream JS)"
                    );
                }
                assert_eq!(
                    NormAlignedValue::from_rust(&fork_out.output),
                    NormAlignedValue::from_rust(&lifted_out.output),
                    "{label}: pure circuit output diverges (fork IR vs lifted IR)"
                );
            }
            // (f) Zswap local state (currentIndex, inputs, outputs)
            assert_eq!(
                NormZswap::from_rust(&out.next_zswap_local_state),
                js_zswap,
                "{label}: zswapLocalState diverges ({engine} vs upstream JS)"
            );
            // (g) Witness invocation log
            assert_eq!(
                wits.take_calls(),
                js_resp.witness_calls,
                "{label}: witness call log diverges ({engine} vs upstream JS)"
            );
        }

        // Advance chained state for subsequent calls.
        self.upstream_state_hex = js_state_hex;
        self.fork_state = fork_out.next_contract_state;
        self.lifted_state = lifted_out.next_contract_state;
        self.fork_private_state = fork_out.next_private_state;
        self.lifted_private_state = lifted_out.next_private_state;
    }
}

// =====================================================================
// Fixture conformance matrix
// =====================================================================

#[tokio::test]
async fn conformance_counter() {
    let Some(mut s) =
        ConformanceSession::init("counter", &[], DualVal::Null, WitnessScript::default()).await
    else {
        return;
    };
    for _ in 0..3 {
        s.step("increment", &[], 0, WitnessScript::default(), true)
            .await;
    }
}

#[tokio::test]
async fn conformance_adder() {
    let Some(mut s) =
        ConformanceSession::init("adder", &[], DualVal::Null, WitnessScript::default()).await
    else {
        return;
    };
    s.step(
        "add",
        &[DualVal::field_u64(0)],
        0,
        WitnessScript::default(),
        true,
    )
    .await;
    s.step(
        "add",
        &[DualVal::field_u64(42)],
        0,
        WitnessScript::default(),
        true,
    )
    .await;
    s.step(
        "add",
        &[DualVal::field_u64(1_000_000_007)],
        0,
        WitnessScript::default(),
        true,
    )
    .await;
}

#[tokio::test]
async fn conformance_caller_probe() {
    let Some(mut s) =
        ConformanceSession::init("caller_probe", &[], DualVal::Null, WitnessScript::default())
            .await
    else {
        return;
    };
    s.step("get", &[], 0, WitnessScript::default(), true).await;
    s.step("capture", &[], 0, WitnessScript::default(), true)
        .await;
    s.step("get", &[], 0, WitnessScript::default(), true).await;
}

#[tokio::test]
async fn conformance_registry_with_rotating_witness() {
    let Some(mut s) =
        ConformanceSession::init("registry", &[], DualVal::uint(0), WitnessScript::default()).await
    else {
        return;
    };
    for (step_idx, delta) in [1u128, 7, 255].into_iter().enumerate() {
        let cur = u128::try_from(step_idx).unwrap();
        let wits = WitnessScript::default().push(
            "localCount",
            ScriptedWitnessEntry::rotating(DualVal::uint(cur), DualVal::uint(cur + 1)),
        );
        s.step("incrementBy", &[DualVal::uint(delta)], 0, wits, true)
            .await;
    }
}

#[tokio::test]
async fn conformance_members_merkle_tree() {
    let Some(mut s) =
        ConformanceSession::init("members", &[], DualVal::Null, WitnessScript::default()).await
    else {
        return;
    };
    s.step(
        "join",
        &[DualVal::bytes32(0x11)],
        0,
        WitnessScript::default(),
        true,
    )
    .await;
    s.step(
        "join",
        &[DualVal::bytes32(0x22)],
        0,
        WitnessScript::default(),
        true,
    )
    .await;

    // Invalid Merkle proof must revert identically on all 3 engines.
    let zero_siblings: Vec<DualVal> = (0..10)
        .map(|_| {
            DualVal::Object(vec![
                (
                    "sibling".to_owned(),
                    DualVal::Object(vec![("field".to_owned(), DualVal::field_u64(0))]),
                ),
                ("goes_left".to_owned(), DualVal::Bool(false)),
            ])
        })
        .collect();
    let bad_path = DualVal::Object(vec![
        ("leaf".to_owned(), DualVal::bytes32(0x99)),
        ("path".to_owned(), DualVal::Array(zero_siblings)),
    ]);
    let bad_wits =
        WitnessScript::default().push("membership", ScriptedWitnessEntry::pure(bad_path));
    s.step("prove", &[DualVal::bytes32(0x99)], 0, bad_wits, false)
        .await;
}

#[tokio::test]
async fn conformance_curve_points() {
    let Some(mut s) =
        ConformanceSession::init("curve_points", &[], DualVal::Null, WitnessScript::default())
            .await
    else {
        return;
    };
    let jubjub_gen = EmbeddedGroupAffine::generator();
    let jubjub_2 = jubjub_gen * EmbeddedFr::from(2u64);
    s.step(
        "swapJubjub",
        &[DualVal::jubjub_point(jubjub_gen)],
        0,
        WitnessScript::default(),
        true,
    )
    .await;
    s.step(
        "swapJubjub",
        &[DualVal::jubjub_point(jubjub_2)],
        0,
        WitnessScript::default(),
        true,
    )
    .await;

    let k1_id = DualVal::Object(vec![
        ("x".to_owned(), DualVal::uint(0)),
        ("y".to_owned(), DualVal::uint(0)),
        ("identity".to_owned(), DualVal::Bool(true)),
    ]);
    let r1_id = k1_id.clone();
    let ed_id = DualVal::Object(vec![
        ("x".to_owned(), DualVal::uint(0)),
        ("y".to_owned(), DualVal::uint(1)),
    ]);
    s.step(
        "swapK1",
        std::slice::from_ref(&k1_id),
        0,
        WitnessScript::default(),
        true,
    )
    .await;
    s.step("swapR1", &[r1_id], 0, WitnessScript::default(), true)
        .await;
    s.step(
        "swapEd",
        std::slice::from_ref(&ed_id),
        0,
        WitnessScript::default(),
        true,
    )
    .await;
    s.step(
        "setEdFromSignature",
        &[DualVal::Object(vec![
            ("r".to_owned(), ed_id),
            ("s".to_owned(), DualVal::uint(7)),
        ])],
        0,
        WitnessScript::default(),
        true,
    )
    .await;
    s.step(
        "setWeierstrass",
        &[DualVal::Object(vec![
            ("jubjub".to_owned(), DualVal::jubjub_point(jubjub_gen)),
            ("k1".to_owned(), k1_id),
        ])],
        0,
        WitnessScript::default(),
        true,
    )
    .await;
}

#[tokio::test]
async fn conformance_schnorr_valid_and_tampered() {
    let Some(mut s) =
        ConformanceSession::init("schnorr", &[], DualVal::Null, WitnessScript::default()).await
    else {
        return;
    };
    let mut rng = StdRng::seed_from_u64(0x5C4A_0001);
    let sk = EmbeddedFr::from(123_456_789u64);
    let pk = EmbeddedGroupAffine::generator() * sk;
    let msg = [Fr::from(11u64), Fr::from(22u64), Fr::from(33u64)];
    let sig = moonproof_ledger::transient_crypto::schnorr::sign(&mut rng, sk, &msg);
    let announcement = sig.announcement;
    let response_fr = Fr::from_le_bytes(&sig.response.as_le_bytes()).expect("EmbeddedFr -> Fr");

    let msg_val = DualVal::Array(msg.into_iter().map(DualVal::field_fr).collect());
    let valid_sig = DualVal::Object(vec![
        (
            "announcement".to_owned(),
            DualVal::jubjub_point(announcement),
        ),
        ("response".to_owned(), DualVal::field_fr(response_fr)),
    ]);
    let bad_sig = DualVal::Object(vec![
        (
            "announcement".to_owned(),
            DualVal::jubjub_point(announcement),
        ),
        (
            "response".to_owned(),
            DualVal::field_fr(response_fr + Fr::from(1u64)),
        ),
    ]);
    let pk_val = DualVal::jubjub_point(pk);

    s.step(
        "verifySchnorrN3",
        &[msg_val.clone(), valid_sig, pk_val.clone()],
        0,
        WitnessScript::default(),
        true,
    )
    .await;
    s.step(
        "verifySchnorrN3",
        &[msg_val, bad_sig, pk_val],
        0,
        WitnessScript::default(),
        true,
    )
    .await;
}

#[tokio::test]
async fn conformance_schnorr_gate() {
    let Some(mut s) =
        ConformanceSession::init("schnorr_gate", &[], DualVal::Null, WitnessScript::default())
            .await
    else {
        return;
    };
    s.step(
        "gatedBump",
        &[DualVal::field_u64(42)],
        0,
        WitnessScript::default(),
        true,
    )
    .await;
}

#[tokio::test]
async fn conformance_timelock_before_and_after_deadline() {
    let deadline: u64 = 1_800_000_000;
    let init_wits =
        WitnessScript::default().push("nextNonce", ScriptedWitnessEntry::pure(DualVal::uint(100)));
    let Some(mut s) = ConformanceSession::init(
        "timelock",
        &[DualVal::uint(u128::from(deadline))],
        DualVal::Null,
        init_wits,
    )
    .await
    else {
        return;
    };

    // Before deadline: must revert on all 3 engines.
    let wits_early =
        WitnessScript::default().push("nextNonce", ScriptedWitnessEntry::pure(DualVal::uint(101)));
    s.step("open", &[], deadline - 1, wits_early, false).await;

    // At/after deadline: must succeed and match StateValue + privateTranscriptOutputs.
    let wits_ready =
        WitnessScript::default().push("nextNonce", ScriptedWitnessEntry::pure(DualVal::uint(102)));
    s.step("open", &[], deadline, wits_ready, true).await;
}

#[tokio::test]
async fn conformance_mint_zswap_outputs() {
    let Some(mut s) =
        ConformanceSession::init("mint", &[], DualVal::Null, WitnessScript::default()).await
    else {
        return;
    };
    // First mint under domain_sep 0xAA (exercises first-mint branch).
    s.step(
        "mint",
        &[
            DualVal::bytes32(0xAA),
            DualVal::uint(1_000),
            DualVal::bytes32(0xBB),
            DualVal::struct_bytes32(0xCC),
        ],
        0,
        WitnessScript::default(),
        true,
    )
    .await;
    // Second mint under same domain_sep 0xAA (exercises accumulation add branch).
    s.step(
        "mint",
        &[
            DualVal::bytes32(0xAA),
            DualVal::uint(500),
            DualVal::bytes32(0xDD),
            DualVal::struct_bytes32(0xEE),
        ],
        0,
        WitnessScript::default(),
        true,
    )
    .await;
}

#[tokio::test]
async fn conformance_token_deposit() {
    let Some(mut s) = ConformanceSession::init(
        "token_deposit",
        &[],
        DualVal::Null,
        WitnessScript::default(),
    )
    .await
    else {
        return;
    };
    let coin = DualVal::Object(vec![
        ("nonce".to_owned(), DualVal::bytes32(0x21)),
        ("color".to_owned(), DualVal::bytes32(0x22)),
        ("value".to_owned(), DualVal::uint(250)),
    ]);
    s.step(
        "deposit",
        &[coin.clone(), DualVal::uint(250)],
        0,
        WitnessScript::default(),
        true,
    )
    .await;
    let coin2 = DualVal::Object(vec![
        ("nonce".to_owned(), DualVal::bytes32(0x23)),
        ("color".to_owned(), DualVal::bytes32(0x22)),
        ("value".to_owned(), DualVal::uint(750)),
    ]);
    s.step(
        "deposit",
        &[coin2, DualVal::uint(999)],
        0,
        WitnessScript::default(),
        true,
    )
    .await;
}

#[tokio::test]
async fn conformance_vault_deposit_and_withdraw() {
    let Some(mut s) =
        ConformanceSession::init("vault", &[], DualVal::Null, WitnessScript::default()).await
    else {
        return;
    };
    let coin = DualVal::Object(vec![
        ("nonce".to_owned(), DualVal::bytes32(0x31)),
        ("color".to_owned(), DualVal::bytes32(0x32)),
        ("value".to_owned(), DualVal::uint(500)),
    ]);
    s.step("deposit", &[coin], 0, WitnessScript::default(), true)
        .await;

    let qcoin = DualVal::Object(vec![
        ("nonce".to_owned(), DualVal::bytes32(0x31)),
        ("color".to_owned(), DualVal::bytes32(0x32)),
        ("value".to_owned(), DualVal::uint(500)),
        ("mt_index".to_owned(), DualVal::uint(0)),
    ]);
    // Partial withdraw (produces both sent coin and change coin).
    s.step(
        "withdraw",
        &[qcoin, DualVal::struct_bytes32(0x44), DualVal::uint(200)],
        0,
        WitnessScript::default(),
        true,
    )
    .await;
}

#[tokio::test]
async fn conformance_unshielded_payout() {
    let Some(mut s) = ConformanceSession::init(
        "unshielded_payout",
        &[],
        DualVal::Null,
        WitnessScript::default(),
    )
    .await
    else {
        return;
    };
    s.step(
        "deposit",
        &[DualVal::bytes32(0x55), DualVal::uint(1_000)],
        0,
        WitnessScript::default(),
        true,
    )
    .await;
    s.step(
        "payout",
        &[
            DualVal::bytes32(0x55),
            DualVal::uint(400),
            DualVal::struct_bytes32(0x66),
        ],
        0,
        WitnessScript::default(),
        true,
    )
    .await;
}

#[tokio::test]
#[allow(clippy::too_many_lines)]
async fn conformance_predicate_registry_lifecycle_and_reverts() {
    let owner_sk = DualVal::bytes32(0xAB);
    let wrong_sk = DualVal::bytes32(0xCD);
    // Initial owner Either<Bytes<32>, ContractAddress> = left(owner_pk) where
    // Ownable derives pk = persistentHash(pad(32, "ownable:pk"), sk) OR uses
    // the exact constructor arg; pass `is_left: true` with `left = bytes32`
    // and test read/attest/pause flows.
    let initial_owner = DualVal::Object(vec![
        ("is_left".to_owned(), DualVal::Bool(true)),
        ("left".to_owned(), DualVal::bytes32(0x01)),
        ("right".to_owned(), DualVal::struct_bytes32(0x00)),
    ]);
    let Some(mut s) = ConformanceSession::init(
        "predicate_registry",
        &[initial_owner],
        DualVal::Null,
        WitnessScript::default(),
    )
    .await
    else {
        return;
    };

    s.step("owner", &[], 0, WitnessScript::default(), true)
        .await;
    s.step("isPaused", &[], 0, WitnessScript::default(), true)
        .await;

    // Non-owner pause must revert identically on all 3 engines.
    let bad_owner_wits =
        WitnessScript::default().push("wit_OwnableSK", ScriptedWitnessEntry::pure(wrong_sk));
    s.step("pause", &[], 0, bad_owner_wits, false).await;

    // Attest age >= 18 with witness age=25 -> succeeds; check isAttested -> true.
    let subject = DualVal::bytes32(0x71);
    let age_ok_wits = WitnessScript::default()
        .push("ageValue", ScriptedWitnessEntry::pure(DualVal::uint(25)))
        .push(
            "verifierIdHash",
            ScriptedWitnessEntry::pure(DualVal::bytes32(0x81)),
        );
    s.step(
        "attestAgeGte",
        &[subject.clone(), DualVal::uint(18)],
        0,
        age_ok_wits,
        true,
    )
    .await;
    s.step(
        "isAttested",
        std::slice::from_ref(&subject),
        0,
        WitnessScript::default(),
        true,
    )
    .await;

    // Attest age >= 21 with witness age=19 -> must revert on all 3 engines.
    let age_fail_wits = WitnessScript::default()
        .push("ageValue", ScriptedWitnessEntry::pure(DualVal::uint(19)))
        .push(
            "verifierIdHash",
            ScriptedWitnessEntry::pure(DualVal::bytes32(0x82)),
        );
    s.step(
        "attestAgeGte",
        &[DualVal::bytes32(0x72), DualVal::uint(21)],
        0,
        age_fail_wits,
        false,
    )
    .await;

    // Attest email verified = 1 -> succeeds; verified = 0 -> reverts.
    let email_ok = WitnessScript::default()
        .push(
            "emailVerifiedFlag",
            ScriptedWitnessEntry::pure(DualVal::uint(1)),
        )
        .push(
            "verifierIdHash",
            ScriptedWitnessEntry::pure(DualVal::bytes32(0x83)),
        );
    s.step(
        "attestEmailVerified",
        &[DualVal::bytes32(0x73)],
        0,
        email_ok,
        true,
    )
    .await;
    let email_fail = WitnessScript::default()
        .push(
            "emailVerifiedFlag",
            ScriptedWitnessEntry::pure(DualVal::uint(0)),
        )
        .push(
            "verifierIdHash",
            ScriptedWitnessEntry::pure(DualVal::bytes32(0x84)),
        );
    s.step(
        "attestEmailVerified",
        &[DualVal::bytes32(0x74)],
        0,
        email_fail,
        false,
    )
    .await;

    // Attest KYC >= 2 with witness kycLevel=3 -> succeeds.
    let kyc_ok = WitnessScript::default()
        .push("kycLevel", ScriptedWitnessEntry::pure(DualVal::uint(3)))
        .push(
            "verifierIdHash",
            ScriptedWitnessEntry::pure(DualVal::bytes32(0x85)),
        );
    s.step(
        "attestKycGte",
        &[DualVal::bytes32(0x75), DualVal::uint(2)],
        0,
        kyc_ok,
        true,
    )
    .await;

    let _ = owner_sk;
}
