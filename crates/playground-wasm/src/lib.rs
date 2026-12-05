//! `moonproof-playground-wasm` — full Midnight/Compact developer toolchain in
//! browser WebAssembly.
//!
//! Exposes [`Playground`] to a browser Web Worker: an in-browser Midnight
//! simulator, static (`MP001`–`MP005`) and dynamic privacy auditor, real
//! Halo2 ZKIR `k`/rows profiler, stock `compactc` `index.js` lifter,
//! 9-language SDK codegen, coverage and `-vvv` execution tracer,
//! snapshots/time-travel, and BIP-39 dev wallet accounts. The editor's
//! language server is `moonproof lsp` itself, run in the playground's Linux.

#![forbid(unsafe_code)]

pub mod accounts;
pub mod codegen_bridge;
pub mod introspect;
pub mod manifest;
pub mod profiler;
pub mod simulator;

use std::collections::BTreeMap;

use base64::Engine as _;
#[cfg(target_arch = "wasm32")]
use serde_json::Value as JsonValue;

#[cfg(target_arch = "wasm32")]
use std::cell::RefCell;
#[cfg(target_arch = "wasm32")]
use wasm_bindgen::prelude::*;

#[cfg(target_arch = "wasm32")]
thread_local! {
    static LAST_PANIC: RefCell<Option<String>> = const { RefCell::new(None) };
}

#[cfg(target_arch = "wasm32")]
fn install_panic_hook() {
    std::panic::set_hook(Box::new(|info| {
        let msg = info.to_string();
        LAST_PANIC.with(|slot| *slot.borrow_mut() = Some(msg));
    }));
}

/// Return and clear the last captured WASM panic message (if any).
#[cfg(target_arch = "wasm32")]
#[wasm_bindgen(js_name = "takePanic")]
pub fn take_panic() -> Option<String> {
    LAST_PANIC.with(|slot| slot.borrow_mut().take())
}

/// Crate version string.
#[cfg(target_arch = "wasm32")]
#[wasm_bindgen]
pub fn version() -> String {
    env!("CARGO_PKG_VERSION").to_owned()
}

/// Browser-exposed Midnight Playground simulator & toolchain session.
#[cfg(target_arch = "wasm32")]
#[wasm_bindgen]
pub struct Playground {
    engine: simulator::PlaygroundEngine,
}

#[cfg(target_arch = "wasm32")]
#[wasm_bindgen]
impl Playground {
    #[wasm_bindgen(constructor)]
    pub fn new() -> Self {
        install_panic_hook();
        Self {
            engine: simulator::PlaygroundEngine::new(),
        }
    }

    #[wasm_bindgen(js_name = "resetNetwork")]
    pub fn reset_network(&mut self) -> String {
        self.engine.reset_network();
        to_json(&self.engine.network_info())
    }

    #[wasm_bindgen(js_name = "clearAll")]
    pub fn clear_all(&mut self) -> String {
        self.engine.clear_all();
        to_json(&self.engine.network_info())
    }

    #[wasm_bindgen(js_name = "networkInfo")]
    pub fn network_info(&self) -> String {
        to_json(&self.engine.network_info())
    }

    #[wasm_bindgen(js_name = "devAccounts")]
    pub fn dev_accounts(&self) -> String {
        to_json(self.engine.accounts())
    }

    #[wasm_bindgen(js_name = "fundAccount")]
    pub fn fund_account(&mut self, name: &str, night: u64, dust: u64) -> Result<String, JsValue> {
        self.engine
            .fund_account(name, night, dust)
            .map(|a| to_json(&a))
            .map_err(js_err)
    }

    #[wasm_bindgen(js_name = "transferNight")]
    pub fn transfer_night(&mut self, from: &str, to: &str, amount: u64) -> Result<String, JsValue> {
        self.engine
            .transfer_night(from, to, amount)
            .map(|v| to_json(&v))
            .map_err(js_err)
    }

