//! Thread-safe, mutable witness provider for offline circuit simulation.
//!
//! [`DynamicWitnesses`] implements [`moonproof_runtime::Witnesses`] behind an
//! [`Arc`]-wrapped [`RwLock`], allowing tests to reconfigure witness outputs,
//! scripted sequences, and dynamic callbacks between circuit calls without
//! reconstructing [`moonproof_runtime::IrExecutable`].
//!
//! Every invocation is recorded in an inspectable call log, and full witness
//! configuration (including sequence cursors and call history) can be captured
//! with [`DynamicWitnesses::snapshot`] and restored with
//! [`DynamicWitnesses::revert_to`].

use std::collections::BTreeMap;
use std::sync::{Arc, RwLock, RwLockReadGuard, RwLockWriteGuard};

use moonproof_runtime::witnesses::{WitnessResult, Witnesses};
use moonproof_runtime::{IrDriverError, IrResult};
use moonproof_runtime_ir::RuntimeValue;

/// Dynamic witness callback taking `(args, current_private_state)` and
/// returning `(observed_value, next_private_state)` or an error message.
type WitnessHandler = Arc<
    dyn Fn(
            &RuntimeValue,
            &RuntimeValue,
        ) -> std::result::Result<(RuntimeValue, RuntimeValue), String>
        + Send
        + Sync,
>;

/// A single recorded witness invocation captured by [`DynamicWitnesses`].
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct WitnessCall {
    /// IR witness name that was invoked.
    pub name: String,
    /// Arguments passed from the circuit into the witness.
    pub args: RuntimeValue,
    /// Value observed by the circuit.
    pub observed: RuntimeValue,
    /// Private state returned by the witness for subsequent calls.
    pub next_private_state: RuntimeValue,
}

#[derive(Debug, Clone)]
struct ConstEntry {
    observed: RuntimeValue,
    /// `None` preserves the incoming `private_state` unchanged.
    next_private_state: Option<RuntimeValue>,
}

#[derive(Debug, Clone)]
struct SequenceEntry {
    values: Vec<RuntimeValue>,
    cursor: usize,
}

#[derive(Default)]
struct Inner {
    consts: BTreeMap<String, ConstEntry>,
    sequences: BTreeMap<String, SequenceEntry>,
    handlers: BTreeMap<String, WitnessHandler>,
    call_log: Vec<WitnessCall>,
}

/// Captured snapshot of a [`DynamicWitnesses`] instance.
///
/// Produced by [`DynamicWitnesses::snapshot`] and consumed by
/// [`DynamicWitnesses::revert_to`]. Snapshots clone constant entries,
/// sequence queues (including their current read cursors), handler references
/// (via [`Arc`]), and the recorded call log so tests can freely branch and
/// rewind.
#[derive(Clone)]
pub struct WitnessSnapshot {
    consts: BTreeMap<String, ConstEntry>,
    sequences: BTreeMap<String, SequenceEntry>,
    handlers: BTreeMap<String, WitnessHandler>,
    call_log: Vec<WitnessCall>,
}

impl std::fmt::Debug for WitnessSnapshot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WitnessSnapshot")
            .field("consts", &self.consts.keys().collect::<Vec<_>>())
            .field("sequences", &self.sequences.keys().collect::<Vec<_>>())
            .field("handlers", &self.handlers.keys().collect::<Vec<_>>())
            .field("call_log_len", &self.call_log.len())
            .finish()
    }
}

/// Thread-safe, dynamically reconfigurable [`Witnesses`] implementation for
/// simulation and unit tests.
///
/// Clones share the same underlying state via [`Arc`], so a test can pass one
/// clone into [`moonproof_runtime::IrExecutable::new`] while retaining another
/// handle to mutate witness responses and assert on [`Self::call_log`] between
/// circuit calls.
///
/// Lookup priority on invocation is:
/// 1. Dynamic handler ([`Self::set_handler`])
/// 2. Scripted sequence ([`Self::set_sequence`])
/// 3. Constant value ([`Self::set_const`] / [`Self::set_const_with_state`])
///
/// Registering any binding for a witness name replaces any previous binding
/// for that name across all three categories.
#[derive(Clone, Default)]
pub struct DynamicWitnesses {
    inner: Arc<RwLock<Inner>>,
}

