//! `IrExecutable` wasm-bindgen class — mirrors the napi shape exactly.
//! See `crate::napi::executable` for the full method list.

use std::collections::HashMap;
use std::sync::Arc;

use js_sys::{BigInt as JsBigInt, Object, Reflect, Uint8Array};
use moonproof_ledger::base_crypto::hash::HashOutput;
use moonproof_ledger::base_crypto::time::Timestamp;
use moonproof_ledger::coin_structure::contract::ContractAddress;
use moonproof_ledger::ledger::structure::{INITIAL_PARAMETERS, LedgerParameters};
use moonproof_ledger::serialize::{tagged_deserialize, tagged_serialize};
use moonproof_ledger::signatures::SigningKey;
use moonproof_runtime::IrExecutable as RtIrExecutable;
use moonproof_runtime::executable::{
    CircuitCallContext, ConstructorContext as RtConstructorContext, ExecuteCircuitResult,
    InitializeResult,
};
use moonproof_runtime::types::{CoinPublicKey as RtCoinPublicKey, VerifierKey as RtVerifierKey};
use moonproof_runtime::zswap_local::CompactZswapLocalState;
use rand::rngs::OsRng;
use wasm_bindgen::prelude::*;

use crate::wasm::runtime_value;
use crate::wasm::witnesses::{Witnesses, WitnessesAdapter};

#[wasm_bindgen]
pub struct IrExecutable {
    inner: Arc<RtIrExecutable<WitnessesAdapter>>,
}

#[wasm_bindgen]
impl IrExecutable {
    /// Build from a parsed `runtime-ir.cbor` byte slice + a JS
    /// witnesses dispatcher.
    #[wasm_bindgen(js_name = "fromCborSlice")]
    pub fn from_cbor_slice(cbor: &[u8], witnesses: &Witnesses) -> Result<IrExecutable, JsValue> {
        let adapter = witnesses.as_runtime_adapter();
        let exec = RtIrExecutable::from_cbor_slice(cbor, adapter)
            .map_err(|e| JsValue::from_str(&format!("IrExecutable.fromCborSlice: {e}")))?;
        Ok(Self {
            inner: Arc::new(exec),
        })
    }

    /// Attach per-circuit verifier keys.
    #[wasm_bindgen(js_name = "setVerifierKeys")]
    pub fn set_verifier_keys(&mut self, keys: JsValue) -> Result<(), JsValue> {
        let parsed: HashMap<String, Vec<u8>> = serde_wasm_bindgen::from_value(keys)
            .map_err(|e| JsValue::from_str(&format!("setVerifierKeys keys parse: {e}")))?;
        let inner_mut = Arc::get_mut(&mut self.inner).ok_or_else(|| {
            JsValue::from_str(
                "IrExecutable.setVerifierKeys: handle is shared; \
                 call before the executable is observed",
            )
        })?;
        let rust_keys: HashMap<String, RtVerifierKey> = parsed
            .into_iter()
            .map(|(k, v)| (k, RtVerifierKey(v)))
            .collect();
        inner_mut.set_verifier_keys(rust_keys);
        Ok(())
    }

    #[wasm_bindgen(js_name = "provableCircuitIds")]
    pub fn provable_circuit_ids(&self) -> Vec<JsValue> {
        self.inner
            .provable_circuit_ids()
            .into_iter()
            .map(|c| JsValue::from_str(c.as_str()))
            .collect()
    }

    #[wasm_bindgen(js_name = "circuitNames")]
    pub fn circuit_names(&self) -> Vec<JsValue> {
        self.inner
            .ir()
            .circuits
            .iter()
            .map(|c| JsValue::from_str(&c.name))
            .collect()
    }

    #[wasm_bindgen(js_name = "witnessNames")]
    pub fn witness_names(&self) -> Vec<JsValue> {
        self.inner
            .ir()
            .witnesses
            .iter()
            .map(|w| JsValue::from_str(&w.name))
            .collect()
    }

    #[wasm_bindgen(js_name = "ledgerFieldNames")]
    pub fn ledger_field_names(&self) -> Vec<JsValue> {
        self.inner
            .ir()
            .ledger
            .iter()
            .map(|f| JsValue::from_str(&f.name))
            .collect()
    }

    /// Opaque handle to the parsed-once ledger schemas. Pass into
    /// `ContractStateHandle.fromBytesWithSchemas` to build a
    /// schema-aware state handle.
    #[wasm_bindgen(js_name = "ledgerSchemas")]
    pub fn ledger_schemas(&self) -> crate::wasm::contract_state::LedgerSchemas {
        crate::wasm::contract_state::LedgerSchemas::from_arc(self.inner.ledger_schemas_arc())
    }

