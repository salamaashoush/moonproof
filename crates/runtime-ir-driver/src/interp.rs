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
use midnight_coin_structure::contract::ContractAddress;
use midnight_onchain_runtime::context::QueryContext;
use midnight_onchain_runtime::cost_model::INITIAL_COST_MODEL;
use midnight_onchain_runtime::ops::Op;
use midnight_onchain_runtime::result_mode::ResultModeGather;
use midnight_onchain_runtime::state::ContractState;
use midnight_storage::db::InMemoryDB;
use moonproof_runtime_ir::ir::{
    AdtOpInvocation, CircuitBody, Expression, RuntimeIr, Statement, TupleItem, TypeDescriptor,
};
use serde_json::Value;

use crate::descriptor::encode_literal;
use crate::error::{IrDriverError, Result};
use crate::vm_decode::{decode_op, EvalScope};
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
        Statement::ConstDestructure { .. } => Err(IrDriverError::unimplemented(
            "Statement::ConstDestructure",
        )),
        Statement::If {
            cond,
            then,
            r#else,
        } => {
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
        Expression::Default { .. } => Err(IrDriverError::unimplemented("Expression::Default")),
        Expression::Call {
            function,
            arguments,
        } => eval_call(state, function, arguments),
        Expression::AdtOp(invocation) => {
            execute_adt_op(state, invocation)?;
            // ADT-Op invocations are statement-level effects; they
            // don't have a typed JSON return.
            Ok(Value::Null)
        }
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
            let resolved: Result<Vec<Value>> = items
                .iter()
                .map(|t| eval_tuple_item(state, t))
                .collect();
            Ok(Value::Array(resolved?))
        }
        Expression::Seq { items } => {
            let mut last = Value::Null;
            for item in items {
                last = eval_expression(state, item)?;
            }
            Ok(last)
        }
        Expression::If {
            cond,
            then,
            r#else,
        } => {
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
        other => Err(IrDriverError::unimplemented(format!(
            "Expression variant: {other:?}"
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

/// Evaluate a Call expression. Today only handles witness invocations;
/// calls to other circuits (helpers like `mintShieldedToken`,
/// `coinCommitment`, etc.) need a recursive interpreter pass and are
/// the next slice.
fn eval_call(
    state: &mut InterpState<'_>,
    function: &str,
    arguments: &[Expression],
) -> Result<Value> {
    // Resolve argument values first.
    let arg_values: Result<Vec<Value>> = arguments
        .iter()
        .map(|e| eval_expression(state, e))
        .collect();
    let arg_values = arg_values?;
    let args_json = Value::Array(arg_values);

    // Witness invocation — dispatch to the host callback.
    if state.ir.witnesses.iter().any(|w| w.name == function) {
        let result = state.witnesses.invoke(function, &args_json, &state.private_state)?;
        // Each witness call appends its observed value to the
        // private transcript outputs (matches the JS-emit
        // `partialProofData.privateTranscriptOutputs.push(...)` shape).
        let witness_def = state
            .ir
            .witnesses
            .iter()
            .find(|w| w.name == function)
            .ok_or_else(|| IrDriverError::UnknownWitness(function.to_string()))?;
        let observed_av = encode_literal(&witness_def.result_type, &result.observed)?;
        state.private_transcript_outputs.push(observed_av);
        // Rotate private state.
        state.private_state = result.next_private_state;
        return Ok(result.observed);
    }

    // Non-witness calls (other circuits, stdlib helpers): not yet
    // supported. Surface clearly so callers know what to grow.
    Err(IrDriverError::unimplemented(format!(
        "non-witness Call: '{function}' (cross-circuit + stdlib calls are the next slice)"
    )))
}

/// Run an ADT-Op invocation: decode the IR's pre-expanded vm-ops into
/// typed Op<ResultModeGather>, execute against a QueryContext seeded
/// from the current contract state, fold the resulting state back in,
/// append the executed ops to the public_transcript.
fn execute_adt_op(state: &mut InterpState<'_>, invocation: &AdtOpInvocation) -> Result<()> {
    let scope = EvalScope {
        ir: state.ir,
        locals: &state.locals,
        args: &state.args,
    };
    let ops: Result<Vec<Op<ResultModeGather, InMemoryDB>>> =
        invocation.vm_ops.iter().map(|i| decode_op(i, &scope)).collect();
    let ops = ops?;
    let qctx = QueryContext::new(state.contract_state.data.clone(), state.contract_address);
    let result = qctx
        .query::<ResultModeGather>(&ops, None, &INITIAL_COST_MODEL)
        .map_err(|e| IrDriverError::VmOp(format!("{e:?}")))?;
    state.contract_state.data = result.context.state.clone();
    state.public_transcript.extend(ops);
    Ok(())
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
