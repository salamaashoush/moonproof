//! NAPI bridge for [`moonproof_runtime_ir::RuntimeValue`] — exposes
//! the canonical dynamic-value enum directly to JS as native types
//! (no JSON-string round-trip).
//!
//! Duplicated from `@moonproof/runtime`'s napi marshaling so this
//! cdylib carries only the bridge code it needs. A shared rlib would
//! drag the entire runtime napi class registry (IrExecutable,
//! Witnesses, ContractStateHandle, …) into this binary too. The IR
//! enum in `moonproof_runtime_ir` stays the single source of truth;
//! both packages convert via `From<IrValue>`.
//!
//! Mapping:
//!
//! | RuntimeValue variant | JS value      |
//! |----------------------|---------------|
//! | `Null`               | `null`        |
//! | `Bool(b)`            | `boolean`     |
//! | `Int(i)`             | `bigint`      |
//! | `Bytes(b)`           | `Uint8Array`  |
//! | `String(s)`          | `string`      |
//! | `Array(a)`           | `Array<…>`    |
//! | `Object(o)`          | plain object  |
//!
//! Newtype wrapper sidesteps the orphan rule (foreign type
//! [`RuntimeValue`] + foreign trait `ToNapiValue`/`FromNapiValue`).
//! Internally cheap — `Deref` lets call sites borrow the inner enum
//! without unwrapping.

use std::collections::BTreeMap;
use std::ptr;

use moonproof_runtime_ir::RuntimeValue as IrValue;
use napi::bindgen_prelude::*;
use napi::{check_status, sys, type_of, Env, Error, Status, ValueType};

/// NAPI-bridged wrapper around [`IrValue`]
/// (`moonproof_runtime_ir::RuntimeValue`). Use as the type in any
/// `#[napi(object)]` struct field or Function arg/return slot that
/// needs to round-trip dynamically-typed values to JS as native
/// shapes (Bytes ↔ Uint8Array, Int ↔ bigint, Object ↔ plain object).
#[derive(Debug, Clone)]
pub struct RuntimeValue(pub IrValue);

impl From<IrValue> for RuntimeValue {
    fn from(v: IrValue) -> Self {
        Self(v)
    }
}

impl From<RuntimeValue> for IrValue {
    fn from(v: RuntimeValue) -> Self {
        v.0
    }
}

impl std::ops::Deref for RuntimeValue {
    type Target = IrValue;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl TypeName for RuntimeValue {
    fn type_name() -> &'static str {
        "RuntimeValue"
    }
    fn value_type() -> ValueType {
        ValueType::Unknown
    }
}

impl ValidateNapiValue for RuntimeValue {}

impl ToNapiValue for RuntimeValue {
    unsafe fn to_napi_value(env: sys::napi_env, val: Self) -> Result<sys::napi_value> {
        unsafe { runtime_value_to_napi(env, &val.0) }
    }
}

impl FromNapiValue for RuntimeValue {
    unsafe fn from_napi_value(env: sys::napi_env, napi_val: sys::napi_value) -> Result<Self> {
        Ok(Self(unsafe { napi_to_runtime_value(env, napi_val) }?))
    }
}

