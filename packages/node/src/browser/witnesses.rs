//! A contract's witnesses as JavaScript functions: each is handed the
//! private state and its arguments, and answers
//! `{ observed, next }`, synchronously, on the page's own thread.

use std::collections::HashMap;
use std::sync::Arc;

use js_sys::{Array, Function, Object, Reflect};
use moonproof_runtime::IrDriverError;
use moonproof_runtime::witnesses::{WitnessResult, Witnesses};
use moonproof_runtime_ir::RuntimeValue as IrValue;
use moonproof_runtime_ir::ir::TypeDescriptor;
use moonproof_runtime_ir::present;
use moonproof_testkit::Artifact;
use wasm_bindgen::{JsCast, JsValue};

use super::value::{error, from_js, to_js};

/// A JavaScript function the runtime's `Send + Sync` witness bound can
/// hold. Sound because a browser runs this module on one thread.
struct PageFunction(Function);

// SAFETY: wasm32-unknown-unknown has one thread; the function never
// leaves it.
unsafe impl Send for PageFunction {}
// SAFETY: as above.
unsafe impl Sync for PageFunction {}

pub(crate) struct PageWitnesses {
    callbacks: HashMap<String, PageFunction>,
    arguments: HashMap<String, Vec<TypeDescriptor>>,
}

impl std::fmt::Debug for PageWitnesses {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PageWitnesses")
            .field("witnesses", &self.callbacks.keys().collect::<Vec<_>>())
            .field("arguments", &self.arguments)
            .finish()
    }
}

/// `table`'s functions as the witnesses of `artifact`'s circuits.
pub(crate) fn witnesses(
    table: &JsValue,
    artifact: &Artifact,
) -> Result<Arc<dyn Witnesses>, JsValue> {
    let table: &Object = table
        .dyn_ref()
        .ok_or_else(|| error("witnesses are an object of functions"))?;
    let mut callbacks = HashMap::new();
    for name in Object::keys(table).iter() {
        let function = Reflect::get(table, &name)?
            .dyn_into::<Function>()
            .map_err(|_| error("each witness is a function"))?;
        let name = name
            .as_string()
            .ok_or_else(|| error("a witness name is a string"))?;
        callbacks.insert(name, PageFunction(function));
    }
    let arguments = artifact
        .witnesses()
        .iter()
        .map(|w| {
            (
                w.name.clone(),
                w.arguments.iter().map(|a| a.arg_type.clone()).collect(),
            )
        })
        .collect();
    Ok(Arc::new(PageWitnesses {
        callbacks,
        arguments,
    }))
}

impl Witnesses for PageWitnesses {
    fn invoke(
        &self,
        witness_name: &str,
        args: &IrValue,
        private_state: &IrValue,
    ) -> Result<WitnessResult, IrDriverError> {
        let callback = self.callbacks.get(witness_name).ok_or_else(|| {
            IrDriverError::Witness(format!(
                "no witness `{witness_name}`; pass one in `witnesses: {{ {witness_name}: (privateState, ...args) => ... }}`"
            ))
        })?;
        let items = match args {
            IrValue::Array(items) => items.as_slice(),
            IrValue::Null => &[],
            other => std::slice::from_ref(other),
        };
        let shown = match self.arguments.get(witness_name) {
            Some(types) if types.len() == items.len() => items
                .iter()
                .zip(types)
                .map(|(item, ty)| present::typed(item, ty))
                .collect::<Result<Vec<_>, _>>()
                .map_err(|e| IrDriverError::Witness(e.to_string()))?,
            _ => items.iter().map(present::plain).collect(),
        };
        let call = Array::new();
        call.push(&to_js(&present::plain(private_state)));
        for arg in &shown {
            call.push(&to_js(arg));
        }
        let threw = |e: JsValue| {
            let message = e
                .dyn_ref::<js_sys::Error>()
                .map_or_else(|| format!("{e:?}"), |e| String::from(e.message()));
            IrDriverError::Witness(format!("witness `{witness_name}` threw: {message}"))
        };
        let answer = callback.0.apply(&JsValue::NULL, &call).map_err(threw)?;
        let field = |name: &str| Reflect::get(&answer, &JsValue::from_str(name)).map_err(threw);
        let observed = from_js(&field("observed")?).map_err(threw)?;
        let next = field("next")?;
        Ok(WitnessResult {
            observed,
            next_private_state: if next.is_undefined() {
                private_state.clone()
            } else {
                from_js(&next).map_err(threw)?
            },
        })
    }
}
