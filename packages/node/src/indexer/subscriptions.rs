//! Indexer subscriptions: each opens a GraphQL websocket stream and
//! answers an async iterable of its ticks, typed by `indexer.d.ts`:
//!
//! ```js
//! for await (const tick of await openShieldedTxSubscription(url, key)) { ... }
//! ```
//!
//! Iteration ends when the server completes the subscription.

#[cfg(all(feature = "backend-wasm", not(feature = "backend-napi")))]
use std::rc::Rc as Shared;
#[cfg(feature = "backend-napi")]
use std::sync::Arc as Shared;

use futures::lock::Mutex as AsyncMutex;
use moonproof_indexer_client::{
    BlockOffset as RustBlockOffset, BlockStream as RustBlockStream,
    ContractActionStream as RustContractActionStream,
    DustGenerationsStream as RustDustGenerationsStream,
    DustLedgerEventStream as RustDustLedgerEventStream,
    DustNullifierStream as RustDustNullifierStream,
    ShieldedNullifierStream as RustShieldedNullifierStream,
    ShieldedTxStream as RustShieldedTxStream, UnshieldedTxStream as RustUnshieldedTxStream,
    ZswapLedgerEventStream as RustZswapLedgerEventStream, subscribe_blocks,
    subscribe_contract_actions, subscribe_dust_generations, subscribe_dust_ledger_events,
    subscribe_dust_nullifier_transactions, subscribe_shielded_nullifier_transactions,
    subscribe_shielded_transactions, subscribe_unshielded_transactions,
    subscribe_zswap_ledger_events,
};
use moonproof_macros::js_export;

use crate::js::{JsError, Result};

fn err(prefix: &'static str, e: impl std::fmt::Display) -> JsError {
    crate::js::err(format!("{prefix}: {e}"))
}

#[cfg(all(feature = "backend-wasm", not(feature = "backend-napi")))]
fn iter_result(value: &wasm_bindgen::JsValue, done: bool) -> wasm_bindgen::JsValue {
    let obj = js_sys::Object::new();
    let _ = js_sys::Reflect::set(&obj, &wasm_bindgen::JsValue::from_str("value"), value);
    let _ = js_sys::Reflect::set(
        &obj,
        &wasm_bindgen::JsValue::from_str("done"),
        &wasm_bindgen::JsValue::from_bool(done),
    );
    obj.into()
}

// ============================================================================
// Streams
// ============================================================================

/// A stream class iterating ticks of one indexer type. The tick type is a
/// presented value named after its TypeScript type (`$tick`), so the
/// declarations read `AsyncGenerator<ShieldedTxRaw, ...>`.
macro_rules! stream_object {
    ($name:ident, $rust_stream:ty, $tick:ident, $ctx:literal) => {
        #[cfg(feature = "backend-napi")]
        pub struct $tick(moonproof_runtime_ir::present::Presented);

        #[cfg(feature = "backend-napi")]
        impl napi::bindgen_prelude::TypeName for $tick {
            fn type_name() -> &'static str {
                stringify!($tick)
            }

            fn value_type() -> napi::ValueType {
                napi::ValueType::Object
            }
        }

        #[cfg(feature = "backend-napi")]
        impl napi::bindgen_prelude::ToNapiValue for $tick {
            unsafe fn to_napi_value(
                env: napi::sys::napi_env,
                val: Self,
            ) -> napi::Result<napi::sys::napi_value> {
                unsafe { crate::presented::presented_to_napi(env, &val.0) }
            }
        }

        #[cfg(feature = "backend-napi")]
        #[napi_derive::napi(async_iterator)]
        pub struct $name {
            inner: Shared<AsyncMutex<$rust_stream>>,
        }

        #[cfg(feature = "backend-napi")]
        #[napi_derive::napi]
        impl napi::bindgen_prelude::AsyncGenerator for $name {
            type Yield = $tick;
            type Next = ();
            type Return = ();

            fn next(
                &mut self,
                _value: Option<()>,
            ) -> impl std::future::Future<Output = napi::Result<Option<$tick>>> + Send + 'static
            {
                let inner = Shared::clone(&self.inner);
                async move {
                    use futures::StreamExt;
                    match inner.lock().await.next().await {
                        Some(Ok(item)) => {
                            crate::presented::shown(&item).map(|shown| Some($tick(shown.0)))
                        }
                        Some(Err(e)) => Err(err($ctx, e)),
                        None => Ok(None),
                    }
                }
            }
        }

        #[cfg(all(feature = "backend-wasm", not(feature = "backend-napi")))]
        #[wasm_bindgen::prelude::wasm_bindgen]
        pub struct $name {
            inner: Shared<AsyncMutex<$rust_stream>>,
        }

        #[cfg(all(feature = "backend-wasm", not(feature = "backend-napi")))]
        impl crate::js::ToJs for $name {
            fn to_js(self) -> std::result::Result<wasm_bindgen::JsValue, wasm_bindgen::JsValue> {
                Ok(self.into())
            }
        }

        #[cfg(all(feature = "backend-wasm", not(feature = "backend-napi")))]
        #[wasm_bindgen::prelude::wasm_bindgen]
        impl $name {
            #[allow(clippy::future_not_send)]
            pub async fn next(
                &self,
            ) -> std::result::Result<wasm_bindgen::JsValue, wasm_bindgen::JsValue> {
                use futures::StreamExt;
                let inner = Shared::clone(&self.inner);
                match inner.lock().await.next().await {
                    Some(Ok(item)) => {
                        let shown = crate::js::shown(&item)?;
                        Ok(iter_result(&crate::browser::value::to_js(&shown.0), false))
                    }
                    Some(Err(e)) => Err(err($ctx, e)),
                    None => Ok(iter_result(&wasm_bindgen::JsValue::UNDEFINED, true)),
                }
            }
        }
    };
}

