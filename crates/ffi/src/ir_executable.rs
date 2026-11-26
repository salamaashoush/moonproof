//! `IrExecutable` Object — the canonical IR-driven off-chain contract
//! executor exposed to `UniFFI` hosts.
//!
//! Wraps [`moonproof_runtime::IrExecutable`] with a host-supplied
//! [`crate::witnesses::Witnesses`] dispatcher. Every codegen-emitted
//! `Contract` class routes through this — `circuits.<name>(ctx)` is a
//! thin wrapper over [`IrExecutable::execute_circuit`].

use std::collections::HashMap;
use std::sync::Arc;

use moonproof_ledger::base_crypto::hash::HashOutput;
use moonproof_ledger::base_crypto::time::Timestamp;
use moonproof_ledger::coin_structure::contract::ContractAddress;
use moonproof_ledger::ledger::structure::{LedgerParameters, INITIAL_PARAMETERS};
use moonproof_ledger::serialize::{tagged_deserialize, tagged_serialize};
use moonproof_ledger::signatures::SigningKey;
use moonproof_runtime::executable::{
    CircuitCallContext, ConstructorContext as RtConstructorContext, ExecuteCircuitResult,
    InitializeResult,
};
use moonproof_runtime::types::{CoinPublicKey as RtCoinPublicKey, VerifierKey as RtVerifierKey};
use moonproof_runtime::zswap_local::CompactZswapLocalState;
use moonproof_runtime::IrExecutable as RtIrExecutable;
use rand::rngs::OsRng;

use crate::contract_state::LedgerSchemasHandle;
use crate::error::RuntimeError;
use crate::runtime_value::RuntimeValue;
use crate::witnesses::{Witnesses, WitnessesAdapter};

// =====================================================================
// Context records (host → Rust)
// =====================================================================

/// Fields needed to run a contract's constructor off-chain. Signing
/// key is optional — when not provided, the executable uses a random
/// key.
#[derive(Clone, uniffi::Record)]
pub struct ConstructorContextRecord {
    pub initial_private_state: RuntimeValue,
    pub coin_public_key_bytes: Vec<u8>,
    pub signing_key_bytes: Option<Vec<u8>>,
}

/// Fields needed to run a circuit off-chain.
#[derive(Clone, uniffi::Record)]
pub struct CircuitCallContextRecord {
    pub contract_address_bytes: Vec<u8>,
    pub private_state: RuntimeValue,
    pub coin_public_key_bytes: Vec<u8>,
    pub current_time_secs: i64,
    /// Optional tagged-serialized `LedgerParameters`. `None` selects
    /// `INITIAL_PARAMETERS`.
    pub ledger_parameters_bytes: Option<Vec<u8>>,
}

// =====================================================================
// Result records (Rust → host)
// =====================================================================

#[derive(Clone, uniffi::Record)]
pub struct InitializeResultRecord {
    pub initial_contract_state_bytes: Vec<u8>,
    pub initial_private_state: RuntimeValue,
}

#[derive(Clone, uniffi::Record)]
pub struct ExecuteCircuitResultRecord {
    pub next_contract_state_bytes: Vec<u8>,
    pub next_private_state: RuntimeValue,
    pub result: RuntimeValue,
    pub input_bytes: Vec<u8>,
    pub output_bytes: Vec<u8>,
}

// =====================================================================
// IrExecutable Object
// =====================================================================

#[derive(uniffi::Object)]
pub struct IrExecutable {
    inner: Arc<RtIrExecutable<WitnessesAdapter>>,
}

