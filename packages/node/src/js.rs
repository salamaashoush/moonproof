//! Shared JS boundary types bridging `backend-napi` (Node/Bun) and
//! `backend-wasm` (browser) so modules annotated with
//! `#[moonproof_macros::js_export]` compile unchanged under either backend.

// ============================================================================
// NAPI backend
// ============================================================================

#[cfg(feature = "backend-napi")]
pub type JsError = napi::Error;

#[cfg(feature = "backend-napi")]
pub type Result<T> = napi::Result<T>;

#[cfg(feature = "backend-napi")]
pub type JsBytes = napi::bindgen_prelude::Buffer;

#[cfg(feature = "backend-napi")]
pub use napi::bindgen_prelude::Either as JsEither;

#[cfg(feature = "backend-napi")]
pub use crate::presented::Shown;

#[cfg(feature = "backend-napi")]
pub(crate) fn err(message: impl std::fmt::Display) -> JsError {
    napi::Error::from_reason(message.to_string())
}

#[cfg(feature = "backend-napi")]
pub(crate) fn shown<T: serde::Serialize + ?Sized>(value: &T) -> Result<Shown> {
    crate::presented::shown(value)
}

/// Deserialize a JS value directly into `T` via serde (without a JSON
/// string round-trip). Defers any shape error to [`Self::into_result`]
/// so callers attach their function name as context.
#[cfg(feature = "backend-napi")]
pub struct JsSerde<T>(pub std::result::Result<T, String>);

#[cfg(feature = "backend-napi")]
impl<T> JsSerde<T> {
    pub(crate) fn into_result(self, context: &'static str) -> Result<T> {
        self.0.map_err(|e| err(format!("{context}: {e}")))
    }
}

#[cfg(feature = "backend-napi")]
impl<T: serde::de::DeserializeOwned> napi::bindgen_prelude::TypeName for JsSerde<T> {
    fn type_name() -> &'static str {
        "unknown"
    }

    fn value_type() -> napi::ValueType {
        napi::ValueType::Unknown
    }
}

#[cfg(feature = "backend-napi")]
impl<T: serde::de::DeserializeOwned> napi::bindgen_prelude::ValidateNapiValue for JsSerde<T> {}

#[cfg(feature = "backend-napi")]
impl<T: serde::de::DeserializeOwned> napi::bindgen_prelude::FromNapiValue for JsSerde<T> {
    unsafe fn from_napi_value(
        env: napi::sys::napi_env,
        napi_val: napi::sys::napi_value,
    ) -> napi::Result<Self> {
        let env_wrap = napi::Env::from(env);
        let unknown = unsafe { napi::bindgen_prelude::Unknown::from_napi_value(env, napi_val)? };
        Ok(Self(
            env_wrap
                .from_js_value(unknown)
                .map_err(|e| e.reason.clone()),
        ))
    }
}

// ============================================================================
// WASM backend
// ============================================================================

#[cfg(all(feature = "backend-wasm", not(feature = "backend-napi")))]
pub type JsError = wasm_bindgen::JsValue;

#[cfg(all(feature = "backend-wasm", not(feature = "backend-napi")))]
pub type Result<T> = std::result::Result<T, wasm_bindgen::JsValue>;

#[cfg(all(feature = "backend-wasm", not(feature = "backend-napi")))]
pub(crate) fn err(message: impl std::fmt::Display) -> JsError {
    crate::browser::value::error(message)
}

/// Byte buffer crossing JS as `Uint8Array` (matches Node's `Buffer`,
/// which is a `Uint8Array` subclass).
#[cfg(all(feature = "backend-wasm", not(feature = "backend-napi")))]
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct JsBytes(pub Vec<u8>);