    /// Run the constructor off-chain. Returns a `Promise` that
    /// resolves to `{ initialContractStateBytes, initialPrivateState }`.
    #[wasm_bindgen]
    pub async fn initialize(&self, ctx: JsValue, args: JsValue) -> Result<JsValue, JsValue> {
        let coin_pk_bytes = read_uint8(&ctx, "coinPublicKeyBytes")?;
        let coin_pk = de_coin_pk(&coin_pk_bytes)?;
        let signing_key = match read_optional_uint8(&ctx, "signingKeyBytes")? {
            Some(b) => de_signing_key(&b)?,
            None => moonproof_ledger::signatures::sample_signing_key(OsRng),
        };
        let initial_private_state =
            runtime_value::from_js(read_field(&ctx, "initialPrivateState")?)?;
        let time = match read_field(&ctx, "currentTimeSecs")? {
            v if v.is_undefined() || v.is_null() => None,
            _ => {
                let secs = read_i64(&ctx, "currentTimeSecs")?;
                Some(Timestamp::from_secs(u64::try_from(secs).map_err(|_| {
                    JsValue::from_str(&format!(
                        "currentTimeSecs must not be negative (got {secs})"
                    ))
                })?))
            }
        };
        let rt_ctx = RtConstructorContext {
            initial_private_state,
            initial_zswap_local_state: CompactZswapLocalState::empty(coin_pk),
            coin_public_key: coin_pk,
            signing_key,
            time,
        };
        let inner = Arc::clone(&self.inner);
        let args_rv = runtime_value::from_js(args)?;
        let res = inner
            .initialize(rt_ctx, args_rv)
            .await
            .map_err(|e| JsValue::from_str(&format!("IrExecutable.initialize: {e}")))?;
        ser_initialize_result(&res)
    }

    /// Run a provable circuit off-chain. Returns a `Promise` that
    /// resolves to `{ nextContractStateBytes, nextPrivateState,
    /// result, inputBytes, outputBytes }`.
    #[wasm_bindgen(js_name = "executeCircuit")]
    pub async fn execute_circuit(
        &self,
        circuit_name: String,
        ctx: JsValue,
        contract_state_bytes: Vec<u8>,
        args: JsValue,
    ) -> Result<JsValue, JsValue> {
        let contract_address_bytes = read_uint8(&ctx, "contractAddressBytes")?;
        let contract_address = de_address(&contract_address_bytes)?;
        let coin_pk_bytes = read_uint8(&ctx, "coinPublicKeyBytes")?;
        let coin_pk = de_coin_pk(&coin_pk_bytes)?;
        let private_state = runtime_value::from_js(read_field(&ctx, "privateState")?)?;
        let current_time_secs = read_i64(&ctx, "currentTimeSecs")?;
        let ledger_parameters = match read_optional_uint8(&ctx, "ledgerParametersBytes")? {
            Some(b) => tagged_deserialize::<LedgerParameters>(&mut b.as_slice())
                .map_err(|e| JsValue::from_str(&format!("ledgerParameters parse: {e}")))?,
            None => INITIAL_PARAMETERS.clone(),
        };
        let contract_state = de_contract_state(&contract_state_bytes)?;
        let rt_ctx = CircuitCallContext {
            contract_address,
            contract_state,
            private_state,
            ledger_parameters,
            coin_public_key: coin_pk,
            tblock: Timestamp::from_secs(u64::try_from(current_time_secs).unwrap_or(0)),
        };
        let inner = Arc::clone(&self.inner);
        let args_rv = runtime_value::from_js(args)?;
        let res = inner
            .execute_circuit(&circuit_name, rt_ctx, args_rv)
            .await
            .map_err(|e| JsValue::from_str(&format!("IrExecutable.executeCircuit: {e}")))?;
        ser_execute_circuit_result(&res)
    }
}

// =====================================================================
// Helpers
// =====================================================================

fn read_field(obj: &JsValue, key: &str) -> Result<JsValue, JsValue> {
    Reflect::get(obj, &JsValue::from_str(key))
        .map_err(|e| JsValue::from_str(&format!("ctx.{key}: {e:?}")))
}

fn read_uint8(obj: &JsValue, key: &str) -> Result<Vec<u8>, JsValue> {
    let v = read_field(obj, key)?;
    if v.is_undefined() || v.is_null() {
        return Err(JsValue::from_str(&format!("ctx.{key} required")));
    }
    let arr = Uint8Array::new(&v);
    Ok(arr.to_vec())
}

fn read_optional_uint8(obj: &JsValue, key: &str) -> Result<Option<Vec<u8>>, JsValue> {
    let v = read_field(obj, key)?;
    if v.is_undefined() || v.is_null() {
        return Ok(None);
    }
    let arr = Uint8Array::new(&v);
    Ok(Some(arr.to_vec()))
}