stream_object!(
    DustLedgerEventStream,
    RustDustLedgerEventStream,
    DustLedgerEventRaw,
    "DustLedgerEventStream.next"
);
stream_object!(
    UnshieldedTxStream,
    RustUnshieldedTxStream,
    UnshieldedTxRaw,
    "UnshieldedTxStream.next"
);
stream_object!(
    ShieldedTxStream,
    RustShieldedTxStream,
    ShieldedTxRaw,
    "ShieldedTxStream.next"
);
stream_object!(
    BlockStream,
    RustBlockStream,
    BlockTickRaw,
    "BlockStream.next"
);
stream_object!(
    ContractActionStream,
    RustContractActionStream,
    ContractActionTickRaw,
    "ContractActionStream.next"
);
stream_object!(
    ZswapLedgerEventStream,
    RustZswapLedgerEventStream,
    ZswapLedgerEventRaw,
    "ZswapLedgerEventStream.next"
);
stream_object!(
    DustGenerationsStream,
    RustDustGenerationsStream,
    DustGenerationsTickRaw,
    "DustGenerationsStream.next"
);
stream_object!(
    DustNullifierStream,
    RustDustNullifierStream,
    DustNullifierMatchRaw,
    "DustNullifierStream.next"
);
stream_object!(
    ShieldedNullifierStream,
    RustShieldedNullifierStream,
    ShieldedNullifierMatchRaw,
    "ShieldedNullifierStream.next"
);

// ============================================================================
// Subscription factory functions
// ============================================================================

/// Open the `dustLedgerEvents` subscription. `start_id` resumes from
/// the given event id (exclusive) when set.
#[js_export]
pub async fn open_dust_ledger_event_subscription(
    indexer_http_url: String,
    start_id: Option<i64>,
) -> Result<DustLedgerEventStream> {
    let stream = subscribe_dust_ledger_events(&indexer_http_url, start_id)
        .await
        .map_err(|e| err("open_dust_ledger_event_subscription", e))?;
    Ok(DustLedgerEventStream {
        inner: Shared::new(AsyncMutex::new(stream)),
    })
}

/// Open the `unshieldedTransactions(address)` subscription.
#[js_export]
pub async fn open_unshielded_tx_subscription(
    indexer_http_url: String,
    address: String,
    start_id: Option<i64>,
) -> Result<UnshieldedTxStream> {
    let stream = subscribe_unshielded_transactions(&indexer_http_url, &address, start_id)
        .await
        .map_err(|e| err("open_unshielded_tx_subscription", e))?;
    Ok(UnshieldedTxStream {
        inner: Shared::new(AsyncMutex::new(stream)),
    })
}

/// Open the `shieldedTransactions(sessionId)` subscription.
#[js_export]
pub async fn open_shielded_tx_subscription(
    indexer_http_url: String,
    session_id: String,
    start_index: Option<i64>,
) -> Result<ShieldedTxStream> {
    let stream = subscribe_shielded_transactions(&indexer_http_url, &session_id, start_index)
        .await
        .map_err(|e| err("open_shielded_tx_subscription", e))?;
    Ok(ShieldedTxStream {
        inner: Shared::new(AsyncMutex::new(stream)),
    })
}

