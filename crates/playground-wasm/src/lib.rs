//! `moonproof-playground-wasm` — full Midnight/Compact developer toolchain in
//! browser WebAssembly.
//!
//! Exposes two stateful classes to browser Web Workers:
//! - [`Playground`]: in-browser Midnight simulator, static (`MP001`–`MP005`) +
//!   dynamic privacy auditor, real Halo2 ZKIR `k`/rows profiler, stock
//!   `compactc` `index.js` lifter, 9-language SDK codegen, coverage + `-vvv`
//!   execution tracer, snapshots/time-travel, and BIP-39 dev wallet accounts.
//! - [`LanguageServer`]: LSP JSON-RPC 2.0 server for Compact contracts.

#![forbid(unsafe_code)]

pub mod accounts;
pub mod codegen_bridge;
pub mod introspect;
pub mod lsp;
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

    #[wasm_bindgen]
    pub fn audit(&self, name: &str) -> Result<String, JsValue> {
        self.engine
            .audit_contract(name)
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

/// Browser-exposed Compact LSP JSON-RPC server.
#[cfg(target_arch = "wasm32")]
#[wasm_bindgen]
pub struct LanguageServer {
    inner: lsp::CompactLanguageServer,
}

#[cfg(target_arch = "wasm32")]
#[wasm_bindgen]
impl LanguageServer {
    #[wasm_bindgen(constructor)]
    pub fn new() -> Self {
        install_panic_hook();
        Self {
            inner: lsp::CompactLanguageServer::new(),
        }
    }

    #[wasm_bindgen]
    pub fn handle(&mut self, message: &str) -> Vec<String> {
        self.inner.handle(message)
    }

    #[wasm_bindgen]
    pub fn idle(&mut self) -> Vec<String> {
        self.inner.idle()
    }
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
        let audit = engine.audit_contract("counter").expect("audit");
        assert_eq!(audit.report.contract, "counter");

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

    #[test]
    fn lsp_handles_compact_diagnostics_hover_and_codelens() {
        let mut server = lsp::CompactLanguageServer::new();
        let init = server.handle(r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#);
        assert_eq!(init.len(), 1);

        let src = "pragma language_version >= 0.21;\nexport ledger round: Counter;\nexport circuit increment(): [] {\n  round.increment(1);\n}\n";
        let open = serde_json::json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didOpen",
            "params": { "textDocument": { "uri": "file:///workspace/counter.compact", "languageId": "compact", "version": 1, "text": src } }
        })
        .to_string();
        let diags = server.handle(&open);
        assert_eq!(diags.len(), 1);

        let lenses = server.handle(
            &serde_json::json!({
                "jsonrpc": "2.0",
                "id": 2,
                "method": "textDocument/codeLens",
                "params": { "textDocument": { "uri": "file:///workspace/counter.compact" } }
            })
            .to_string(),
        );
        assert!(lenses[0].contains("Call increment"));
    }

    #[test]
    fn lsp_reads_code_lens_setting_and_refreshes_lenses_on_change() {
        let mut server = lsp::CompactLanguageServer::new();
        server.handle(
            r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"initializationOptions":{"compact":{"codeLens":{"run":false}}}}}"#,
        );
        let src = "export circuit increment(): [] {\n}\n";
        server.handle(
            &serde_json::json!({
                "jsonrpc": "2.0",
                "method": "textDocument/didOpen",
                "params": { "textDocument": { "uri": "file:///workspace/counter.compact", "languageId": "compact", "version": 1, "text": src } }
            })
            .to_string(),
        );
        let lens_request = serde_json::json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "textDocument/codeLens",
            "params": { "textDocument": { "uri": "file:///workspace/counter.compact" } }
        })
        .to_string();
        assert!(!server.handle(&lens_request)[0].contains("Call increment"));

        let refresh = server.handle(
            r#"{"jsonrpc":"2.0","method":"workspace/didChangeConfiguration","params":{"settings":{"compact":{"codeLens":{"run":true}}}}}"#,
        );
        assert_eq!(refresh.len(), 1);
        assert!(refresh[0].contains("workspace/codeLens/refresh"));
        assert_eq!(
            server.handle(r#"{"jsonrpc":"2.0","id":1,"result":null}"#),
            Vec::<String>::new()
        );
        assert!(server.handle(&lens_request)[0].contains("Call increment"));
    }
}