impl std::fmt::Debug for DynamicWitnesses {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let guard = self.read_inner();
        f.debug_struct("DynamicWitnesses")
            .field("consts", &guard.consts.keys().collect::<Vec<_>>())
            .field("sequences", &guard.sequences.keys().collect::<Vec<_>>())
            .field("handlers", &guard.handlers.keys().collect::<Vec<_>>())
            .field("call_log_len", &guard.call_log.len())
            .finish()
    }
}

impl DynamicWitnesses {
    /// Construct an empty [`DynamicWitnesses`] with no configured witnesses.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Configure `name` to always return `value` while preserving the caller's
    /// existing `private_state` unchanged.
    ///
    /// Replaces any previously registered handler, sequence, or constant for
    /// `name`.
    pub fn set_const(&self, name: impl Into<String>, value: RuntimeValue) {
        let key = name.into();
        let mut inner = self.write_inner();
        inner.handlers.remove(&key);
        inner.sequences.remove(&key);
        inner.consts.insert(
            key,
            ConstEntry {
                observed: value,
                next_private_state: None,
            },
        );
    }

    /// Configure `name` to always return `value` and rotate private state to
    /// `next_private_state`.
    ///
    /// Replaces any previously registered handler, sequence, or constant for
    /// `name`.
    pub fn set_const_with_state(
        &self,
        name: impl Into<String>,
        value: RuntimeValue,
        next_private_state: RuntimeValue,
    ) {
        let key = name.into();
        let mut inner = self.write_inner();
        inner.handlers.remove(&key);
        inner.sequences.remove(&key);
        inner.consts.insert(
            key,
            ConstEntry {
                observed: value,
                next_private_state: Some(next_private_state),
            },
        );
    }

    /// Configure `name` to yield successive items from `values` on each
    /// invocation, preserving `private_state` unchanged.
    ///
    /// Invocation `0` returns `values[0]`, invocation `1` returns `values[1]`,
    /// and so on. Once all items have been consumed (or if `values` is empty),
    /// any further invocation fails with
    /// `Err(IrDriverError::Witness("witness sequence for '<name>' exhausted ..."))`.
    ///
    /// The sequence's consumption cursor is captured by [`Self::snapshot`] and
    /// restored by [`Self::revert_to`]. Replaces any previously registered
    /// handler, sequence, or constant for `name`.
    pub fn set_sequence(&self, name: impl Into<String>, values: Vec<RuntimeValue>) {
        let key = name.into();
        let mut inner = self.write_inner();
        inner.handlers.remove(&key);
        inner.consts.remove(&key);
        inner
            .sequences
            .insert(key, SequenceEntry { values, cursor: 0 });
    }

    /// Configure `name` with a dynamic callback invoked as
    /// `handler(args, private_state) -> Result<(observed, next_private_state), String>`.
    ///
    /// The internal lock is released before invoking `handler`, so callbacks
    /// may safely inspect or mutate this [`DynamicWitnesses`] instance without
    /// deadlocking. Replaces any previously registered handler, sequence, or
    /// constant for `name`.
    pub fn set_handler<F>(&self, name: impl Into<String>, handler: F)
    where
        F: Fn(
                &RuntimeValue,
                &RuntimeValue,
            ) -> std::result::Result<(RuntimeValue, RuntimeValue), String>
            + Send
            + Sync
            + 'static,
    {
        let key = name.into();
        let mut inner = self.write_inner();
        inner.sequences.remove(&key);
        inner.consts.remove(&key);
        inner.handlers.insert(key, Arc::new(handler));
    }

    /// Remove any configured handler, sequence, or constant for `name`.
    pub fn remove(&self, name: &str) {
        let mut inner = self.write_inner();
        inner.handlers.remove(name);
        inner.sequences.remove(name);
        inner.consts.remove(name);
    }

    /// Remove all configured witness handlers, sequences, and constants.
    ///
    /// Does not clear the recorded call log; call [`Self::clear_log`] to reset
    /// recorded invocations.
    pub fn clear(&self) {
        let mut inner = self.write_inner();
        inner.handlers.clear();
        inner.sequences.clear();
        inner.consts.clear();
    }

