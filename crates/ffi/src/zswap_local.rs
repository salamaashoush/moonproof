//! Bindings for [`moonproof_runtime::CompactZswapLocalState`] +
//! [`moonproof_runtime::CompactZswapOutput`] — the per-circuit-execution
//! zswap view.
//!
//! `CoinInfo` / `QualifiedCoinInfo` / `Recipient` come from the upstream
//! midnight crates and aren't directly UniFFI-friendly; they cross as
//! tagged-serialize bytes. Hosts building zswap states by hand fetch
//! the bytes from the indexer or synthesise them via the wallet
//! bindings (sdk-ffi).

use moonproof_ledger::coin_structure::coin::{
    Info as CoinInfo, QualifiedInfo as QualifiedCoinInfo,
};
use moonproof_ledger::coin_structure::transfer::Recipient;
use moonproof_ledger::serialize::{tagged_deserialize, tagged_serialize};
use moonproof_runtime::types::CoinPublicKey as RtCoinPublicKey;
use moonproof_runtime::zswap_local as rt_zswap;

use crate::error::RuntimeError;

// =====================================================================
// Wire records
// =====================================================================

/// One output a circuit emitted — coin info + recipient pair as
/// tagged-serialize bytes.
#[derive(Clone, uniffi::Record)]
pub struct CompactZswapOutput {
    pub coin_info_bytes: Vec<u8>,
    pub recipient_bytes: Vec<u8>,
}

impl CompactZswapOutput {
    pub fn from_rust(o: &rt_zswap::CompactZswapOutput) -> Result<Self, RuntimeError> {
        Ok(Self {
            coin_info_bytes: ser(&o.coin_info, "CoinInfo")?,
            recipient_bytes: ser(&o.recipient, "Recipient")?,
        })
    }

    pub fn into_rust(self) -> Result<rt_zswap::CompactZswapOutput, RuntimeError> {
        let coin_info: CoinInfo = de(&self.coin_info_bytes, "CoinInfo")?;
        let recipient: Recipient = de(&self.recipient_bytes, "Recipient")?;
        Ok(rt_zswap::CompactZswapOutput {
            coin_info,
            recipient,
        })
    }
}

/// Compact-runtime-side zswap local state.
#[derive(Clone, uniffi::Record)]
pub struct CompactZswapLocalState {
    pub coin_public_key_bytes: Vec<u8>,
    pub current_index: u64,
    pub inputs_bytes: Vec<Vec<u8>>,
    pub outputs: Vec<CompactZswapOutput>,
}

impl CompactZswapLocalState {
    pub fn from_rust(s: &rt_zswap::CompactZswapLocalState) -> Result<Self, RuntimeError> {
        let mut inputs_bytes = Vec::with_capacity(s.inputs.len());
        for input in &s.inputs {
            inputs_bytes.push(ser(input, "QualifiedCoinInfo")?);
        }
        let mut outputs = Vec::with_capacity(s.outputs.len());
        for output in &s.outputs {
            outputs.push(CompactZswapOutput::from_rust(output)?);
        }
        Ok(Self {
            coin_public_key_bytes: s.coin_public_key.0.to_vec(),
            current_index: s.current_index,
            inputs_bytes,
            outputs,
        })
    }

    pub fn into_rust(self) -> Result<rt_zswap::CompactZswapLocalState, RuntimeError> {
        if self.coin_public_key_bytes.len() != 32 {
            return Err(RuntimeError::runtime(format!(
                "CompactZswapLocalState.coin_public_key_bytes: expected 32 bytes, got {}",
                self.coin_public_key_bytes.len()
            )));
        }
        let mut cpk = [0u8; 32];
        cpk.copy_from_slice(&self.coin_public_key_bytes);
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
            current_index: self.current_index,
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
#[uniffi::export]
pub fn empty_compact_zswap_local_state(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    coin_public_key_bytes: Vec<u8>,
) -> Result<CompactZswapLocalState, RuntimeError> {
    if coin_public_key_bytes.len() != 32 {
        return Err(RuntimeError::runtime(format!(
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

fn ser<T>(v: &T, what: &'static str) -> Result<Vec<u8>, RuntimeError>
where
    T: moonproof_ledger::serialize::Serializable + moonproof_ledger::serialize::Tagged,
{
    let mut out = Vec::new();
    tagged_serialize(v, &mut out)
        .map_err(|e| RuntimeError::runtime(format!("{what} serialize: {e}")))?;
    Ok(out)
}

fn de<T>(bytes: &[u8], what: &'static str) -> Result<T, RuntimeError>
where
    T: moonproof_ledger::serialize::Deserializable + moonproof_ledger::serialize::Tagged,
{
    tagged_deserialize(&mut std::io::Cursor::new(bytes))
        .map_err(|e| RuntimeError::runtime(format!("{what} deserialize: {e}")))
}