#[cfg(all(feature = "backend-wasm", not(feature = "backend-napi")))]
impl JsBytes {
    pub fn to_vec(&self) -> Vec<u8> {
        self.0.clone()
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

#[cfg(all(feature = "backend-wasm", not(feature = "backend-napi")))]
impl From<Vec<u8>> for JsBytes {
    fn from(v: Vec<u8>) -> Self {
        Self(v)
    }
}

#[cfg(all(feature = "backend-wasm", not(feature = "backend-napi")))]
impl From<JsBytes> for Vec<u8> {
    fn from(v: JsBytes) -> Self {
        v.0
    }
}

#[cfg(all(feature = "backend-wasm", not(feature = "backend-napi")))]
impl std::ops::Deref for JsBytes {
    type Target = [u8];

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

#[cfg(all(feature = "backend-wasm", not(feature = "backend-napi")))]
impl AsRef<[u8]> for JsBytes {
    fn as_ref(&self) -> &[u8] {
        &self.0
    }
}

#[cfg(all(feature = "backend-wasm", not(feature = "backend-napi")))]
impl serde::Serialize for JsBytes {
    fn serialize<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        serde_bytes::serialize(&self.0, serializer)
    }
}

#[cfg(all(feature = "backend-wasm", not(feature = "backend-napi")))]
impl<'de> serde::Deserialize<'de> for JsBytes {
    fn deserialize<D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> std::result::Result<Self, D::Error> {
        serde_bytes::deserialize(deserializer).map(Self)
    }
}

/// Untagged union matching `napi::bindgen_prelude::Either`.
#[cfg(all(feature = "backend-wasm", not(feature = "backend-napi")))]
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
#[serde(untagged)]
pub enum JsEither<A, B> {
    A(A),
    B(B),
}

/// A presented value handed to browser JS.
#[cfg(all(feature = "backend-wasm", not(feature = "backend-napi")))]
pub struct Shown(pub moonproof_runtime_ir::present::Presented);

#[cfg(all(feature = "backend-wasm", not(feature = "backend-napi")))]
pub(crate) fn shown<T: serde::Serialize + ?Sized>(value: &T) -> Result<Shown> {
    moonproof_runtime_ir::present::to_presented(value)
        .map(Shown)
        .map_err(|e| err(format!("{e:#}")))
}

#[cfg(all(feature = "backend-wasm", not(feature = "backend-napi")))]
pub struct JsSerde<T>(pub std::result::Result<T, String>);

#[cfg(all(feature = "backend-wasm", not(feature = "backend-napi")))]
impl<T> JsSerde<T> {
    pub(crate) fn into_result(self, context: &'static str) -> Result<T> {
        self.0.map_err(|e| err(format!("{context}: {e}")))
    }
}

#[cfg(all(feature = "backend-wasm", not(feature = "backend-napi")))]
pub(crate) trait FromJs: Sized {
    fn from_js(value: wasm_bindgen::JsValue) -> Result<Self>;
}

#[cfg(all(feature = "backend-wasm", not(feature = "backend-napi")))]
pub(crate) trait ToJs {
    fn to_js(self) -> Result<wasm_bindgen::JsValue>;
}

#[cfg(all(feature = "backend-wasm", not(feature = "backend-napi")))]
pub(crate) fn from_js_serde<T: serde::de::DeserializeOwned>(
    value: wasm_bindgen::JsValue,
) -> Result<T> {
    serde_wasm_bindgen::from_value(value).map_err(|e| err(e.to_string()))
}

#[cfg(all(feature = "backend-wasm", not(feature = "backend-napi")))]
pub(crate) fn to_js_serde<T: serde::Serialize>(value: &T) -> Result<wasm_bindgen::JsValue> {
    let serializer = serde_wasm_bindgen::Serializer::new()
        .serialize_maps_as_objects(true)
        .serialize_missing_as_null(true);
    value.serialize(&serializer).map_err(|e| err(e.to_string()))
}

#[cfg(all(feature = "backend-wasm", not(feature = "backend-napi")))]
impl FromJs for String {
    fn from_js(value: wasm_bindgen::JsValue) -> Result<Self> {
        value.as_string().ok_or_else(|| err("expected a string"))
    }
}

#[cfg(all(feature = "backend-wasm", not(feature = "backend-napi")))]
impl ToJs for String {
    fn to_js(self) -> Result<wasm_bindgen::JsValue> {
        Ok(wasm_bindgen::JsValue::from_str(&self))
    }
}

#[cfg(all(feature = "backend-wasm", not(feature = "backend-napi")))]
impl FromJs for bool {
    fn from_js(value: wasm_bindgen::JsValue) -> Result<Self> {
        value.as_bool().ok_or_else(|| err("expected a boolean"))
    }
}

#[cfg(all(feature = "backend-wasm", not(feature = "backend-napi")))]
impl ToJs for bool {
    fn to_js(self) -> Result<wasm_bindgen::JsValue> {
        Ok(wasm_bindgen::JsValue::from_bool(self))
    }
}

#[cfg(all(feature = "backend-wasm", not(feature = "backend-napi")))]
impl FromJs for u32 {
    fn from_js(value: wasm_bindgen::JsValue) -> Result<Self> {
        let n = value.as_f64().ok_or_else(|| err("expected a number"))?;
        let whole = crate::shared::whole(n).map_err(err)?;
        u32::try_from(whole).map_err(|_| err(format!("{whole} is outside u32 range")))
    }
}

#[cfg(all(feature = "backend-wasm", not(feature = "backend-napi")))]
impl ToJs for u32 {
    fn to_js(self) -> Result<wasm_bindgen::JsValue> {
        Ok(wasm_bindgen::JsValue::from_f64(f64::from(self)))
    }
}

#[cfg(all(feature = "backend-wasm", not(feature = "backend-napi")))]
impl FromJs for i64 {
    fn from_js(value: wasm_bindgen::JsValue) -> Result<Self> {
        if let Some(n) = value.as_f64() {
            let whole = crate::shared::whole(n).map_err(err)?;
            return i64::try_from(whole).map_err(|_| err(format!("{whole} is outside i64 range")));
        }
        if value.is_bigint() {
            return i64::try_from(value).map_err(|_| err("bigint is outside i64 range"));
        }
        Err(err("expected an integer"))
    }
}

#[cfg(all(feature = "backend-wasm", not(feature = "backend-napi")))]
impl ToJs for i64 {
    fn to_js(self) -> Result<wasm_bindgen::JsValue> {
        #[expect(
            clippy::cast_precision_loss,
            reason = "matches NAPI's i64 → JS number mapping for timestamps, heights and counters"
        )]
        Ok(wasm_bindgen::JsValue::from_f64(self as f64))
    }
}