    /// Capture a full snapshot of configured constants, sequences (including
    /// cursors), handler references, and the call log.
    #[must_use]
    pub fn snapshot(&self) -> WitnessSnapshot {
        let inner = self.read_inner();
        WitnessSnapshot {
            consts: inner.consts.clone(),
            sequences: inner.sequences.clone(),
            handlers: inner.handlers.clone(),
            call_log: inner.call_log.clone(),
        }
    }

    /// Restore witness configuration, sequence cursors, handlers, and call log
    /// from a previously captured [`WitnessSnapshot`].
    pub fn revert_to(&self, snap: WitnessSnapshot) {
        let mut inner = self.write_inner();
        inner.consts = snap.consts;
        inner.sequences = snap.sequences;
        inner.handlers = snap.handlers;
        inner.call_log = snap.call_log;
    }

    /// Return a cloned snapshot of all recorded witness invocations in call
    /// order.
    #[must_use]
    pub fn call_log(&self) -> Vec<WitnessCall> {
        self.read_inner().call_log.clone()
    }

    /// Return the number of recorded invocations for `name`.
    #[must_use]
    pub fn call_count(&self, name: &str) -> usize {
        self.read_inner()
            .call_log
            .iter()
            .filter(|call| call.name == name)
            .count()
    }

    /// Clear all recorded witness invocations from the call log.
    pub fn clear_log(&self) {
        self.write_inner().call_log.clear();
    }

    /// Record a witness invocation handled outside this [`DynamicWitnesses`]
    /// instance (for example, a fallback host callback) so [`Self::call_log`]
    /// and [`Self::call_count`] reflect every witness call uniformly.
    pub fn record_external_call(&self, call: WitnessCall) {
        self.write_inner().call_log.push(call);
    }

    /// Try to invoke a configured dynamic override (handler, sequence, or
    /// constant) for `witness_name`.
    ///
    /// Returns `None` when no dynamic override is registered for `witness_name`
    /// so layered witness providers can fall back to host callbacks. When a
    /// binding is present, runs it, appends successful invocations to
    /// [`Self::call_log`], and returns `Some(result)`.
    pub fn try_invoke(
        &self,
        witness_name: &str,
        args: &RuntimeValue,
        private_state: &RuntimeValue,
    ) -> Option<std::result::Result<WitnessResult, IrDriverError>> {
        // Resolve the binding while holding the write lock briefly (needed to
        // advance sequence cursors), then release it before running any user
        // callback so handlers cannot deadlock on re-entrant calls.
        let action = {
            let mut inner = self.write_inner();
            if let Some(handler) = inner.handlers.get(witness_name) {
                ResolvedAction::Handler(Arc::clone(handler))
            } else if let Some(seq) = inner.sequences.get_mut(witness_name) {
                let Some(value) = seq.values.get(seq.cursor).cloned() else {
                    return Some(Err(IrDriverError::Witness(format!(
                        "witness sequence for '{witness_name}' exhausted after {} call(s)",
                        seq.values.len()
                    ))));
                };
                seq.cursor += 1;
                ResolvedAction::Immediate(WitnessResult {
                    observed: value,
                    next_private_state: private_state.clone(),
                })
            } else {
                let entry = inner.consts.get(witness_name)?;
                let next_private_state = entry
                    .next_private_state
                    .clone()
                    .unwrap_or_else(|| private_state.clone());
                ResolvedAction::Immediate(WitnessResult {
                    observed: entry.observed.clone(),
                    next_private_state,
                })
            }
        };

        let result = match action {
            ResolvedAction::Handler(handler) => {
                let (observed, next_private_state) = match handler(args, private_state) {
                    Ok(pair) => pair,
                    Err(msg) => return Some(Err(IrDriverError::Witness(msg))),
                };
                WitnessResult {
                    observed,
                    next_private_state,
                }
            }
            ResolvedAction::Immediate(res) => res,
        };

        self.write_inner().call_log.push(WitnessCall {
            name: witness_name.to_owned(),
            args: args.clone(),
            observed: result.observed.clone(),
            next_private_state: result.next_private_state.clone(),
        });

        Some(Ok(result))
    }