#[uniffi::export(async_runtime = "tokio")]
impl IrExecutable {
    /// Build from a parsed `runtime-ir.cbor` byte slice + a host
    /// witnesses dispatcher.
    #[uniffi::constructor]
    pub fn from_cbor_slice(
        #[expect(
            clippy::needless_pass_by_value,
            reason = "UniFFI passes exported arguments by value"
        )]
        cbor: Vec<u8>,
        witnesses: Arc<dyn Witnesses>,
    ) -> Result<Arc<Self>, RuntimeError> {
        let adapter = Arc::new(WitnessesAdapter::new(witnesses));
        let exec = RtIrExecutable::from_cbor_slice(cbor.as_slice(), adapter)?;
        Ok(Arc::new(Self {
            inner: Arc::new(exec),
        }))
    }

    /// Build from a path on disk. (Available everywhere `UniFFI` runs;
    /// browser hosts route through the `from_cbor_slice` ctor over a
    /// fetched buffer.)
    #[uniffi::constructor]
    pub fn from_path(
        #[expect(
            clippy::needless_pass_by_value,
            reason = "UniFFI passes exported arguments by value"
        )]
        path: String,
        witnesses: Arc<dyn Witnesses>,
    ) -> Result<Arc<Self>, RuntimeError> {
        let adapter = Arc::new(WitnessesAdapter::new(witnesses));
        let exec = RtIrExecutable::from_path(&path, adapter)?;
        Ok(Arc::new(Self {
            inner: Arc::new(exec),
        }))
    }

    /// Names of the IR's provable circuits (exported AND proof-bearing).
    pub fn provable_circuit_ids(&self) -> Vec<String> {
        self.inner
            .provable_circuit_ids()
            .into_iter()
            .map(|c| c.as_str().to_owned())
            .collect()
    }

    /// All circuit names declared by the IR.
    pub fn circuit_names(&self) -> Vec<String> {
        self.inner
            .ir()
            .circuits
            .iter()
            .map(|c| c.name.clone())
            .collect()
    }

    /// All witness names declared by the IR.
    pub fn witness_names(&self) -> Vec<String> {
        self.inner
            .ir()
            .witnesses
            .iter()
            .map(|w| w.name.clone())
            .collect()
    }

    /// All ledger field names declared by the IR.
    pub fn ledger_field_names(&self) -> Vec<String> {
        self.inner
            .ir()
            .ledger
            .iter()
            .map(|f| f.name.clone())
            .collect()
    }

    /// Opaque handle to the parsed-once ledger schemas. Pass into
    /// `ContractStateHandle::from_bytes_with_schemas` to build a
    /// schema-aware state handle whose `read_*_field` methods need
    /// no descriptor-JSON arg.
    pub fn ledger_schemas(&self) -> Arc<LedgerSchemasHandle> {
        LedgerSchemasHandle::from_arc(self.inner.ledger_schemas_arc())
    }

    /// Run the contract's constructor off-chain.
    pub async fn initialize(
        &self,
        ctx: ConstructorContextRecord,
        args: RuntimeValue,
    ) -> Result<InitializeResultRecord, RuntimeError> {
        let coin_pk = de_coin_pk(&ctx.coin_public_key_bytes)?;
        let signing_key = match &ctx.signing_key_bytes {
            Some(b) => de_signing_key(b)?,
            None => moonproof_ledger::signatures::sample_signing_key(OsRng),
        };
        let initial_private_state = crate::runtime_value::into_ir_value(ctx.initial_private_state)
            .map_err(|e| RuntimeError::runtime(format!("initialize.initial_private_state: {e}")))?;
        let args_value = crate::runtime_value::into_ir_value(args)
            .map_err(|e| RuntimeError::runtime(format!("initialize.args: {e}")))?;
        let rt_ctx = RtConstructorContext {
            initial_private_state,
            initial_zswap_local_state: CompactZswapLocalState::empty(coin_pk),
            coin_public_key: coin_pk,
            signing_key,
            time: None,
        };
        let inner = Arc::clone(&self.inner);
        let res = inner.initialize(rt_ctx, args_value).await?;
        ser_initialize_result(res)
    }

    /// Run a provable circuit off-chain.
    pub async fn execute_circuit(
        &self,
        circuit_name: String,
        ctx: CircuitCallContextRecord,
        contract_state_bytes: Vec<u8>,
        args: RuntimeValue,
    ) -> Result<ExecuteCircuitResultRecord, RuntimeError> {
        let contract_address = de_address(&ctx.contract_address_bytes)?;
        let coin_pk = de_coin_pk(&ctx.coin_public_key_bytes)?;
        let contract_state = de_contract_state(&contract_state_bytes)?;
        let ledger_parameters = match &ctx.ledger_parameters_bytes {
            Some(b) => tagged_deserialize::<LedgerParameters>(&mut b.as_slice()).map_err(|e| {
                RuntimeError::runtime(format!(
                    "IrExecutable.execute_circuit: parse ledger_parameters_bytes: {e}"
                ))
            })?,
            None => INITIAL_PARAMETERS.clone(),
        };
        let private_state = crate::runtime_value::into_ir_value(ctx.private_state)
            .map_err(|e| RuntimeError::runtime(format!("execute_circuit.private_state: {e}")))?;
        let args_value = crate::runtime_value::into_ir_value(args)
            .map_err(|e| RuntimeError::runtime(format!("execute_circuit.args: {e}")))?;
        let rt_ctx = CircuitCallContext {
            contract_address,
            contract_state,
            private_state,
            ledger_parameters,
            coin_public_key: coin_pk,
            tblock: Timestamp::from_secs(u64::try_from(ctx.current_time_secs).unwrap_or(0)),
        };
        let inner = Arc::clone(&self.inner);
        let res = inner
            .execute_circuit(&circuit_name, rt_ctx, args_value)
            .await?;
        ser_execute_circuit_result(res)
    }

    /// Synchronous [`Self::initialize`]. For hosts whose bindgen has
    /// no async support yet (Ruby) — blocks the calling thread on the
    /// same execution path.
    pub fn initialize_blocking(
        &self,
        ctx: ConstructorContextRecord,
        args: RuntimeValue,
    ) -> Result<InitializeResultRecord, RuntimeError> {
        blocking_runtime().block_on(self.initialize(ctx, args))
    }

    /// Synchronous [`Self::execute_circuit`]. For hosts whose bindgen
    /// has no async support yet (Ruby).
    pub fn execute_circuit_blocking(
        &self,
        circuit_name: String,
        ctx: CircuitCallContextRecord,
        contract_state_bytes: Vec<u8>,
        args: RuntimeValue,
    ) -> Result<ExecuteCircuitResultRecord, RuntimeError> {
        blocking_runtime().block_on(self.execute_circuit(
            circuit_name,
            ctx,
            contract_state_bytes,
            args,
        ))
    }
}