#[cfg(all(feature = "backend-wasm", not(feature = "backend-napi")))]
impl FromJs for f64 {
    fn from_js(value: wasm_bindgen::JsValue) -> Result<Self> {
        value.as_f64().ok_or_else(|| err("expected a number"))
    }
}

#[cfg(all(feature = "backend-wasm", not(feature = "backend-napi")))]
impl ToJs for f64 {
    fn to_js(self) -> Result<wasm_bindgen::JsValue> {
        Ok(wasm_bindgen::JsValue::from_f64(self))
    }
}

#[cfg(all(feature = "backend-wasm", not(feature = "backend-napi")))]
impl ToJs for () {
    fn to_js(self) -> Result<wasm_bindgen::JsValue> {
        Ok(wasm_bindgen::JsValue::UNDEFINED)
    }
}

#[cfg(all(feature = "backend-wasm", not(feature = "backend-napi")))]
impl FromJs for JsBytes {
    fn from_js(value: wasm_bindgen::JsValue) -> Result<Self> {
        use wasm_bindgen::JsCast;
        if let Some(arr) = value.dyn_ref::<js_sys::Uint8Array>() {
            return Ok(Self(arr.to_vec()));
        }
        if let Some(buf) = value.dyn_ref::<js_sys::ArrayBuffer>() {
            return Ok(Self(js_sys::Uint8Array::new(buf).to_vec()));
        }
        Err(err("expected a Uint8Array"))
    }
}

#[cfg(all(feature = "backend-wasm", not(feature = "backend-napi")))]
impl ToJs for JsBytes {
    fn to_js(self) -> Result<wasm_bindgen::JsValue> {
        Ok(js_sys::Uint8Array::from(self.0.as_slice()).into())
    }
}

#[cfg(all(feature = "backend-wasm", not(feature = "backend-napi")))]
impl ToJs for Shown {
    fn to_js(self) -> Result<wasm_bindgen::JsValue> {
        Ok(crate::browser::value::to_js(&self.0))
    }
}

#[cfg(all(feature = "backend-wasm", not(feature = "backend-napi")))]
impl<T: serde::de::DeserializeOwned> FromJs for JsSerde<T> {
    fn from_js(value: wasm_bindgen::JsValue) -> Result<Self> {
        Ok(Self(
            serde_wasm_bindgen::from_value(value).map_err(|e| e.to_string()),
        ))
    }
}

#[cfg(all(feature = "backend-wasm", not(feature = "backend-napi")))]
impl<T: FromJs> FromJs for Option<T> {
    fn from_js(value: wasm_bindgen::JsValue) -> Result<Self> {
        if value.is_null() || value.is_undefined() {
            Ok(None)
        } else {
            T::from_js(value).map(Some)
        }
    }
}

#[cfg(all(feature = "backend-wasm", not(feature = "backend-napi")))]
impl<T: ToJs> ToJs for Option<T> {
    fn to_js(self) -> Result<wasm_bindgen::JsValue> {
        match self {
            Some(v) => v.to_js(),
            None => Ok(wasm_bindgen::JsValue::NULL),
        }
    }
}

#[cfg(all(feature = "backend-wasm", not(feature = "backend-napi")))]
impl<T: FromJs> FromJs for Vec<T> {
    fn from_js(value: wasm_bindgen::JsValue) -> Result<Self> {
        if !js_sys::Array::is_array(&value) {
            return Err(err("expected an Array"));
        }
        js_sys::Array::from(&value).iter().map(T::from_js).collect()
    }
}

#[cfg(all(feature = "backend-wasm", not(feature = "backend-napi")))]
impl<T: ToJs> ToJs for Vec<T> {
    fn to_js(self) -> Result<wasm_bindgen::JsValue> {
        let out = js_sys::Array::new();
        for item in self {
            out.push(&item.to_js()?);
        }
        Ok(out.into())
    }
}

#[cfg(all(feature = "backend-wasm", not(feature = "backend-napi")))]
impl<V: ToJs> ToJs for std::collections::HashMap<String, V> {
    fn to_js(self) -> Result<wasm_bindgen::JsValue> {
        let obj = js_sys::Object::new();
        for (k, v) in self {
            let js_v = v.to_js()?;
            js_sys::Reflect::set(&obj, &wasm_bindgen::JsValue::from_str(&k), &js_v)?;
        }
        Ok(obj.into())
    }
}