    #[wasm_bindgen(js_name = "createWalletAccount")]
    pub fn create_wallet_account(
        &mut self,
        name: &str,
        mnemonic: Option<String>,
    ) -> Result<String, JsValue> {
        self.engine
            .create_wallet_account(name, mnemonic.as_deref())
            .map(|a| to_json(&a))
            .map_err(js_err)
    }

    #[wasm_bindgen(js_name = "generateMnemonic")]
    pub fn generate_mnemonic(&self, words: usize) -> Result<String, JsValue> {
        simulator::PlaygroundEngine::generate_mnemonic(words).map_err(js_err)
    }

    #[wasm_bindgen(js_name = "validateMnemonic")]
    pub fn validate_mnemonic(&self, phrase: &str) -> bool {
        simulator::PlaygroundEngine::validate_mnemonic(phrase)
    }

    #[wasm_bindgen]
    pub fn warp(&mut self, delta_secs: u64) -> String {
        to_json(&self.engine.warp(delta_secs))
    }

    #[wasm_bindgen(js_name = "mineBlocks")]
    pub fn mine_blocks(&mut self, blocks: u64) -> String {
        to_json(&self.engine.mine_blocks(blocks))
    }

    #[wasm_bindgen]
    pub fn snapshot(&mut self, label: Option<String>) -> String {
        to_json(&self.engine.snapshot(label.as_deref()))
    }

    #[wasm_bindgen(js_name = "revertSnapshot")]
    pub fn revert_snapshot(&mut self, id: u64) -> Result<String, JsValue> {
        self.engine
            .revert_snapshot(id)
            .map(|info| to_json(&info))
            .map_err(js_err)
    }

    /// Register a compiled contract from base64-encoded `contract.mpir` and a
    /// JSON map of `{ circuitName: base64OrUtf8Zkir }`.
    #[wasm_bindgen(js_name = "registerCborBase64")]
    pub fn register_cbor_base64(
        &mut self,
        name: &str,
        cbor_b64: &str,
        zkir_json_map: &str,
    ) -> Result<String, JsValue> {
        let cbor = base64::engine::general_purpose::STANDARD
            .decode(cbor_b64.trim())
            .map_err(|e| js_err(format!("decode base64 cbor: {e}")))?;
        let zkir = decode_zkir_map(zkir_json_map).map_err(js_err)?;
        self.engine
            .register_cbor(name, cbor, zkir)
            .map(|s| to_json(&s))
            .map_err(js_err)
    }

    /// Register a stock `compactc` contract by lifting `contract/index.js`,
    /// `compiler/contract-info.json` and `compiler/typed-ir.sexp` directly in
    /// browser WASM; `contract/index.js.map`, when given, places what the
    /// audit finds in the Compact source.
    #[wasm_bindgen(js_name = "registerLifted")]
    pub fn register_lifted(
        &mut self,
        name: &str,
        index_js: &str,
        contract_info_json: &str,
        typed_ir: &str,
        source_map: Option<String>,
        zkir_json_map: &str,
    ) -> Result<String, JsValue> {
        let zkir = decode_zkir_map(zkir_json_map).map_err(js_err)?;
        self.engine
            .register_lifted(
                name,
                index_js,
                contract_info_json,
                typed_ir,
                source_map.as_deref(),
                zkir,
            )
            .map(|s| to_json(&s))
            .map_err(js_err)
    }

    #[wasm_bindgen(js_name = "listCompiled")]
    pub fn list_compiled(&self) -> String {
        to_json(&self.engine.list_compiled())
    }

    #[wasm_bindgen(js_name = "contractSurface")]
    pub fn contract_surface(&self, name: &str) -> Result<String, JsValue> {
        self.engine
            .contract_surface(name)
            .map(|s| to_json(&s))
            .map_err(js_err)
    }

    /// Audit a registered contract; `manifest` is the project's
    /// `moonproof.toml`, whose `[audit] allow` it honours.
    #[wasm_bindgen]
    pub fn audit(&self, name: &str, manifest: Option<String>) -> Result<String, JsValue> {
        let allow = manifest
            .as_deref()
            .map(manifest::audit_allow)
            .transpose()
            .map_err(js_err)?
            .unwrap_or_default();
        self.engine
            .audit_contract(name, allow)
            .map(|b| to_json(&b))
            .map_err(js_err)
    }

