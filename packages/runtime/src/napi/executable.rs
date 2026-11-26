//! `IrExecutable` napi class — the canonical IR-driven off-chain
//! contract executor exposed to JavaScript.
//!
//! Wraps [`moonproof_runtime::IrExecutable`] with a JS-supplied
//! [`super::witnesses::Witnesses`] dispatcher. Every codegen-emitted
//! `Contract<W>` class routes through this — `circuits.<name>(ctx)` is
//! a thin wrapper over [`IrExecutable::execute_circuit`].

use std::collections::HashMap;
use std::sync::Arc;

use moonproof_ledger::base_crypto::hash::HashOutput;
use moonproof_ledger::signatures::SigningKey;
use moonproof_ledger::base_crypto::time::Timestamp;
use moonproof_ledger::coin_structure::contract::ContractAddress;
use moonproof_ledger::ledger::structure::{INITIAL_PARAMETERS, LedgerParameters};
use moonproof_ledger::serialize::{tagged_deserialize, tagged_serialize};
use moonproof_runtime::executable::{
    CircuitCallContext, ConstructorContext as RtConstructorContext, ExecuteCircuitResult,
    InitializeResult,
};
use moonproof_runtime::types::{CoinPublicKey as RtCoinPublicKey, VerifierKey as RtVerifierKey};
use moonproof_runtime::zswap_local::CompactZswapLocalState;
use moonproof_runtime::IrExecutable as RtIrExecutable;
use napi::bindgen_prelude::*;
use napi_derive::napi;
use rand::rngs::OsRng;

use crate::napi::contract_state::LedgerSchemas;
use crate::napi::runtime_value::RuntimeValue;
use crate::napi::witnesses::{Witnesses, WitnessesAdapter};

// =====================================================================
// Context records (JS → Rust)
// =====================================================================

/// Fields needed to run a contract's constructor off-chain. The
/// caller supplies a coin public-key (theirs, the deploying wallet's)
/// and an initial private state. Signing key is optional — when not
/// provided, the executable uses a random key, which is fine for
/// off-chain compute (no on-chain authority is registered).
#[napi(object)]
pub struct NapiConstructorContext {
    pub initial_private_state: RuntimeValue,
    pub coin_public_key_bytes: Uint8Array,
    pub signing_key_bytes: Option<Uint8Array>,
    /// The block time the constructor sees, in seconds; the wall clock
    /// when absent.
    pub current_time_secs: Option<i64>,
}

/// Fields needed to run a circuit off-chain.
#[napi(object)]
pub struct NapiCircuitCallContext {
    pub contract_address_bytes: Uint8Array,
    pub private_state: RuntimeValue,
    pub coin_public_key_bytes: Uint8Array,
    pub current_time_secs: i64,
    /// Optional tagged-serialized `LedgerParameters`. When `None` the
    /// executable uses [`INITIAL_PARAMETERS`].
    pub ledger_parameters_bytes: Option<Uint8Array>,
}

// =====================================================================
// Result records (Rust → JS)
// =====================================================================

/// Result of running a contract's constructor off-chain.
#[napi(object)]
pub struct NapiInitializeResult {
    /// Tagged-serialized initial `ContractState`. Wrap with
    /// `ContractStateHandle.fromBytes` to read ledger fields.
    pub initial_contract_state_bytes: Uint8Array,
    pub initial_private_state: RuntimeValue,
}

/// Result of running a provable circuit off-chain.
#[napi(object)]
pub struct NapiExecuteCircuitResult {
    /// Tagged-serialized post-execution `ContractState`. Wrap with
    /// `ContractStateHandle.fromBytes`.
    pub next_contract_state_bytes: Uint8Array,
    pub next_private_state: RuntimeValue,
    pub result: RuntimeValue,
    /// Field-element representation of the circuit arguments.
    pub input_bytes: Uint8Array,
    /// Field-element representation of the circuit output.
    pub output_bytes: Uint8Array,
}

// =====================================================================
// IrExecutable napi class
// =====================================================================

#[napi]
pub struct IrExecutable {
    inner: Arc<RtIrExecutable<WitnessesAdapter>>,
}

