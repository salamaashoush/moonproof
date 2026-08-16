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

use moonproof_ledger::coin_structure::coin::{Info as CoinInfo, QualifiedInfo as QualifiedCoinInfo};
use moonproof_ledger::coin_structure::transfer::Recipient;
use moonproof_ledger::serialize::{tagged_deserialize, tagged_serialize};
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
    pub(crate) fn from_rust(o: rt_zswap::CompactZswapOutput) -> Result<Self> {
        Ok(Self {
            coin_info_bytes: ser(&o.coin_info, "CoinInfo")?,
            recipient_bytes: ser(&o.recipient, "Recipient")?,
        })
    }

    pub(crate) fn into_rust(self) -> Result<rt_zswap::CompactZswapOutput> {
        let coin_info: CoinInfo = de(&self.coin_info_bytes, "CoinInfo")?;
        let recipient: Recipient = de(&self.recipient_bytes, "Recipient")?;
        Ok(rt_zswap::CompactZswapOutput {
            coin_info,
            recipient,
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
    pub(crate) fn from_rust(s: rt_zswap::CompactZswapLocalState) -> Result<Self> {
        let mut inputs_bytes = Vec::with_capacity(s.inputs.len());
        for input in &s.inputs {
            inputs_bytes.push(ser(input, "QualifiedCoinInfo")?);
        }
        let mut outputs = Vec::with_capacity(s.outputs.len());
        for output in s.outputs {
            outputs.push(CompactZswapOutput::from_rust(output)?);
        }
        Ok(Self {
            coin_public_key_bytes: Uint8Array::from(s.coin_public_key.0.to_vec()),
            current_index: u64_to_bigint(s.current_index),
            inputs_bytes,
            outputs,
        })
    }

    pub(crate) fn into_rust(self) -> Result<rt_zswap::CompactZswapLocalState> {
        if self.coin_public_key_bytes.len() != 32 {
            return Err(Error::from_reason(format!(
                "CompactZswapLocalState.coin_public_key_bytes: expected 32 bytes, got {}",
                self.coin_public_key_bytes.len()
            )));
        }
        let mut cpk = [0u8; 32];
        cpk.copy_from_slice(&self.coin_public_key_bytes);
        let current_index = bigint_to_u64(self.current_index)?;
        let mut inputs = Vec::with_capacity(self.inputs_bytes.len());
        for bytes in &self.inputs_bytes {
            let q: QualifiedCoinInfo = de(bytes, "QualifiedCoinInfo")?;
            inputs.push(q);
        }
        let mut outputs = Vec::with_capacity(self.outputs.len());
        for o in self.outputs {
            outputs.push(o.into_rust()?);
        }
        Ok(rt_zswap::CompactZswapLocalState {
            coin_public_key: RtCoinPublicKey(cpk),
            current_index,
            inputs,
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
    CompactZswapLocalState::from_rust(rs)
}

// =====================================================================
// Helpers
// =====================================================================

fn ser<T>(v: &T, what: &'static str) -> Result<Uint8Array>
where
    T: moonproof_ledger::serialize::Serializable + moonproof_ledger::serialize::Tagged,
{
    let mut out = Vec::new();
    tagged_serialize(v, &mut out).map_err(|e| Error::from_reason(format!("{what} serialize: {e}")))?;
    Ok(Uint8Array::from(out))
}

fn de<T>(bytes: &[u8], what: &'static str) -> Result<T>
where
    T: moonproof_ledger::serialize::Deserializable + moonproof_ledger::serialize::Tagged,
{
    tagged_deserialize(&mut std::io::Cursor::new(bytes))
        .map_err(|e| Error::from_reason(format!("{what} deserialize: {e}")))
}

fn u64_to_bigint(v: u64) -> BigInt {
    BigInt {
        sign_bit: false,
        words: vec![v],
    }
}

fn bigint_to_u64(b: BigInt) -> Result<u64> {
    if b.sign_bit {
        return Err(Error::from_reason("expected non-negative u64".to_owned()));
    }
    if b.words.len() > 1 && b.words[1] != 0 {
        return Err(Error::from_reason("u64 overflow".to_owned()));
    }
    Ok(*b.words.first().unwrap_or(&0))
}