    #[wasm_bindgen]
    pub fn profile(&self, name: &str) -> Result<String, JsValue> {
        self.engine
            .profile_contract(name)
            .map(|r| to_json(&r))
            .map_err(js_err)
    }

    #[wasm_bindgen]
    pub fn codegen(&self, name: &str, lang: &str) -> Result<String, JsValue> {
        self.engine
            .codegen_contract(name, lang)
            .map(|b| to_json(&b))
            .map_err(js_err)
    }

    #[wasm_bindgen]
    pub fn deploy(
        &mut self,
        contract_name: &str,
        sender: &str,
        args_json: &str,
        private_state_json: &str,
        witnesses_json: &str,
    ) -> Result<String, JsValue> {
        let args: Vec<JsonValue> = parse_json_or_default(args_json).map_err(js_err)?;
        let priv_state: JsonValue = parse_json_or_default(private_state_json).map_err(js_err)?;
        let witnesses: BTreeMap<String, JsonValue> =
            parse_json_or_default(witnesses_json).map_err(js_err)?;
        self.engine
            .deploy_contract(contract_name, sender, &args, &priv_state, witnesses)
            .map(|d| to_json(&d))
            .map_err(js_err)
    }

    #[wasm_bindgen(js_name = "listDeployed")]
    pub fn list_deployed(&self) -> String {
        to_json(&self.engine.list_deployed())
    }

    #[wasm_bindgen(js_name = "readLedger")]
    pub fn read_ledger(&self, address: &str) -> Result<String, JsValue> {
        self.engine
            .read_ledger(address)
            .map(|v| to_json(&v))
            .map_err(js_err)
    }

    #[wasm_bindgen(js_name = "readPrivateState")]
    pub fn read_private_state(&self, address: &str, account: &str) -> Result<String, JsValue> {
        self.engine
            .read_private_state(address, account)
            .map(|v| to_json(&v))
            .map_err(js_err)
    }

    #[wasm_bindgen(js_name = "setPrivateState")]
    pub fn set_private_state(
        &mut self,
        address: &str,
        account: &str,
        value_json: &str,
    ) -> Result<String, JsValue> {
        let val: JsonValue = parse_json_or_default(value_json).map_err(js_err)?;
        self.engine
            .set_private_state(address, account, &val)
            .map(|v| to_json(&v))
            .map_err(js_err)
    }

    #[wasm_bindgen(js_name = "setWitnessOverrides")]
    pub fn set_witness_overrides(
        &mut self,
        address: &str,
        witnesses_json: &str,
    ) -> Result<(), JsValue> {
        let overrides: BTreeMap<String, JsonValue> =
            parse_json_or_default(witnesses_json).map_err(js_err)?;
        self.engine
            .set_witness_overrides(address, overrides)
            .map_err(js_err)
    }

    #[wasm_bindgen]
    pub fn coverage(&self, address: &str) -> Result<String, JsValue> {
        self.engine
            .coverage_report(address)
            .map(|c| to_json(&c))
            .map_err(js_err)
    }

    #[wasm_bindgen(js_name = "callCircuit")]
    #[expect(clippy::too_many_arguments, reason = "wasm-bindgen flat signature")]
    pub fn call_circuit(
        &mut self,
        address: &str,
        circuit_name: &str,
        sender: &str,
        args_json: &str,
        witnesses_json: Option<String>,
        private_state_json: Option<String>,
        simulate: bool,
    ) -> Result<String, JsValue> {
        let args: Vec<JsonValue> = parse_json_or_default(args_json).map_err(js_err)?;
        let witnesses: Option<BTreeMap<String, JsonValue>> = match witnesses_json {
            Some(s) if !s.trim().is_empty() => Some(parse_json_or_default(&s).map_err(js_err)?),
            _ => None,
        };
        let priv_ov: Option<JsonValue> = match private_state_json {
            Some(s) if !s.trim().is_empty() => Some(parse_json_or_default(&s).map_err(js_err)?),
            _ => None,
        };
        self.engine
            .call_circuit(
                address,
                circuit_name,
                sender,
                &args,
                witnesses,
                priv_ov.as_ref(),
                simulate,
            )
            .map(|o| to_json(&o))
            .map_err(js_err)
    }
}

