//! Runtime helpers consumed by the per-contract code that
//! `moonproof-codegen-rust` emits.
//!
//! Generated `<Name>Ledger` typed readers call into these helpers for
//! the on-chain → typed-value bridge.  Putting the heavy lifting here
//! keeps the emitted code small and stable across compactc bumps.

use midnight_coin_structure::contract::ContractAddress;
use midnight_onchain_runtime::state::StateValue;
use moonproof_runtime_ir::ir::{IntLit, TypeDescriptor};

use crate::error::{ContractRuntimeError, Result};
use crate::providers::ContractProviders;

/// Read a `Counter`-storage ledger field at `index` in the contract's
/// root state array.  Counter fields encode a single u64-bounded cell.
///
/// Errors:
/// - The contract is not deployed at `address`.
/// - The state's root isn't a `StateValue::Array` (shape mismatch
///   against the IR's `constructor.initial-state` skeleton).
/// - The cell at `index` doesn't decode as a `Uint<0..u64::MAX>`.
pub async fn read_counter_field(
    providers: &ContractProviders,
    address: &ContractAddress,
    index: usize,
) -> Result<u64> {
    let state = providers
        .public_data
        .query_contract_state(address, None)
        .await?
        .ok_or_else(|| {
            ContractRuntimeError::NotFound(format!(
                "no contract deployed at {}",
                crate::state::contract_address_to_hex(address),
            ))
        })?;
    let arr = match state.data.get_ref() {
        StateValue::Array(a) => a,
        other => {
            return Err(ContractRuntimeError::Provider {
                provider: "codegen_support",
                message: format!("expected ledger root to be StateValue::Array, got {other:?}"),
            });
        }
    };
    let cell = arr
        .get(index)
        .ok_or_else(|| ContractRuntimeError::Provider {
            provider: "codegen_support",
            message: format!(
                "ledger field index {index} out of range (state has {} elements)",
                arr.len()
            ),
        })?;
    let av = match cell {
        StateValue::Cell(sp) => &**sp,
        other => {
            return Err(ContractRuntimeError::Provider {
                provider: "codegen_support",
                message: format!("expected Counter cell at index {index}, got {other:?}"),
            });
        }
    };
    let descriptor = TypeDescriptor::Uint {
        maxval: IntLit::from_u128(u128::from(u64::MAX)),
        alignment_bytes: None,
    };
    let decoded =
        crate::ir::descriptor::decode_aligned_value_full(&descriptor, av).map_err(|e| {
            ContractRuntimeError::Provider {
                provider: "codegen_support",
                message: format!("decoding Counter cell: {e}"),
            }
        })?;
    if let Some(n) = decoded.as_u64() {
        return Ok(n);
    }
    if let Some(s) = decoded.as_str() {
        if let Ok(n) = s.parse::<u64>() {
            return Ok(n);
        }
    }
    Err(ContractRuntimeError::Provider {
        provider: "codegen_support",
        message: format!("Counter cell decoded to non-u64 JSON: {decoded}"),
    })
}