unsafe fn runtime_value_to_napi(
    env: sys::napi_env,
    v: &IrValue,
) -> Result<sys::napi_value> {
    match v {
        IrValue::Null => unsafe { Null::to_napi_value(env, Null) },
        IrValue::Bool(b) => unsafe { bool::to_napi_value(env, *b) },
        IrValue::Int(i) => unsafe { i128_to_bigint(env, *i) },
        IrValue::Bytes(b) => unsafe { Uint8Array::to_napi_value(env, Uint8Array::from(b.clone())) },
        IrValue::String(s) => unsafe { String::to_napi_value(env, s.clone()) },
        IrValue::Array(a) => {
            let mut arr_ptr = ptr::null_mut();
            check_status!(
                unsafe { sys::napi_create_array_with_length(env, a.len(), &mut arr_ptr) },
                "create IrValue::Array"
            )?;
            for (i, item) in a.iter().enumerate() {
                let item_ptr = unsafe { runtime_value_to_napi(env, item)? };
                check_status!(
                    unsafe { sys::napi_set_element(env, arr_ptr, i as u32, item_ptr) },
                    "set IrValue::Array element"
                )?;
            }
            Ok(arr_ptr)
        }
        IrValue::Object(o) => {
            let mut obj_ptr = ptr::null_mut();
            check_status!(
                unsafe { sys::napi_create_object(env, &mut obj_ptr) },
                "create IrValue::Object"
            )?;
            for (k, val) in o {
                let val_ptr = unsafe { runtime_value_to_napi(env, val)? };
                let c_key = std::ffi::CString::new(k.as_bytes()).map_err(|e| {
                    Error::new(
                        Status::InvalidArg,
                        format!("IrValue::Object key contains NUL: {e}"),
                    )
                })?;
                check_status!(
                    unsafe { sys::napi_set_named_property(env, obj_ptr, c_key.as_ptr(), val_ptr) },
                    "set IrValue::Object property"
                )?;
            }
            Ok(obj_ptr)
        }
    }
}

unsafe fn napi_to_runtime_value(
    env: sys::napi_env,
    napi_val: sys::napi_value,
) -> Result<IrValue> {
    let ty = type_of!(env, napi_val)?;
    match ty {
        ValueType::Null | ValueType::Undefined => Ok(IrValue::Null),
        ValueType::Boolean => Ok(IrValue::Bool(unsafe {
            bool::from_napi_value(env, napi_val)?
        })),
        ValueType::Number => {
            let f = unsafe { f64::from_napi_value(env, napi_val)? };
            // Compact has no float; truncate to i128. Callers that
            // care should pass bigint, which routes through the
            // BigInt arm below preserving every bit.
            Ok(IrValue::Int(f as i128))
        }
        ValueType::BigInt => unsafe { bigint_to_i128(env, napi_val) }.map(IrValue::Int),
        ValueType::String => Ok(IrValue::String(unsafe {
            String::from_napi_value(env, napi_val)?
        })),
        ValueType::Object => {
            // Disambiguate: Uint8Array / typed array → Bytes;
            // array → Array; plain object → Object.
            let mut is_buffer = false;
            check_status!(
                unsafe { sys::napi_is_buffer(env, napi_val, &mut is_buffer) },
                "napi_is_buffer"
            )?;
            if is_buffer {
                let buf = unsafe { Uint8Array::from_napi_value(env, napi_val)? };
                return Ok(IrValue::Bytes(buf.to_vec()));
            }
            let mut is_typed_array = false;
            check_status!(
                unsafe { sys::napi_is_typedarray(env, napi_val, &mut is_typed_array) },
                "napi_is_typedarray"
            )?;
            if is_typed_array {
                let buf = unsafe { Uint8Array::from_napi_value(env, napi_val)? };
                return Ok(IrValue::Bytes(buf.to_vec()));
            }
            let mut is_array = false;
            check_status!(
                unsafe { sys::napi_is_array(env, napi_val, &mut is_array) },
                "napi_is_array"
            )?;
            if is_array {
                let mut len = 0u32;
                check_status!(
                    unsafe { sys::napi_get_array_length(env, napi_val, &mut len) },
                    "napi_get_array_length"
                )?;
                let mut out = Vec::with_capacity(len as usize);
                for i in 0..len {
                    let mut elem = ptr::null_mut();
                    check_status!(
                        unsafe { sys::napi_get_element(env, napi_val, i, &mut elem) },
                        "napi_get_element"
                    )?;
                    out.push(unsafe { napi_to_runtime_value(env, elem)? });
                }
                return Ok(IrValue::Array(out));
            }
            // Plain object — walk own enumerable string keys.
            let env_wrap = Env::from(env);
            let object = unsafe { Object::from_napi_value(env, napi_val)? };
            let _ = env_wrap; // silence unused if features change
            let keys = Object::keys(&object)?;
            let mut out = BTreeMap::new();
            for key in keys {
                let val: Option<RuntimeValue> = object.get(&key)?;
                if let Some(RuntimeValue(rv)) = val {
                    out.insert(key, rv);
                }
            }
            Ok(IrValue::Object(out))
        }
        ValueType::Function => Err(Error::new(
            Status::InvalidArg,
            "JS functions cannot be projected into RuntimeValue".to_owned(),
        )),
        ValueType::Symbol => Err(Error::new(
            Status::InvalidArg,
            "JS symbols cannot be projected into RuntimeValue".to_owned(),
        )),
        ValueType::External => Err(Error::new(
            Status::InvalidArg,
            "External JS values cannot be projected into RuntimeValue".to_owned(),
        )),
        _ => Err(Error::new(
            Status::InvalidArg,
            "Unknown JS value type cannot be projected into RuntimeValue".to_owned(),
        )),
    }
}

