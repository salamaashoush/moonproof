//! A [`Presented`] value as the Node-API value it describes: how every
//! binding shows a value, decided once in the core.

use std::ffi::CString;
use std::ptr;

use moonproof_runtime_ir::present::Presented;
use napi::bindgen_prelude::*;
use napi::{check_status, sys};

/// A presented value handed to JS.
pub struct Shown(pub Presented);

/// `value` as every binding shows it.
pub(crate) fn shown<T: serde::Serialize + ?Sized>(value: &T) -> Result<Shown> {
    moonproof_runtime_ir::present::to_presented(value)
        .map(Shown)
        .map_err(|e| Error::from_reason(format!("{e:#}")))
}

impl TypeName for Shown {
    fn type_name() -> &'static str {
        "unknown"
    }

    fn value_type() -> ValueType {
        ValueType::Unknown
    }
}

impl ToNapiValue for Shown {
    unsafe fn to_napi_value(env: sys::napi_env, val: Self) -> Result<sys::napi_value> {
        unsafe { presented_to_napi(env, &val.0) }
    }
}

/// # Safety
///
/// `env` is the live environment of the calling JS thread.
pub(crate) unsafe fn presented_to_napi(
    env: sys::napi_env,
    shown: &Presented,
) -> Result<sys::napi_value> {
    let mut out = ptr::null_mut();
    match shown {
        Presented::Undefined => {
            check_status!(unsafe { sys::napi_get_undefined(env, &raw mut out) })?;
        }
        Presented::Null => check_status!(unsafe { sys::napi_get_null(env, &raw mut out) })?,
        Presented::Bool(b) => {
            check_status!(unsafe { sys::napi_get_boolean(env, *b, &raw mut out) })?;
        }
        Presented::Number(n) => {
            check_status!(unsafe { sys::napi_create_double(env, *n, &raw mut out) })?;
        }
        Presented::BigInt {
            negative,
            magnitude,
        } => {
            let low = u64::try_from(magnitude & u128::from(u64::MAX)).unwrap_or(0);
            let high = u64::try_from(magnitude >> 64).unwrap_or(0);
            let words = if high == 0 {
                vec![low]
            } else {
                vec![low, high]
            };
            check_status!(unsafe {
                sys::napi_create_bigint_words(
                    env,
                    i32::from(*negative),
                    words.len(),
                    words.as_ptr(),
                    &raw mut out,
                )
            })?;
        }
        Presented::Bytes(bytes) => {
            return unsafe { Uint8Array::to_napi_value(env, Uint8Array::new(bytes.clone())) };
        }
        Presented::String(s) => return unsafe { String::to_napi_value(env, s.clone()) },
        Presented::Array(items) => {
            check_status!(unsafe {
                sys::napi_create_array_with_length(env, items.len(), &raw mut out)
            })?;
            for (i, item) in items.iter().enumerate() {
                let value = unsafe { presented_to_napi(env, item)? };
                let index =
                    u32::try_from(i).map_err(|_| Error::from_reason("an array past 2^32 items"))?;
                check_status!(unsafe { sys::napi_set_element(env, out, index, value) })?;
            }
        }
        Presented::Object(fields) => {
            check_status!(unsafe { sys::napi_create_object(env, &raw mut out) })?;
            for (key, item) in fields {
                let value = unsafe { presented_to_napi(env, item)? };
                let key =
                    CString::new(key.as_str()).map_err(|e| Error::from_reason(e.to_string()))?;
                check_status!(unsafe {
                    sys::napi_set_named_property(env, out, key.as_ptr(), value)
                })?;
            }
        }
    }
    Ok(out)
}