#[napi]
impl IrExecutable {
    /// Build from a parsed `runtime-ir.cbor` byte slice plus a JS
    /// witnesses dispatcher.
    #[napi(factory)]
    pub fn from_cbor_slice(
        #[expect(
            clippy::needless_pass_by_value,
            reason = "napi passes exported arguments by value"
        )]
        cbor: Uint8Array,
        witnesses: &Witnesses,
    ) -> Result<Self> {
        let adapter = witnesses.as_runtime_adapter();
        let exec = RtIrExecutable::from_cbor_slice(cbor.as_ref(), adapter)
            .map_err(|e| Error::from_reason(format!("IrExecutable::from_cbor_slice: {e}")))?;
        Ok(Self {
            inner: Arc::new(exec),
        })
    }

    /// Build from a path on disk (Node-only convenience). Browser
    /// callers should use [`from_cbor_slice`] with a fetched buffer.
    #[napi(factory)]
    pub fn from_path(
        #[expect(
            clippy::needless_pass_by_value,
            reason = "napi passes exported arguments by value"
        )]
        path: String,
        witnesses: &Witnesses,
    ) -> Result<Self> {
        let adapter = witnesses.as_runtime_adapter();
        let exec = RtIrExecutable::from_path(&path, adapter)
            .map_err(|e| Error::from_reason(format!("IrExecutable::from_path: {e}")))?;
        Ok(Self {
            inner: Arc::new(exec),
        })
    }

    /// Attach per-circuit verifier keys. Required for the resulting
    /// deploy to pass `Transaction::well_formed` against a real
    /// ledger. Map keys are circuit names matching `circuits[].name` /
    /// `register-operations` in the IR.
    #[napi]
    pub fn set_verifier_keys(&mut self, keys: HashMap<String, Uint8Array>) -> Result<()> {
        let inner_mut = Arc::get_mut(&mut self.inner).ok_or_else(|| {
            Error::from_reason(
                "IrExecutable::set_verifier_keys: handle is shared; call before \
                 the executable is observed by other code"
                    .to_owned(),
            )
        })?;
        let rust_keys: HashMap<String, RtVerifierKey> = keys
            .into_iter()
            .map(|(k, v)| (k, RtVerifierKey(v.to_vec())))
            .collect();
        inner_mut.set_verifier_keys(rust_keys);
        Ok(())
    }

    /// Names of the IR's provable circuits (exported AND proof-bearing).
    #[napi]
    pub fn provable_circuit_ids(&self) -> Vec<String> {
        self.inner
            .provable_circuit_ids()
            .into_iter()
            .map(|c| c.as_str().to_owned())
            .collect()
    }

    /// All circuit names declared by the IR (provable + helpers).
    #[napi]
    pub fn circuit_names(&self) -> Vec<String> {
        self.inner
            .ir()
            .circuits
            .iter()
            .map(|c| c.name.clone())
            .collect()
    }

    /// All witness names declared by the IR.
    #[napi]
    pub fn witness_names(&self) -> Vec<String> {
        self.inner
            .ir()
            .witnesses
            .iter()
            .map(|w| w.name.clone())
            .collect()
    }

    /// All ledger field names declared by the IR (in declaration
    /// order — index N corresponds to field N).
    #[napi]
    pub fn ledger_field_names(&self) -> Vec<String> {
        self.inner
            .ir()
            .ledger
            .iter()
            .map(|f| f.name.clone())
            .collect()
    }

    /// Opaque handle to the parsed-once ledger schemas. Pass into
    /// `ContractStateHandle.fromBytesWithSchemas` to build a
    /// schema-aware state handle whose `read*Field` methods need no
    /// descriptor-JSON arg.
    #[napi]
    pub fn ledger_schemas(&self) -> LedgerSchemas {
        LedgerSchemas::from_arc(self.inner.ledger_schemas_arc())
    }

    /// Run the contract's constructor off-chain. `args` follow the
    /// IR's constructor argument signature: pass `null` for a no-arg
    /// constructor, an array for positional, or an object keyed by
    /// argument name for named.
    #[napi]
    pub async fn initialize(
        &self,
        ctx: NapiConstructorContext,
        args: RuntimeValue,
    ) -> Result<NapiInitializeResult> {
        let coin_pk = de_coin_pk(&ctx.coin_public_key_bytes)?;
        let signing_key = match &ctx.signing_key_bytes {
            Some(b) => de_signing_key(b)?,
            None => moonproof_ledger::signatures::sample_signing_key(OsRng),
        };
        let rt_ctx = RtConstructorContext {
            initial_private_state: ctx.initial_private_state.0,
            initial_zswap_local_state: CompactZswapLocalState::empty(coin_pk),
            coin_public_key: coin_pk,
            signing_key,
            time: constructor_time(ctx.current_time_secs)?,
        };
        let inner = Arc::clone(&self.inner);
        let res = inner
            .initialize(rt_ctx, args.0)
            .await
            .map_err(|e| Error::from_reason(format!("IrExecutable::initialize: {e}")))?;
        ser_initialize_result(res)
    }

    /// Run a provable circuit off-chain. `args` follow the circuit's
    /// argument signature.
    #[napi]
    pub async fn execute_circuit(
        &self,
        circuit_name: String,
        ctx: NapiCircuitCallContext,
        contract_state_bytes: Uint8Array,
        args: RuntimeValue,
    ) -> Result<NapiExecuteCircuitResult> {
        let contract_address = de_address(&ctx.contract_address_bytes)?;
        let coin_pk = de_coin_pk(&ctx.coin_public_key_bytes)?;
        let contract_state = de_contract_state(&contract_state_bytes)?;
        let ledger_parameters = match &ctx.ledger_parameters_bytes {
            Some(b) => tagged_deserialize::<LedgerParameters>(&mut b.as_ref()).map_err(|e| {
                Error::from_reason(format!(
                    "IrExecutable::execute_circuit: parse ledger_parameters_bytes: {e}"
                ))
            })?,
            None => INITIAL_PARAMETERS.clone(),
        };
        let rt_ctx = CircuitCallContext {
            contract_address,
            contract_state,
            private_state: ctx.private_state.0,
            ledger_parameters,
            coin_public_key: coin_pk,
            tblock: Timestamp::from_secs(u64::try_from(ctx.current_time_secs).unwrap_or(0)),
        };
        let inner = Arc::clone(&self.inner);
        let res = inner
            .execute_circuit(&circuit_name, rt_ctx, args.0)
            .await
            .map_err(|e| Error::from_reason(format!("IrExecutable::execute_circuit: {e}")))?;
        ser_execute_circuit_result(res)
    }
}