/// Encode an `i128` as a JS BigInt. NAPI accepts arbitrary-width
/// big integers as `(sign_bit, [u64; N])` via `napi_create_bigint_words`;
/// pack the i128 into the smallest 1- or 2-word layout that fits.
unsafe fn i128_to_bigint(env: sys::napi_env, n: i128) -> Result<sys::napi_value> {
    let sign_bit: i32 = if n < 0 { 1 } else { 0 };
    let abs: u128 = n.unsigned_abs();
    let words = [abs as u64, (abs >> 64) as u64];
    let word_count = if words[1] == 0 { 1 } else { 2 };
    let mut out = ptr::null_mut();
    check_status!(
        unsafe {
            sys::napi_create_bigint_words(env, sign_bit, word_count, words.as_ptr(), &mut out)
        },
        "napi_create_bigint_words"
    )?;
    Ok(out)
}

/// Decode a JS BigInt into an `i128`. Rejects values outside `i128`
/// range so we surface overflow loudly rather than truncating.
unsafe fn bigint_to_i128(env: sys::napi_env, napi_val: sys::napi_value) -> Result<i128> {
    let mut sign_bit: i32 = 0;
    let mut word_count: usize = 0;
    // First call probes word count.
    check_status!(
        unsafe {
            sys::napi_get_value_bigint_words(
                env,
                napi_val,
                &mut sign_bit,
                &mut word_count,
                ptr::null_mut(),
            )
        },
        "napi_get_value_bigint_words probe"
    )?;
    if word_count > 2 {
        return Err(Error::new(
            Status::InvalidArg,
            format!(
                "JS BigInt has {word_count} u64 words, exceeds i128 capacity (max 2 words)"
            ),
        ));
    }
    let mut words = [0u64; 2];
    let mut probed_word_count = word_count;
    check_status!(
        unsafe {
            sys::napi_get_value_bigint_words(
                env,
                napi_val,
                &mut sign_bit,
                &mut probed_word_count,
                words.as_mut_ptr(),
            )
        },
        "napi_get_value_bigint_words read"
    )?;
    let abs: u128 = u128::from(words[0]) | (u128::from(words[1]) << 64);
    if sign_bit != 0 {
        // Range check: -i128::MIN == 1 << 127. abs may equal that.
        if abs > (i128::MAX as u128) + 1 {
            return Err(Error::new(
                Status::InvalidArg,
                "JS BigInt below i128::MIN".to_owned(),
            ));
        }
        // -(i128::MAX + 1) == i128::MIN
        if abs == (i128::MAX as u128) + 1 {
            return Ok(i128::MIN);
        }
        Ok(-(abs as i128))
    } else {
        if abs > i128::MAX as u128 {
            return Err(Error::new(
                Status::InvalidArg,
                "JS BigInt above i128::MAX".to_owned(),
            ));
        }
        Ok(abs as i128)
    }
}