fn blocking_runtime() -> &'static tokio::runtime::Runtime {
    use std::sync::OnceLock;
    static RT: OnceLock<tokio::runtime::Runtime> = OnceLock::new();
    RT.get_or_init(|| {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("blocking runtime")
    })
}

/// Attach per-circuit verifier keys before exposing the executable to
/// other code. `UniFFI` Objects are Arc-shared and don't admit mutable
/// methods; this is a free fn that consumes a fresh Arc and returns a
/// new one with the keys attached.
#[uniffi::export]
#[expect(
    clippy::implicit_hasher,
    reason = "UniFFI cannot export a function generic over the hasher"
)]
pub fn ir_executable_with_verifier_keys(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    executable: Arc<IrExecutable>,
    keys: HashMap<String, Vec<u8>>,
) -> Result<Arc<IrExecutable>, RuntimeError> {
    let mut exec = (*executable.inner).clone();
    let rust_keys: HashMap<String, RtVerifierKey> = keys
        .into_iter()
        .map(|(k, v)| (k, RtVerifierKey(v)))
        .collect();
    exec.set_verifier_keys(rust_keys);
    Ok(Arc::new(IrExecutable {
        inner: Arc::new(exec),
    }))
}

// =====================================================================
// Helpers
// =====================================================================

fn de_address(bytes: &[u8]) -> Result<ContractAddress, RuntimeError> {
    if bytes.len() == 32 {
        let mut arr = [0u8; 32];
        arr.copy_from_slice(bytes);
        return Ok(ContractAddress(HashOutput(arr)));
    }
    tagged_deserialize(&mut std::io::Cursor::new(bytes))
        .map_err(|e| RuntimeError::runtime(format!("ContractAddress deserialize: {e}")))
}

fn de_coin_pk(bytes: &[u8]) -> Result<RtCoinPublicKey, RuntimeError> {
    if bytes.len() != 32 {
        return Err(RuntimeError::runtime(format!(
            "CoinPublicKey: expected 32 bytes, got {}",
            bytes.len()
        )));
    }
    let mut arr = [0u8; 32];
    arr.copy_from_slice(bytes);
    Ok(RtCoinPublicKey(arr))
}

fn de_signing_key(bytes: &[u8]) -> Result<SigningKey, RuntimeError> {
    tagged_deserialize(&mut std::io::Cursor::new(bytes))
        .map_err(|e| RuntimeError::runtime(format!("SigningKey deserialize: {e}")))
}

fn de_contract_state(
    bytes: &[u8],
) -> Result<
    moonproof_ledger::onchain_runtime::state::ContractState<
        moonproof_ledger::storage::db::InMemoryDB,
    >,
    RuntimeError,
> {
    tagged_deserialize(&mut std::io::Cursor::new(bytes))
        .map_err(|e| RuntimeError::runtime(format!("ContractState deserialize: {e}")))
}

fn ser_state(
    state: &moonproof_ledger::onchain_runtime::state::ContractState<
        moonproof_ledger::storage::db::InMemoryDB,
    >,
) -> Result<Vec<u8>, RuntimeError> {
    let mut out = Vec::new();
    tagged_serialize(state, &mut out)
        .map_err(|e| RuntimeError::runtime(format!("ContractState serialize: {e}")))?;
    Ok(out)
}

fn ser_aligned_value(
    av: &moonproof_ledger::base_crypto::fab::AlignedValue,
) -> Result<Vec<u8>, RuntimeError> {
    let mut out = Vec::new();
    tagged_serialize(av, &mut out)
        .map_err(|e| RuntimeError::runtime(format!("AlignedValue serialize: {e}")))?;
    Ok(out)
}

fn ser_initialize_result(res: InitializeResult) -> Result<InitializeResultRecord, RuntimeError> {
    Ok(InitializeResultRecord {
        initial_contract_state_bytes: ser_state(&res.initial_contract_state)?,
        initial_private_state: res.initial_private_state.into(),
    })
}

fn ser_execute_circuit_result(
    res: ExecuteCircuitResult,
) -> Result<ExecuteCircuitResultRecord, RuntimeError> {
    Ok(ExecuteCircuitResultRecord {
        next_contract_state_bytes: ser_state(&res.next_contract_state)?,
        next_private_state: res.next_private_state.into(),
        result: res.result.into(),
        input_bytes: ser_aligned_value(&res.input)?,
        output_bytes: ser_aligned_value(&res.output)?,
    })
}
