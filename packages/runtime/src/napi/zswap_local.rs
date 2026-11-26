//! Bindings for [`moonproof_runtime::CompactZswapLocalState`] +
//! [`moonproof_runtime::CompactZswapOutput`] — the per-circuit-execution
//! zswap view (caller's coin public key + emitted outputs +
//! consumed inputs).
//!
//! `CoinInfo` / `QualifiedCoinInfo` / `Recipient` come from the
//! upstream midnight crates and aren't directly NAPI-friendly; they
//! cross as tagged-serialize bytes. JS callers building zswap states
//! by hand are expected to fetch the bytes from the indexer or
//! synthesise them via the wallet bindings.

use moonproof_ledger::serialize::tagged_serialize;
use moonproof_runtime::types::CoinPublicKey as RtCoinPublicKey;
use moonproof_runtime::zswap_local as rt_zswap;
use napi::bindgen_prelude::*;
use napi_derive::napi;

// =====================================================================
// Wire records
// =====================================================================

/// One output the circuit emitted — coin info + recipient pair as
/// tagged-serialize bytes (same wire shape upstream midnight uses).
#[napi(object)]
pub struct CompactZswapOutput {
    pub coin_info_bytes: Uint8Array,
    pub recipient_bytes: Uint8Array,
}

impl CompactZswapOutput {
    pub(crate) fn from_rust(o: &rt_zswap::CompactZswapOutput) -> Result<Self> {
        Ok(Self {
            coin_info_bytes: ser(&o.coin_info, "CoinInfo")?,
            recipient_bytes: ser(&o.recipient, "Recipient")?,
        })
    }
}

/// Compact-runtime-side zswap local state. Mirrors the TS shape:
/// `{ coinPublicKey, currentIndex, inputs, outputs }`.
#[napi(object)]
pub struct CompactZswapLocalState {
    pub coin_public_key_bytes: Uint8Array,
    pub current_index: BigInt,
    pub inputs_bytes: Vec<Uint8Array>,
    pub outputs: Vec<CompactZswapOutput>,
}

impl CompactZswapLocalState {
    pub(crate) fn from_rust(s: &rt_zswap::CompactZswapLocalState) -> Result<Self> {
        let mut inputs_bytes = Vec::with_capacity(s.inputs.len());
        for input in &s.inputs {
            inputs_bytes.push(ser(input, "QualifiedCoinInfo")?);
        }
        let mut outputs = Vec::with_capacity(s.outputs.len());
        for output in &s.outputs {
            outputs.push(CompactZswapOutput::from_rust(output)?);
        }
        Ok(Self {
            coin_public_key_bytes: Uint8Array::from(s.coin_public_key.0.to_vec()),
            current_index: u64_to_bigint(s.current_index),
            inputs_bytes,
            outputs,
        })
    }
}

// =====================================================================
// Free functions
// =====================================================================

/// Empty zswap local state pinned to `coin_public_key_bytes` (32 raw
/// bytes). Mirrors `CompactZswapLocalState::empty(coin_public_key)`.
#[napi]
pub fn empty_compact_zswap_local_state(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "napi passes exported arguments by value"
    )]
    coin_public_key_bytes: Uint8Array,
) -> Result<CompactZswapLocalState> {
    if coin_public_key_bytes.len() != 32 {
        return Err(Error::from_reason(format!(
            "coin_public_key_bytes: expected 32 bytes, got {}",
            coin_public_key_bytes.len()
        )));
    }
    let mut cpk = [0u8; 32];
    cpk.copy_from_slice(&coin_public_key_bytes);
    let rs = rt_zswap::CompactZswapLocalState::empty(RtCoinPublicKey(cpk));
    CompactZswapLocalState::from_rust(&rs)
}

// =====================================================================
// Helpers
// =====================================================================

fn ser<T>(v: &T, what: &'static str) -> Result<Uint8Array>
where
    T: moonproof_ledger::serialize::Serializable + moonproof_ledger::serialize::Tagged,
{
    let mut out = Vec::new();
    tagged_serialize(v, &mut out)
        .map_err(|e| Error::from_reason(format!("{what} serialize: {e}")))?;
    Ok(Uint8Array::from(out))
}

fn u64_to_bigint(v: u64) -> BigInt {
    BigInt {
        sign_bit: false,
        words: vec![v],
    }
}