    fn read_inner(&self) -> RwLockReadGuard<'_, Inner> {
        self.inner
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn write_inner(&self) -> RwLockWriteGuard<'_, Inner> {
        self.inner
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

enum ResolvedAction {
    Handler(WitnessHandler),
    Immediate(WitnessResult),
}

impl Witnesses for DynamicWitnesses {
    fn invoke(
        &self,
        witness_name: &str,
        args: &RuntimeValue,
        private_state: &RuntimeValue,
    ) -> IrResult<WitnessResult> {
        self.try_invoke(witness_name, args, private_state)
            .unwrap_or_else(|| {
                Err(IrDriverError::Witness(format!(
                    "no witness configured for '{witness_name}'"
                )))
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unconfigured_witness_returns_clear_error() {
        let w = DynamicWitnesses::new();
        let err = w
            .invoke("missing", &RuntimeValue::Array(vec![]), &RuntimeValue::Null)
            .expect_err("unconfigured witness must error");
        assert!(
            err.to_string()
                .contains("no witness configured for 'missing'"),
            "unexpected error: {err}"
        );
    }

    #[test]
    fn const_preserves_private_state_and_logs_call() {
        let w = DynamicWitnesses::new();
        w.set_const("secret", RuntimeValue::Int(42));

        let ps = RuntimeValue::String("keep-me".to_owned());
        let res = w
            .invoke("secret", &RuntimeValue::Array(vec![]), &ps)
            .expect("const succeeds");
        assert_eq!(res.observed, RuntimeValue::Int(42));
        assert_eq!(res.next_private_state, ps);
        assert_eq!(w.call_count("secret"), 1);

        let log = w.call_log();
        assert_eq!(log.len(), 1);
        assert_eq!(log[0].name, "secret");
        assert_eq!(log[0].observed, RuntimeValue::Int(42));
        assert_eq!(log[0].next_private_state, ps);
    }

    #[test]
    fn const_with_state_rotates_private_state() {
        let w = DynamicWitnesses::new();
        w.set_const_with_state(
            "nonce",
            RuntimeValue::Int(7),
            RuntimeValue::String("rotated".to_owned()),
        );

        let res = w
            .invoke(
                "nonce",
                &RuntimeValue::Null,
                &RuntimeValue::String("initial".to_owned()),
            )
            .expect("const_with_state succeeds");
        assert_eq!(res.observed, RuntimeValue::Int(7));
        assert_eq!(
            res.next_private_state,
            RuntimeValue::String("rotated".to_owned())
        );
    }

    #[test]
    fn sequence_yields_in_order_and_errors_when_exhausted() {
        let w = DynamicWitnesses::new();
        w.set_sequence("roll", vec![RuntimeValue::Int(1), RuntimeValue::Int(2)]);

        let r1 = w
            .invoke("roll", &RuntimeValue::Null, &RuntimeValue::Int(99))
            .expect("first item");
        assert_eq!(r1.observed, RuntimeValue::Int(1));
        assert_eq!(r1.next_private_state, RuntimeValue::Int(99));

        let r2 = w
            .invoke("roll", &RuntimeValue::Null, &RuntimeValue::Int(99))
            .expect("second item");
        assert_eq!(r2.observed, RuntimeValue::Int(2));

        let err = w
            .invoke("roll", &RuntimeValue::Null, &RuntimeValue::Int(99))
            .expect_err("third call must fail when sequence exhausted");
        assert!(err.to_string().contains("exhausted"));
        assert_eq!(w.call_count("roll"), 2);
    }

    #[test]
    fn handler_receives_args_and_state_and_supports_reentrancy() {
        let w = DynamicWitnesses::new();
        let w_clone = w.clone();
        w.set_handler("compute", move |args, ps| {
            let prior = w_clone.call_count("compute");
            let base = args.as_i128().unwrap_or(0);
            let next_ps = RuntimeValue::Int(ps.as_i128().unwrap_or(0) + 1);
            Ok((
                RuntimeValue::Int(base + i128::try_from(prior).unwrap_or(0)),
                next_ps,
            ))
        });

        let r1 = w
            .invoke("compute", &RuntimeValue::Int(10), &RuntimeValue::Int(0))
            .expect("first handler call");
        assert_eq!(r1.observed, RuntimeValue::Int(10));
        assert_eq!(r1.next_private_state, RuntimeValue::Int(1));

        let r2 = w
            .invoke("compute", &RuntimeValue::Int(10), &r1.next_private_state)
            .expect("second handler call");
        assert_eq!(r2.observed, RuntimeValue::Int(11));
        assert_eq!(r2.next_private_state, RuntimeValue::Int(2));
    }

    #[test]
    fn snapshot_and_revert_restores_consts_sequences_handlers_and_log() {
        let w = DynamicWitnesses::new();
        w.set_const("a", RuntimeValue::Int(1));
        w.set_sequence("seq", vec![RuntimeValue::Int(10), RuntimeValue::Int(20)]);

        let _ = w
            .invoke("seq", &RuntimeValue::Null, &RuntimeValue::Null)
            .expect("consume 10");

        let snap = w.snapshot();

        // Mutate everything after snapshot.
        w.set_const("a", RuntimeValue::Int(999));
        let _ = w
            .invoke("seq", &RuntimeValue::Null, &RuntimeValue::Null)
            .expect("consume 20");
        w.set_handler("dyn", |_, ps| Ok((RuntimeValue::Bool(true), ps.clone())));
        assert_eq!(w.call_count("seq"), 2);

        // Revert back to snapshot.
        w.revert_to(snap);

        assert_eq!(w.call_count("seq"), 1);
        let a_res = w
            .invoke("a", &RuntimeValue::Null, &RuntimeValue::Null)
            .expect("a restored");
        assert_eq!(a_res.observed, RuntimeValue::Int(1));

        let seq_res = w
            .invoke("seq", &RuntimeValue::Null, &RuntimeValue::Null)
            .expect("seq cursor restored to index 1");
        assert_eq!(seq_res.observed, RuntimeValue::Int(20));

        assert!(w
            .invoke("dyn", &RuntimeValue::Null, &RuntimeValue::Null)
            .is_err());
    }

    #[test]
    fn remove_clear_and_clear_log_work_independently() {
        let w = DynamicWitnesses::new();
        w.set_const("k", RuntimeValue::Bool(true));
        let _ = w
            .invoke("k", &RuntimeValue::Null, &RuntimeValue::Null)
            .expect("call k");
        assert_eq!(w.call_count("k"), 1);

        w.remove("k");
        assert!(w
            .invoke("k", &RuntimeValue::Null, &RuntimeValue::Null)
            .is_err());
        assert_eq!(w.call_count("k"), 1);

        w.set_const("other", RuntimeValue::Int(5));
        w.clear();
        assert!(w
            .invoke("other", &RuntimeValue::Null, &RuntimeValue::Null)
            .is_err());
        assert_eq!(w.call_count("k"), 1);

        w.clear_log();
        assert_eq!(w.call_log().len(), 0);
        assert_eq!(w.call_count("k"), 0);
    }

    #[test]
    fn try_invoke_returns_none_when_unconfigured_and_record_external_call_logs() {
        let w = DynamicWitnesses::new();
        assert!(w
            .try_invoke("missing", &RuntimeValue::Null, &RuntimeValue::Null)
            .is_none());

        w.record_external_call(WitnessCall {
            name: "host_cb".to_owned(),
            args: RuntimeValue::Int(1),
            observed: RuntimeValue::Int(2),
            next_private_state: RuntimeValue::Int(3),
        });
        assert_eq!(w.call_count("host_cb"), 1);

        w.set_const("override_me", RuntimeValue::Int(99));
        let res = w
            .try_invoke("override_me", &RuntimeValue::Null, &RuntimeValue::Int(5))
            .expect("configured witness returns Some")
            .expect("override succeeds");
        assert_eq!(res.observed, RuntimeValue::Int(99));
        assert_eq!(res.next_private_state, RuntimeValue::Int(5));
        assert_eq!(w.call_log().len(), 2);
    }
}