// =====================================================================
// Helpers
// =====================================================================

fn de_address(bytes: &[u8]) -> Result<ContractAddress> {
    if bytes.len() == 32 {
        let mut arr = [0u8; 32];
        arr.copy_from_slice(bytes);
        return Ok(ContractAddress(HashOutput(arr)));
    }
    tagged_deserialize(&mut std::io::Cursor::new(bytes))
        .map_err(|e| Error::from_reason(format!("ContractAddress deserialize: {e}")))
}

fn de_coin_pk(bytes: &[u8]) -> Result<RtCoinPublicKey> {
    if bytes.len() != 32 {
        return Err(Error::from_reason(format!(
            "CoinPublicKey: expected 32 bytes, got {}",
            bytes.len()
        )));
    }
    let mut arr = [0u8; 32];
    arr.copy_from_slice(bytes);
    Ok(RtCoinPublicKey(arr))
}

fn de_signing_key(bytes: &[u8]) -> Result<SigningKey> {
    tagged_deserialize(&mut std::io::Cursor::new(bytes))
        .map_err(|e| Error::from_reason(format!("SigningKey deserialize: {e}")))
}

fn de_contract_state(
    bytes: &[u8],
) -> Result<moonproof_ledger::onchain_runtime::state::ContractState<moonproof_ledger::storage::db::InMemoryDB>> {
    tagged_deserialize(&mut std::io::Cursor::new(bytes))
        .map_err(|e| Error::from_reason(format!("ContractState deserialize: {e}")))
}

fn ser_state(
    state: &moonproof_ledger::onchain_runtime::state::ContractState<moonproof_ledger::storage::db::InMemoryDB>,
) -> Result<Uint8Array> {
    let mut out = Vec::new();
    tagged_serialize(state, &mut out)
        .map_err(|e| Error::from_reason(format!("ContractState serialize: {e}")))?;
    Ok(Uint8Array::from(out))
}

fn ser_aligned_value(av: &moonproof_ledger::base_crypto::fab::AlignedValue) -> Result<Uint8Array> {
    let mut out = Vec::new();
    tagged_serialize(av, &mut out)
        .map_err(|e| Error::from_reason(format!("AlignedValue serialize: {e}")))?;
    Ok(Uint8Array::from(out))
}

fn ser_initialize_result(res: InitializeResult) -> Result<NapiInitializeResult> {
    Ok(NapiInitializeResult {
        initial_contract_state_bytes: ser_state(&res.initial_contract_state)?,
        initial_private_state: RuntimeValue(res.initial_private_state),
    })
}

fn ser_execute_circuit_result(res: ExecuteCircuitResult) -> Result<NapiExecuteCircuitResult> {
    Ok(NapiExecuteCircuitResult {
        next_contract_state_bytes: ser_state(&res.next_contract_state)?,
        next_private_state: RuntimeValue(res.next_private_state),
        result: RuntimeValue(res.result),
        input_bytes: ser_aligned_value(&res.input)?,
        output_bytes: ser_aligned_value(&res.output)?,
    })
}

// Silence the "imported but unused if no async-runtime feature" warning
// without changing `RuntimeValue` semantics.
#[allow(dead_code)]
fn _phantom_runtime_value(_v: RuntimeValue) {}

/// A constructor's block time from seconds since the epoch.
fn constructor_time(secs: Option<i64>) -> Result<Option<Timestamp>> {
    secs.map(|secs| {
        u64::try_from(secs)
            .map(Timestamp::from_secs)
            .map_err(|_| Error::from_reason(format!("currentTimeSecs must not be negative (got {secs})")))
    })
    .transpose()
}