fn read_i64(obj: &JsValue, key: &str) -> Result<i64, JsValue> {
    let v = read_field(obj, key)?;
    if v.is_undefined() || v.is_null() {
        return Ok(0);
    }
    if let Some(n) = v.as_f64() {
        return super::number_to_i64(n, &format!("ctx.{key}"));
    }
    if let Ok(b) = v.clone().dyn_into::<JsBigInt>() {
        let s = b.to_string(10).map_err(JsValue::from)?;
        let s = String::from(s);
        return s
            .parse::<i64>()
            .map_err(|e| JsValue::from_str(&format!("ctx.{key}: {e}")));
    }
    Err(JsValue::from_str(&format!(
        "ctx.{key}: expected number or bigint"
    )))
}

fn de_address(bytes: &[u8]) -> Result<ContractAddress, JsValue> {
    if bytes.len() == 32 {
        let mut arr = [0u8; 32];
        arr.copy_from_slice(bytes);
        return Ok(ContractAddress(HashOutput(arr)));
    }
    tagged_deserialize(&mut std::io::Cursor::new(bytes))
        .map_err(|e| JsValue::from_str(&format!("ContractAddress deserialize: {e}")))
}

fn de_coin_pk(bytes: &[u8]) -> Result<RtCoinPublicKey, JsValue> {
    if bytes.len() != 32 {
        return Err(JsValue::from_str(&format!(
            "CoinPublicKey: expected 32 bytes, got {}",
            bytes.len()
        )));
    }
    let mut arr = [0u8; 32];
    arr.copy_from_slice(bytes);
    Ok(RtCoinPublicKey(arr))
}

fn de_signing_key(bytes: &[u8]) -> Result<SigningKey, JsValue> {
    tagged_deserialize(&mut std::io::Cursor::new(bytes))
        .map_err(|e| JsValue::from_str(&format!("SigningKey deserialize: {e}")))
}

fn de_contract_state(
    bytes: &[u8],
) -> Result<
    moonproof_ledger::onchain_runtime::state::ContractState<
        moonproof_ledger::storage::db::InMemoryDB,
    >,
    JsValue,
> {
    tagged_deserialize(&mut std::io::Cursor::new(bytes))
        .map_err(|e| JsValue::from_str(&format!("ContractState deserialize: {e}")))
}

fn ser_state(
    state: &moonproof_ledger::onchain_runtime::state::ContractState<
        moonproof_ledger::storage::db::InMemoryDB,
    >,
) -> Result<Uint8Array, JsValue> {
    let mut out = Vec::new();
    tagged_serialize(state, &mut out)
        .map_err(|e| JsValue::from_str(&format!("ContractState serialize: {e}")))?;
    Ok(Uint8Array::from(out.as_slice()))
}

fn ser_aligned(
    av: &moonproof_ledger::base_crypto::fab::AlignedValue,
) -> Result<Uint8Array, JsValue> {
    let mut out = Vec::new();
    tagged_serialize(av, &mut out)
        .map_err(|e| JsValue::from_str(&format!("AlignedValue serialize: {e}")))?;
    Ok(Uint8Array::from(out.as_slice()))
}

fn ser_initialize_result(res: &InitializeResult) -> Result<JsValue, JsValue> {
    let obj = Object::new();
    Reflect::set(
        &obj,
        &JsValue::from_str("initialContractStateBytes"),
        &ser_state(&res.initial_contract_state)?.into(),
    )?;
    Reflect::set(
        &obj,
        &JsValue::from_str("initialPrivateState"),
        &runtime_value::to_js(&res.initial_private_state)?,
    )?;
    Ok(obj.into())
}

fn ser_execute_circuit_result(res: &ExecuteCircuitResult) -> Result<JsValue, JsValue> {
    let obj = Object::new();
    Reflect::set(
        &obj,
        &JsValue::from_str("nextContractStateBytes"),
        &ser_state(&res.next_contract_state)?.into(),
    )?;
    Reflect::set(
        &obj,
        &JsValue::from_str("nextPrivateState"),
        &runtime_value::to_js(&res.next_private_state)?,
    )?;
    Reflect::set(
        &obj,
        &JsValue::from_str("result"),
        &runtime_value::to_js(&res.result)?,
    )?;
    Reflect::set(
        &obj,
        &JsValue::from_str("inputBytes"),
        &ser_aligned(&res.input)?.into(),
    )?;
    Reflect::set(
        &obj,
        &JsValue::from_str("outputBytes"),
        &ser_aligned(&res.output)?.into(),
    )?;
    Ok(obj.into())
}