/// The audit's rules: id, slug, title, description and severity.
#[cfg(target_arch = "wasm32")]
#[wasm_bindgen(js_name = "auditRules")]
pub fn audit_rules() -> String {
    to_json(&simulator::audit_rules())
}

/// The `[audit] allow` entries of `manifest`, as JSON.
#[cfg(target_arch = "wasm32")]
#[wasm_bindgen(js_name = "auditAllow")]
pub fn audit_allow(manifest: &str) -> Result<String, JsValue> {
    manifest::audit_allow(manifest)
        .map(|entries| to_json(&entries))
        .map_err(js_err)
}

/// `manifest` with `key` in its `[audit] allow`.
#[cfg(target_arch = "wasm32")]
#[wasm_bindgen(js_name = "allowInManifest")]
pub fn allow_in_manifest(manifest: &str, key: &str) -> Result<String, JsValue> {
    manifest::allow(manifest, key).map_err(js_err)
}

/// `manifest` without `key` in its `[audit] allow`.
#[cfg(target_arch = "wasm32")]
#[wasm_bindgen(js_name = "disallowInManifest")]
pub fn disallow_in_manifest(manifest: &str, key: &str) -> Result<String, JsValue> {
    manifest::disallow(manifest, key).map_err(js_err)
}

/// Parse a JSON map of `circuit_name -> zkir json string or "b64:..."` into raw bytes.
pub fn decode_zkir_map(raw: &str) -> Result<BTreeMap<String, Vec<u8>>, String> {
    if raw.trim().is_empty() {
        return Ok(BTreeMap::new());
    }
    let map: BTreeMap<String, String> =
        serde_json::from_str(raw).map_err(|e| format!("parse zkir map JSON: {e}"))?;
    let mut out = BTreeMap::new();
    for (k, v) in map {
        let bytes = if let Some(b64) = v.strip_prefix("b64:") {
            base64::engine::general_purpose::STANDARD
                .decode(b64.trim())
                .map_err(|e| format!("decode base64 zkir `{k}`: {e}"))?
        } else {
            v.into_bytes()
        };
        out.insert(k, bytes);
    }
    Ok(out)
}

#[cfg(target_arch = "wasm32")]
fn parse_json_or_default<T: serde::de::DeserializeOwned + Default>(raw: &str) -> Result<T, String> {
    if raw.trim().is_empty() {
        return Ok(T::default());
    }
    serde_json::from_str(raw).map_err(|e| format!("invalid JSON: {e}"))
}

#[cfg(target_arch = "wasm32")]
fn to_json<T: serde::Serialize + ?Sized>(val: &T) -> String {
    serde_json::to_string(val).unwrap_or_else(|_| "null".to_owned())
}

