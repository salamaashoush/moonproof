//! Statement / Expression walker — the runtime interpreter.
//!
//! Holds the mutable bookkeeping a circuit accumulates during
//! execution (public transcript, witness outputs, popeq reads, the
//! current contract state, the local variable scope) and walks the
//! body IR producing an [`ExecuteCircuitResult`]-shaped output.
//!
//! Today this handles the registry-shape body — `Statement::Seq` /
//! `Const` / `Expr`, `Expression::Var` / `Literal` / `Call` (witness
//! only) / `AdtOp` / `EltRef`. Surfaces a clear `Unimplemented`
//! error for anything else so callers know exactly which IR node
//! the interpreter needs to grow next.

use std::collections::HashMap;
use std::sync::Arc;

use midnight_base_crypto::fab::AlignedValue;
use midnight_base_crypto::hash::HashOutput;
use midnight_coin_structure::contract::ContractAddress;
use midnight_onchain_runtime::context::QueryContext;
use midnight_onchain_runtime::cost_model::INITIAL_COST_MODEL;
use midnight_onchain_runtime::ops::Op;
use midnight_onchain_runtime::result_mode::{GatherEvent, ResultModeGather};
use midnight_onchain_runtime::state::ContractState;
use midnight_storage::db::InMemoryDB;
use moonproof_runtime_ir::ir::{
    AdtOpInvocation, CircuitBody, Expression, RuntimeIr, Statement, TupleItem, TypeDescriptor,
};
use serde_json::Value;

use crate::descriptor::{decode_aligned_value_full, encode_literal};
use crate::error::{IrDriverError, Result};
use crate::vm_decode::{EvalScope, decode_op};
use crate::witnesses::Witnesses;

/// Mutable state the interpreter maintains during a single circuit
/// execution.
pub struct InterpState<'a> {
    pub ir: &'a RuntimeIr,
    pub contract_state: ContractState<InMemoryDB>,
    pub contract_address: ContractAddress,
    pub private_state: Value,
    pub locals: HashMap<String, Value>,
    pub args: HashMap<String, Value>,
    pub public_transcript: Vec<Op<ResultModeGather, InMemoryDB>>,
    pub private_transcript_outputs: Vec<AlignedValue>,
    pub popeq_read_results: Vec<AlignedValue>,
    pub witnesses: Arc<dyn Witnesses>,
}

/// Walk a Statement tree, threading mutable interpreter state. Returns
/// the last-expression value (the circuit's implicit return), or
/// `Value::Null` if no expression contributed a value.
pub fn run_statement(state: &mut InterpState<'_>, stmt: &Statement) -> Result<Value> {
    match stmt {
        Statement::Seq { items } => {
            let mut last = Value::Null;
            for item in items {
                last = run_statement(state, item)?;
            }
            Ok(last)
        }
        Statement::Const { binding, value } => {
            let evaluated = eval_expression(state, value)?;
            state.locals.insert(binding.name.clone(), evaluated);
            Ok(Value::Null)
        }
        Statement::ConstDestructure { .. } => {
            Err(IrDriverError::unimplemented("Statement::ConstDestructure"))
        }
        Statement::If { cond, then, r#else } => {
            let cond_v = eval_expression(state, cond)?;
            let cond_b = cond_v.as_bool().ok_or_else(|| {
                IrDriverError::TypeMismatch(format!("if cond not bool: {cond_v}"))
            })?;
            if cond_b {
                run_statement(state, then)
            } else if let Some(else_b) = r#else {
                run_statement(state, else_b)
            } else {
                Ok(Value::Null)
            }
        }
        Statement::Expr { value } => eval_expression(state, value),
        Statement::Unimplemented => Err(IrDriverError::unimplemented(
            "Statement::Unimplemented sentinel from IR",
        )),
        Statement::Noop => Ok(Value::Null),
    }
}