/// Open the `blocks` subscription. `start_hash` and `start_height`
/// are mutually exclusive — pass at most one.
#[js_export]
pub async fn open_block_subscription(
    indexer_http_url: String,
    start_hash: Option<String>,
    start_height: Option<i64>,
) -> Result<BlockStream> {
    let offset = match (start_hash, start_height) {
        (Some(_), Some(_)) => {
            return Err(crate::js::err(
                "open_block_subscription: pass at most one of start_hash / start_height",
            ));
        }
        (Some(h), None) => Some(RustBlockOffset::Hash(h)),
        (None, Some(n)) => Some(RustBlockOffset::Height(n)),
        (None, None) => None,
    };
    let stream = subscribe_blocks(&indexer_http_url, offset)
        .await
        .map_err(|e| err("open_block_subscription", e))?;
    Ok(BlockStream {
        inner: Shared::new(AsyncMutex::new(stream)),
    })
}

/// Open the `contractActions(address)` subscription. `start_block_hash`
/// and `start_block_height` are mutually exclusive.
#[js_export]
pub async fn open_contract_action_subscription(
    indexer_http_url: String,
    address: String,
    start_block_hash: Option<String>,
    start_block_height: Option<i64>,
) -> Result<ContractActionStream> {
    let offset = match (start_block_hash, start_block_height) {
        (None, None) => None,
        (Some(h), None) => Some(RustBlockOffset::Hash(h)),
        (None, Some(n)) => Some(RustBlockOffset::Height(n)),
        (Some(_), Some(_)) => {
            return Err(crate::js::err(
                "open_contract_action_subscription: pass at most one of start_block_hash / \
                 start_block_height",
            ));
        }
    };
    let stream = subscribe_contract_actions(&indexer_http_url, &address, offset)
        .await
        .map_err(|e| err("open_contract_action_subscription", e))?;
    Ok(ContractActionStream {
        inner: Shared::new(AsyncMutex::new(stream)),
    })
}

/// Open the `zswapLedgerEvents` subscription.
#[js_export]
pub async fn open_zswap_ledger_event_subscription(
    indexer_http_url: String,
    start_id: Option<i64>,
) -> Result<ZswapLedgerEventStream> {
    let stream = subscribe_zswap_ledger_events(&indexer_http_url, start_id)
        .await
        .map_err(|e| err("open_zswap_ledger_event_subscription", e))?;
    Ok(ZswapLedgerEventStream {
        inner: Shared::new(AsyncMutex::new(stream)),
    })
}

/// Open the `dustGenerations(dustAddress, blockHash, dtimeCutoffHeight)`
/// subscription. Serves a snapshot at `block_hash_hex` and completes;
/// re-subscribe at a newer block hash to advance.
#[js_export]
pub async fn open_dust_generations_subscription(
    indexer_http_url: String,
    dust_address_hex: String,
    block_hash_hex: String,
    dtime_cutoff_height: i64,
) -> Result<DustGenerationsStream> {
    let stream = subscribe_dust_generations(
        &indexer_http_url,
        &dust_address_hex,
        &block_hash_hex,
        dtime_cutoff_height,
    )
    .await
    .map_err(|e| err("open_dust_generations_subscription", e))?;
    Ok(DustGenerationsStream {
        inner: Shared::new(AsyncMutex::new(stream)),
    })
}

/// Open the `dustNullifierTransactions(prefixes)` subscription.
#[js_export]
pub async fn open_dust_nullifier_subscription(
    indexer_http_url: String,
    nullifier_prefixes_hex: Vec<String>,
    from_block: Option<i64>,
    to_block: Option<i64>,
) -> Result<DustNullifierStream> {
    let stream = subscribe_dust_nullifier_transactions(
        &indexer_http_url,
        &nullifier_prefixes_hex,
        from_block,
        to_block,
    )
    .await
    .map_err(|e| err("open_dust_nullifier_subscription", e))?;
    Ok(DustNullifierStream {
        inner: Shared::new(AsyncMutex::new(stream)),
    })
}

/// Open the `shieldedNullifierTransactions(prefixes)` subscription.
#[js_export]
pub async fn open_shielded_nullifier_subscription(
    indexer_http_url: String,
    nullifier_prefixes_hex: Vec<String>,
    from_block: Option<i64>,
    to_block: Option<i64>,
) -> Result<ShieldedNullifierStream> {
    let stream = subscribe_shielded_nullifier_transactions(
        &indexer_http_url,
        &nullifier_prefixes_hex,
        from_block,
        to_block,
    )
    .await
    .map_err(|e| err("open_shielded_nullifier_subscription", e))?;
    Ok(ShieldedNullifierStream {
        inner: Shared::new(AsyncMutex::new(stream)),
    })
}