#[cfg(target_arch = "wasm32")]
fn js_err(msg: String) -> JsValue {
    JsValue::from_str(&msg)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn simulator_deploys_calls_profiles_audits_and_codegens_counter() {
        let fixture_dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../test-fixtures/contracts/counter");
        let cbor = std::fs::read(fixture_dir.join("contract.mpir")).expect("counter cbor");
        let zkir = std::fs::read(fixture_dir.join("zkir/increment.zkir")).expect("counter zkir");

        let mut engine = simulator::PlaygroundEngine::new();
        let mut zkir_map = BTreeMap::new();
        zkir_map.insert("increment".to_owned(), zkir);

        let surface = engine
            .register_cbor("counter", cbor, zkir_map)
            .expect("register counter");
        assert_eq!(surface.name, "counter");
        assert!(surface.circuits.iter().any(|c| c.name == "increment"));

        // Deploy and verify initial ledger state == 0.
        let deployed = engine
            .deploy_contract("counter", "alice", &[], &json!(null), BTreeMap::new())
            .expect("deploy counter");
        assert_eq!(deployed.ledger["round"], json!(0));

        // Simulate increment — does not mutate live ledger.
        let sim = engine
            .call_circuit(
                &deployed.address,
                "increment",
                "alice",
                &[],
                None,
                None,
                true,
            )
            .expect("simulate increment");
        assert!(sim.ok);
        assert_eq!(sim.ledger_after["round"], json!(1));
        assert_eq!(
            engine.read_ledger(&deployed.address).unwrap()["round"],
            json!(0)
        );

        // Snapshot, real call, verify round == 1, then revert snapshot -> round == 0.
        let snap = engine.snapshot(Some("before-inc"));
        let res = engine
            .call_circuit(
                &deployed.address,
                "increment",
                "alice",
                &[],
                None,
                None,
                false,
            )
            .expect("call increment");
        assert!(res.ok);
        assert_eq!(res.ledger_after["round"], json!(1));
        assert!(res.coverage.circuits_hit >= 1);
        assert_ne!(res.trace_text, "");
        let [call] = res.trace.as_slice() else {
            panic!("one root step, got {:?}", res.trace);
        };
        assert_eq!(call.kind, simulator::TraceStepKind::Call);
        assert_eq!(call.text, "counter.increment");
        let kinds: Vec<_> = call.children.iter().map(|step| step.kind).collect();
        assert_eq!(
            kinds,
            [
                simulator::TraceStepKind::Ledger,
                simulator::TraceStepKind::Return
            ]
        );
        assert_eq!(call.children[0].text, "Counter.increment");

        engine.revert_snapshot(snap.id).expect("revert snapshot");
        assert_eq!(
            engine.read_ledger(&deployed.address).unwrap()["round"],
            json!(0)
        );

        // Static privacy audit runs cleanly.
        let audit = engine.audit_contract("counter", Vec::new()).expect("audit");
        assert_eq!(audit.contract, "counter");

        // Halo2 ZKIR profiler returns real k and rows.
        let prof = engine.profile_contract("counter").expect("profile");
        assert_eq!(prof.circuits.len(), 1);
        assert!(prof.circuits[0].k > 0);
        assert!(prof.circuits[0].rows > 0);

        // 9-language codegen works in-process.
        for lang in [
            "typescript",
            "rust",
            "python",
            "go",
            "kotlin",
            "swift",
            "csharp",
            "ruby",
            "dart",
        ] {
            let binding = engine.codegen_contract("counter", lang).expect(lang);
            assert!(!binding.source.is_empty(), "empty codegen for {lang}");
        }
    }

    fn registry() -> (simulator::PlaygroundEngine, String) {
        let fixture_dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../test-fixtures/contracts/registry");
        let cbor = std::fs::read(fixture_dir.join("contract.mpir")).expect("registry cbor");
        let zkir = std::fs::read(fixture_dir.join("zkir/incrementBy.zkir")).expect("registry zkir");
        let mut engine = simulator::PlaygroundEngine::new();
        engine
            .register_cbor(
                "registry",
                cbor,
                BTreeMap::from([("incrementBy".to_owned(), zkir)]),
            )
            .expect("register registry");
        let mut witnesses = BTreeMap::new();
        witnesses.insert("localCount".to_owned(), json!(987_654));
        let deployed = engine
            .deploy_contract("registry", "alice", &[], &json!(null), witnesses)
            .expect("deploy registry");
        (engine, deployed.address)
    }

    #[test]
    fn audit_places_the_registry_leak_and_honours_the_allowlist() {
        let (engine, _) = registry();
        let audit = engine
            .audit_contract("registry", Vec::new())
            .expect("audit");
        assert_eq!(audit.contract, "registry");
        assert_eq!(audit.circuits_analyzed, 1);
        assert_eq!(audit.witnesses_found, ["localCount"]);
        let leak = audit
            .findings
            .iter()
            .find(|f| f.finding.rule_id == "MP001")
            .expect("MP001");
        assert!(!leak.allowed);
        assert_eq!(leak.sink_text, "exported circuit return");
        let span = leak.finding.span.as_ref().expect("the leak's place");
        assert_eq!((span.start_line, span.start_col), (28, 19));

        let key = format!(
            "MP001::registry.{}::{}",
            leak.finding.circuit, leak.finding.source
        );
        let manifest = manifest::allow("[project]\nname = \"lab\"\n", &key).expect("allow");
        let allow = manifest::audit_allow(&manifest).expect("read allow");
        let allowed = engine.audit_contract("registry", allow).expect("audit");
        let [.., last] = allowed.findings.as_slice() else {
            panic!("no findings");
        };
        assert!(last.allowed);
        assert_eq!(last.finding, leak.finding);
        assert_eq!(allowed.findings.iter().filter(|f| f.allowed).count(), 1);

        let results = allowed.sarif["runs"][0]["results"]
            .as_array()
            .expect("SARIF results");
        assert_eq!(results.len(), allowed.findings.len());
        for (result, finding) in results.iter().zip(&allowed.findings) {
            assert_eq!(result["ruleId"], finding.finding.rule_id.as_str());
            assert_eq!(result.get("suppressions").is_some(), finding.allowed);
        }
    }

    #[test]
    fn coverage_places_each_circuit_and_writes_its_lines() {
        let (mut engine, address) = registry();
        let before = engine.coverage_report(&address).expect("coverage");
        let circuit = before
            .circuits
            .iter()
            .find(|c| c.circuit == "incrementBy")
            .expect("incrementBy");
        assert_eq!(circuit.calls, 0);
        assert_eq!(circuit.span.as_ref().map(|s| s.start_line), Some(25));
        assert_eq!(circuit.return_span.as_ref().map(|s| s.start_line), Some(28));
        assert!(before.lcov.contains("FN:25,incrementBy\n"));
        assert!(before.lcov.contains("DA:25,0\n"));

        let out = engine
            .call_circuit(
                &address,
                "incrementBy",
                "alice",
                &[json!(5)],
                None,
                None,
                false,
            )
            .expect("call");
        assert!(out.ok, "{:?}", out.error);
        let after = &out.coverage;
        let circuit = after
            .circuits
            .iter()
            .find(|c| c.circuit == "incrementBy")
            .expect("incrementBy");
        assert_eq!(circuit.calls, 1);
        assert_eq!(circuit.ledger_ops_hit, circuit.ledger_ops_total);
        assert!(after.lcov.contains("DA:28,1\n"));
        assert!(after.lcov.contains("FNH:1\n"));
    }

    #[test]
    fn rules_carry_their_titles() {
        let rules = simulator::audit_rules();
        assert_eq!(rules.len(), 5);
        assert_eq!(rules[0].id, "MP001");
        assert_eq!(rules[0].title, "Direct witness disclosure");
        assert_eq!(rules[0].severity, "high");
        assert_eq!(rules[4].severity, "low");
    }

    #[test]
    fn lifter_lifts_stock_index_js_in_memory() {
        let fixture_dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../test-fixtures/contracts/counter");
        let js = std::fs::read_to_string(fixture_dir.join("contract/index.js")).expect("index.js");
        let info = std::fs::read_to_string(fixture_dir.join("compiler/contract-info.json"))
            .expect("contract-info.json");
        let typed_ir =
            std::fs::read_to_string(fixture_dir.join(moonproof_compact_lift::TYPED_IR_FILE))
                .expect("typed-ir.sexp");
        let mut engine = simulator::PlaygroundEngine::new();
        let surface = engine
            .register_lifted(
                "counter_lifted",
                &js,
                &info,
                &typed_ir,
                None,
                BTreeMap::new(),
            )
            .expect("lift stock index.js");
        assert!(surface.circuits.iter().any(|c| c.name == "increment"));
    }
}