/// Evaluate an expression, possibly with side effects on
/// `InterpState` (witness calls update private_transcript_outputs;
/// adt-op invocations append to public_transcript and update
/// contract_state).
pub fn eval_expression(state: &mut InterpState<'_>, expr: &Expression) -> Result<Value> {
    match expr {
        Expression::Var { name } => {
            // First check args (circuit inputs), then locals
            // (Const-bound values).
            if let Some(v) = state.args.get(name) {
                return Ok(v.clone());
            }
            state
                .locals
                .get(name)
                .cloned()
                .ok_or_else(|| IrDriverError::UnboundVariable(name.clone()))
        }
        Expression::Literal { value } => Ok(value.clone()),
        Expression::Default { of_type } => default_value_for_descriptor(of_type),
        Expression::Call {
            function,
            arguments,
        } => eval_call(state, function, arguments),
        Expression::AdtOp(invocation) => execute_adt_op(state, invocation),
        Expression::EltRef { value, field, .. } => {
            let v = eval_expression(state, value)?;
            let obj = v.as_object().ok_or_else(|| {
                IrDriverError::TypeMismatch(format!("elt-ref on non-object: {v}"))
            })?;
            obj.get(field).cloned().ok_or_else(|| {
                IrDriverError::TypeMismatch(format!("field '{field}' not in struct {v}"))
            })
        }
        Expression::Tuple { items } => {
            let resolved: Result<Vec<Value>> =
                items.iter().map(|t| eval_tuple_item(state, t)).collect();
            Ok(Value::Array(resolved?))
        }
        Expression::Seq { items } => {
            let mut last = Value::Null;
            for item in items {
                last = eval_expression(state, item)?;
            }
            Ok(last)
        }
        Expression::If { cond, then, r#else } => {
            let c = eval_expression(state, cond)?;
            let cb = c
                .as_bool()
                .ok_or_else(|| IrDriverError::TypeMismatch(format!("if cond not bool: {c}")))?;
            if cb {
                eval_expression(state, then)
            } else {
                eval_expression(state, r#else)
            }
        }
        Expression::Not { value } => {
            let v = eval_expression(state, value)?;
            let b = v
                .as_bool()
                .ok_or_else(|| IrDriverError::TypeMismatch(format!("not on non-bool: {v}")))?;
            Ok(Value::Bool(!b))
        }
        Expression::And { left, right } => {
            let l = eval_expression(state, left)?
                .as_bool()
                .ok_or_else(|| IrDriverError::TypeMismatch("and lhs not bool".into()))?;
            if !l {
                return Ok(Value::Bool(false));
            }
            let r = eval_expression(state, right)?
                .as_bool()
                .ok_or_else(|| IrDriverError::TypeMismatch("and rhs not bool".into()))?;
            Ok(Value::Bool(r))
        }
        Expression::Or { left, right } => {
            let l = eval_expression(state, left)?
                .as_bool()
                .ok_or_else(|| IrDriverError::TypeMismatch("or lhs not bool".into()))?;
            if l {
                return Ok(Value::Bool(true));
            }
            let r = eval_expression(state, right)?
                .as_bool()
                .ok_or_else(|| IrDriverError::TypeMismatch("or rhs not bool".into()))?;
            Ok(Value::Bool(r))
        }
        Expression::Eq { left, right, .. } => {
            let l = eval_expression(state, left)?;
            let r = eval_expression(state, right)?;
            Ok(Value::Bool(l == r))
        }
        Expression::Neq { left, right, .. } => {
            let l = eval_expression(state, left)?;
            let r = eval_expression(state, right)?;
            Ok(Value::Bool(l != r))
        }
        Expression::Assert { cond, message } => {
            let c = eval_expression(state, cond)?;
            let cb = c
                .as_bool()
                .ok_or_else(|| IrDriverError::TypeMismatch(format!("assert cond not bool: {c}")))?;
            if !cb {
                return Err(IrDriverError::VmOp(format!("assert failed: {message}")));
            }
            // The assert returns a unit (empty tuple). Use null to
            // surface "no value" — every consumer ignores asserts'
            // return values.
            Ok(Value::Null)
        }
        Expression::New { of_type, arguments } => eval_new(state, of_type, arguments),
        Expression::SafeCast { value, .. } | Expression::Cast { value, .. } => {
            // Casts only matter at the AlignedValue boundary —
            // descriptors carry the alignment widths. The JSON-typed
            // value is invariant under Compact's static casts.
            eval_expression(state, value)
        }
        Expression::DowncastUnsigned { value, to_bits, .. } => {
            // Verify the runtime value fits in the target width.
            let v = eval_expression(state, value)?;
            let n = crate::descriptor::json_as_u128(&v)?;
            let bits = to_bits.as_u32().ok_or_else(|| {
                IrDriverError::InvalidIr(format!("downcast to-bits not u32: {to_bits}"))
            })?;
            if bits < 128 && n >= (1u128 << bits) {
                return Err(IrDriverError::TypeMismatch(format!(
                    "downcast to {bits} bits overflows: {n}"
                )));
            }
            Ok(v)
        }
        Expression::EnumRef { of_type, variant } => {
            // Variant strings are produced as JSON strings; the type
            // descriptor is carried so encoders can re-resolve to a
            // u8 atom on the wire.
            match of_type {
                TypeDescriptor::Enum { elements, name } => {
                    if !elements.iter().any(|v| v == variant) {
                        return Err(IrDriverError::TypeMismatch(format!(
                            "enum {name} has no variant '{variant}' (variants: {elements:?})"
                        )));
                    }
                    Ok(Value::String(variant.clone()))
                }
                other => Err(IrDriverError::TypeMismatch(format!(
                    "enum-ref descriptor not an Enum: {other:?}"
                ))),
            }
        }
        other => Err(IrDriverError::unimplemented(format!(
            "Expression variant: {other:?}"
        ))),
    }
}

/// Build a JSON-shape default value for any `TypeDescriptor`.
/// Mirrors `encode_default` in the descriptor module — primitives
/// produce zero, structs/tuples produce nested defaults, enums pick
/// the first variant.
fn default_value_for_descriptor(descriptor: &TypeDescriptor) -> Result<Value> {
    use serde_json::Map as JsonMap;
    match descriptor {
        TypeDescriptor::Boolean => Ok(Value::Bool(false)),
        TypeDescriptor::Uint { .. } | TypeDescriptor::Counter => Ok(Value::Number(0.into())),
        TypeDescriptor::Bytes { length } => Ok(Value::String("00".repeat(*length as usize))),
        TypeDescriptor::Alias { of, .. } | TypeDescriptor::Cell { of } => {
            default_value_for_descriptor(of)
        }
        TypeDescriptor::Struct { elements, .. } => {
            let mut obj = JsonMap::with_capacity(elements.len());
            for f in elements {
                obj.insert(f.name.clone(), default_value_for_descriptor(&f.field_type)?);
            }
            Ok(Value::Object(obj))
        }
        TypeDescriptor::Tuple { types } => {
            let mut arr = Vec::with_capacity(types.len());
            for t in types {
                arr.push(default_value_for_descriptor(t)?);
            }
            Ok(Value::Array(arr))
        }
        TypeDescriptor::Vector { elt_type, length } => {
            let mut arr = Vec::with_capacity(*length as usize);
            for _ in 0..*length {
                arr.push(default_value_for_descriptor(elt_type)?);
            }
            Ok(Value::Array(arr))
        }
        TypeDescriptor::Enum { elements, .. } => {
            // First variant is the default. (Compact convention —
            // matches what `_descriptor_N.alignment().toBytes(default)`
            // produces in the JS emit.)
            elements
                .first()
                .map(|s| Value::String(s.clone()))
                .ok_or_else(|| IrDriverError::InvalidIr("enum descriptor has no variants".into()))
        }
        TypeDescriptor::Opaque { ts_type } => match ts_type.as_str() {
            "string" => Ok(Value::String(String::new())),
            other => Err(IrDriverError::unimplemented(format!(
                "default_value for Opaque<{other}>"
            ))),
        },
        other => Err(IrDriverError::unimplemented(format!(
            "default_value for descriptor {other:?}"
        ))),
    }
}

/// Evaluate `Expression::New` — construct a struct/tuple/vector
/// from positional arguments. Compact's `new` operator carries a
/// descriptor + a list of arg expressions whose order matches the
/// type's field order.
fn eval_new(
    state: &mut InterpState<'_>,
    of_type: &TypeDescriptor,
    arguments: &[Expression],
) -> Result<Value> {
    let arg_values: Result<Vec<Value>> = arguments
        .iter()
        .map(|e| eval_expression(state, e))
        .collect();
    let arg_values = arg_values?;
    match of_type {
        TypeDescriptor::Struct { elements, name } => {
            if arg_values.len() != elements.len() {
                return Err(IrDriverError::ArgCount {
                    context: format!("new {name}"),
                    expected: elements.len(),
                    got: arg_values.len(),
                });
            }
            let mut obj = serde_json::Map::with_capacity(elements.len());
            for (field, v) in elements.iter().zip(arg_values.into_iter()) {
                obj.insert(field.name.clone(), v);
            }
            Ok(Value::Object(obj))
        }
        TypeDescriptor::Tuple { types } => {
            if arg_values.len() != types.len() {
                return Err(IrDriverError::ArgCount {
                    context: "new tuple".into(),
                    expected: types.len(),
                    got: arg_values.len(),
                });
            }
            Ok(Value::Array(arg_values))
        }
        TypeDescriptor::Vector { length, .. } => {
            if arg_values.len() != *length as usize {
                return Err(IrDriverError::ArgCount {
                    context: "new vector".into(),
                    expected: *length as usize,
                    got: arg_values.len(),
                });
            }
            Ok(Value::Array(arg_values))
        }
        TypeDescriptor::Alias { of, .. } => eval_new(state, of, arguments),
        other => Err(IrDriverError::unimplemented(format!(
            "Expression::New for descriptor {other:?}"
        ))),
    }
}

fn eval_tuple_item(state: &mut InterpState<'_>, item: &TupleItem) -> Result<Value> {
    if item.kind != "single" {
        return Err(IrDriverError::unimplemented(format!(
            "TupleItem kind '{}'",
            item.kind
        )));
    }
    eval_expression(state, &item.value)
}

/// Evaluate a Call expression. Routes to:
///
/// 1. Contract `witnesses[]` entries — the host callback,
///    appending the observed value to the private transcript and
///    rotating private state.
/// 2. `natives[]` with `class=witness` — also routed through the
///    host callback (e.g. `ownPublicKey`); the IR places these in
///    `natives` rather than `witnesses` because they're host-side
///    builtins, not contract-defined witnesses, but the binding
///    mechanism is identical.
/// 3. `natives[]` with `class=circuit` — pure host functions
///    (`persistentHash`, `transientHash`, etc.). Implemented
///    directly in [`eval_native_circuit`].
/// 4. Entries in `circuits[]` — non-exported helpers like
///    `left()`, `assertOnlyOwner()`. Recursively walks the body
///    with a fresh local scope; effects on contract state and
///    private state propagate to the caller.
fn eval_call(
    state: &mut InterpState<'_>,
    function: &str,
    arguments: &[Expression],
) -> Result<Value> {
    let arg_values: Result<Vec<Value>> = arguments
        .iter()
        .map(|e| eval_expression(state, e))
        .collect();
    let arg_values = arg_values?;
    let args_json = Value::Array(arg_values.clone());

    // Contract witness — appears in `witnesses[]`.
    if let Some(witness_def) = state.ir.witnesses.iter().find(|w| w.name == function) {
        let result = state
            .witnesses
            .invoke(function, &args_json, &state.private_state)?;
        let observed_av = encode_literal(&witness_def.result_type, &result.observed)?;
        state.private_transcript_outputs.push(observed_av);
        state.private_state = result.next_private_state;
        return Ok(result.observed);
    }

    // Native — appears in `natives[]`. Dispatch by class.
    if let Some(native_def) = state.ir.natives.iter().find(|n| n.name == function) {
        match native_def.class.as_str() {
            "witness" => {
                let result = state
                    .witnesses
                    .invoke(function, &args_json, &state.private_state)?;
                let observed_av = encode_literal(&native_def.result_type, &result.observed)?;
                state.private_transcript_outputs.push(observed_av);
                state.private_state = result.next_private_state;
                return Ok(result.observed);
            }
            "circuit" => {
                return eval_native_circuit(
                    function,
                    &arg_values,
                    &native_def.arguments,
                    &native_def.result_type,
                );
            }
            other => {
                return Err(IrDriverError::unimplemented(format!(
                    "native class '{other}' for '{function}'"
                )));
            }
        }
    }

    // Non-exported circuit helper — recursively walk its body.
    if let Some(callee) = state.ir.circuits.iter().find(|c| c.name == function) {
        return eval_circuit_call(state, callee, &arg_values);
    }

    Err(IrDriverError::unimplemented(format!(
        "Call to unknown function '{function}' (not in witnesses, natives, or circuits)"
    )))
}

/// Recursively run another circuit's body. The callee shares the
/// caller's contract state, address, and witnesses (so its ADT-ops
/// affect the caller's state and its witness calls rotate the
/// caller's private state) but gets a fresh `locals` map and a
/// fresh `args` map seeded from this call's arguments.
fn eval_circuit_call(
    caller: &mut InterpState<'_>,
    callee: &CircuitBody,
    arg_values: &[Value],
) -> Result<Value> {
    if arg_values.len() != callee.arguments.len() {
        return Err(IrDriverError::ArgCount {
            context: format!("circuit call '{}'", callee.name),
            expected: callee.arguments.len(),
            got: arg_values.len(),
        });
    }
    let mut callee_args = HashMap::new();
    for (def, v) in callee.arguments.iter().zip(arg_values.iter()) {
        callee_args.insert(def.name.clone(), v.clone());
    }
    // Build a fresh InterpState that shares the load-bearing
    // mutable state with the caller. Run the body; on return,
    // splat the (possibly mutated) contract_state + private_state +
    // transcripts back onto the caller.
    let (
        next_contract_state,
        next_private_state,
        public_transcript,
        private_transcript_outputs,
        popeq_read_results,
        result,
    ) = {
        let mut callee_state = InterpState {
            ir: caller.ir,
            contract_state: caller.contract_state.clone(),
            contract_address: caller.contract_address,
            private_state: caller.private_state.clone(),
            locals: HashMap::new(),
            args: callee_args,
            public_transcript: std::mem::take(&mut caller.public_transcript),
            private_transcript_outputs: std::mem::take(&mut caller.private_transcript_outputs),
            popeq_read_results: std::mem::take(&mut caller.popeq_read_results),
            witnesses: caller.witnesses.clone(),
        };
        let result = run_statement(&mut callee_state, &callee.body)?;
        (
            callee_state.contract_state,
            callee_state.private_state,
            callee_state.public_transcript,
            callee_state.private_transcript_outputs,
            callee_state.popeq_read_results,
            result,
        )
    };
    caller.contract_state = next_contract_state;
    caller.private_state = next_private_state;
    caller.public_transcript = public_transcript;
    caller.private_transcript_outputs = private_transcript_outputs;
    caller.popeq_read_results = popeq_read_results;
    Ok(result)
}

/// Implement the host-side natives Compact contracts call directly.
/// These are pure functions (no side effects, no host capability
/// needed) that the IR would otherwise require a sidecar to compute.
///
/// **persistentHash**: matches the WASM-exposed
/// `persistentHash(alignment, value)` from
/// `onchain-runtime-wasm/src/primitives.rs`: encode the input via
/// its declared descriptor into an `AlignedValue`, then run
/// `ValueReprAlignedValue::binary_repr` through a
/// `PersistentHashWriter` (which is SHA-256 underneath).
fn eval_native_circuit(
    function: &str,
    arg_values: &[Value],
    arg_defs: &[moonproof_runtime_ir::ir::Argument],
    _result_type: &TypeDescriptor,
) -> Result<Value> {
    match function {
        "persistentHash" => {
            if arg_values.len() != 1 || arg_defs.len() != 1 {
                return Err(IrDriverError::ArgCount {
                    context: "persistentHash".into(),
                    expected: 1,
                    got: arg_values.len(),
                });
            }
            let av = encode_literal(&arg_defs[0].arg_type, &arg_values[0])?;
            // Replicate the WASM impl: feed `binary_repr` of the
            // (value, alignment) pair into a SHA-256 sink.
            use midnight_base_crypto::hash::PersistentHashWriter;
            use midnight_base_crypto::repr::BinaryHashRepr;
            use midnight_transient_crypto::fab::ValueReprAlignedValue;
            let mut hasher = PersistentHashWriter::default();
            ValueReprAlignedValue(av).binary_repr(&mut hasher);
            let HashOutput(bytes) = hasher.finalize();
            Ok(Value::String(hex::encode(bytes)))
        }
        other => Err(IrDriverError::unimplemented(format!(
            "native circuit '{other}'"
        ))),
    }
}

/// Run an ADT-Op invocation: decode the IR's pre-expanded vm-ops into
/// typed Op<ResultModeGather>, execute against a QueryContext seeded
/// from the current contract state, fold the resulting state back in,
/// append the executed ops to the public_transcript.
///
/// Returns the JSON-decoded read result if the op produced one
/// (Cell.read, Map.lookup, Map.member, etc.). Pure-write ops (like
/// Cell.write) return `Value::Null`. The decoder picks between these
/// modes by inspecting the `result-type` descriptor — an empty Tuple
/// means no return value.
fn execute_adt_op(state: &mut InterpState<'_>, invocation: &AdtOpInvocation) -> Result<Value> {
    let scope = EvalScope {
        ir: state.ir,
        locals: &state.locals,
        args: &state.args,
    };
    let ops: Result<Vec<Op<ResultModeGather, InMemoryDB>>> = invocation
        .vm_ops
        .iter()
        .map(|i| decode_op(i, &scope))
        .collect();
    let ops = ops?;
    let qctx = QueryContext::new(state.contract_state.data.clone(), state.contract_address);
    let result = qctx
        .query::<ResultModeGather>(&ops, None, &INITIAL_COST_MODEL)
        .map_err(|e| {
            IrDriverError::VmOp(format!(
                "{}.{} VM exec: {e:?}",
                invocation.adt, invocation.operation
            ))
        })?;
    state.contract_state.data = result.context.state.clone();
    state.public_transcript.extend(ops);

    // Each `popeq` op fires a `GatherEvent::Read(av)` carrying the
    // value that landed at the top of the stack. Capture them all
    // for the transcript (so consumers can audit reads), then use
    // the first one as the op's return value.
    let mut reads: Vec<AlignedValue> = result
        .events
        .into_iter()
        .filter_map(|e| match e {
            GatherEvent::Read(av) => Some(av),
            GatherEvent::Log(_) => None,
        })
        .collect();
    state.popeq_read_results.extend(reads.iter().cloned());

    let return_is_unit = matches!(
        &invocation.result_type,
        TypeDescriptor::Tuple { types } if types.is_empty()
    );
    if return_is_unit {
        return Ok(Value::Null);
    }
    let av = reads.pop().ok_or_else(|| {
        IrDriverError::VmOp(format!(
            "{}.{} declared a non-unit return-type {:?} but produced no popeq read",
            invocation.adt, invocation.operation, invocation.result_type
        ))
    })?;
    decode_aligned_value_full(&invocation.result_type, &av)
}

/// Encode the circuit's input arguments as a single concatenated
/// AlignedValue (matching the JS-emit
/// `partialProofData.input = _descriptor_N.toValue(arg)` shape).
pub fn encode_input(circuit: &CircuitBody, args: &HashMap<String, Value>) -> Result<AlignedValue> {
    if circuit.arguments.is_empty() {
        return Ok(AlignedValue::concat(std::iter::empty::<&AlignedValue>()));
    }
    let avs: Result<Vec<AlignedValue>> = circuit
        .arguments
        .iter()
        .map(|arg| {
            let v = args.get(&arg.name).ok_or_else(|| IrDriverError::ArgCount {
                context: format!("circuit '{}' arg '{}'", circuit.name, arg.name),
                expected: circuit.arguments.len(),
                got: args.len(),
            })?;
            encode_literal(&arg.arg_type, v)
        })
        .collect();
    let avs = avs?;
    let refs: Vec<&AlignedValue> = avs.iter().collect();
    Ok(AlignedValue::concat(refs.into_iter()))
}

/// Encode the circuit's result value as an AlignedValue.
pub fn encode_output(result_type: &TypeDescriptor, result: &Value) -> Result<AlignedValue> {
    if matches!(result_type, TypeDescriptor::Tuple { types } if types.is_empty()) {
        return Ok(AlignedValue::concat(std::iter::empty::<&AlignedValue>()));
    }
    encode_literal(result_type, result)
}
