//! [`MintExecutable`] — Rust-native `ContractExecutable` impl for
//! the mint fixture under `crates/test-fixtures/contracts/mint/`.
//!
//! The mint contract exposes a single `mint(domainSep, value, nonce,
//! recipient)` circuit that emits a fresh shielded coin of size
//! `value`, color
//! [`tokenType(domainSep, kernel.self())`](midnight_coin_structure::contract::ContractAddress::custom_shielded_token_type),
//! and assigns it to `recipient` (a `ZswapCoinPublicKey`). Compact
//! source lives at
//! `crates/test-fixtures/contracts/mint/mint.compact`.
//!
//! # Why this contract exists
//!
//! `CounterExecutable` proves the deploy-and-call pipeline works
//! end-to-end against a circuit that emits no zswap coins. `MintExecutable`
//! is the next step: a circuit that emits one shielded `Output` into
//! the wallet's view via `kernel.mintShielded` + `createZswapOutput`.
//! That output flows through the call-tx pipeline as a
//! [`CompactZswapLocalState`] entry that
//! [`crate::utils::zswap_utils::zswap_state_to_offer`] then translates
//! into a ledger-typed `Offer<ProofPreimage>` attached to the
//! transaction at segment 0.
//!
//! Once a mint tx lands InBlock, the recipient wallet sees the new
//! coin and can spend it via the existing shielded-transfer pipeline —
//! that's how the moonproof test stack bootstraps shielded balance on
//! a fresh harness without depending on a privileged genesis-mint
//! pathway.
//!
//! # VM op sequence
//!
//! Hand-written to match what `compactc` emits in
//! `mint.compact`'s `_mint_0` body. The sequence is the concatenation
//! of three kernel calls:
//!
//! 1. [`kernel_self!`] — read the deployed contract address. The
//!    `tokenType` derivation needs it, and the off-chain side
//!    of this executable consumes the value via `popeq_read_results`
//!    when the call is translated from `ResultModeGather` →
//!    `ResultModeVerify` for proving.
//! 2. [`kernel_mint!`] — record the `(domain_sep, value)` mint event
//!    into `effects.shielded_mints`. If a previous call in the same
//!    segment already minted under this `domain_sep`, the value is
//!    accumulated; otherwise a fresh entry is inserted.
//! 3. [`kernel_claim_zswap_coin_spend!`] — record the new coin's
//!    commitment into `effects.claimed_shielded_spends`. This is what
//!    binds the public-transcript-side mint event to the `Output`
//!    that lives in the offer.
//!
//! Recipient = User: the contract's `mintShieldedToken` helper
//! special-cases the "minting to self" path with an extra
//! `kernel_claim_zswap_coin_receive!` block; we only ever call this
//! contract with a user recipient (genesis wallet's coin public key),
//! so that branch is never emitted. If a future contract wants the
//! self-mint path, fork this executable and add the conditional Q4.

use async_trait::async_trait;

use midnight_base_crypto::fab::AlignedValue;
use midnight_base_crypto::hash::HashOutput;
use midnight_coin_structure::coin::{
    Info as CoinInfo, Nonce, PublicKey as LedgerCoinPublicKey, ShieldedTokenType,
};
use midnight_coin_structure::transfer::Recipient;
use midnight_onchain_runtime::context::QueryContext;
use midnight_onchain_runtime::cost_model::INITIAL_COST_MODEL;
use midnight_onchain_runtime::ops::{Key, Op};
use midnight_onchain_runtime::program_fragments::{
    kernel_claim_zswap_coin_spend, kernel_mint, kernel_self,
};
use midnight_onchain_runtime::result_mode::{GatherEvent, ResultModeGather};
use midnight_onchain_runtime::state::{
    ContractMaintenanceAuthority, ContractOperation, ContractState, EntryPointBuf, StateValue,
};
use midnight_storage::arena::Sp;
use midnight_storage::db::InMemoryDB;
use midnight_storage::storage::HashMap as StorageHashMap;

use crate::error::{ContractRuntimeError, Result};
use crate::executable::{
    CircuitCallContext, ConstructorContext, ContractExecutable, ExecuteCircuitResult,
    InitializeResult,
};
use crate::types::{CircuitId, CoinPublicKey, VerifierKey};
use crate::utils::zswap_utils::{CompactZswapLocalState, CompactZswapOutput};

/// Circuit id the mint fixture exports.
const MINT_CIRCUIT: &str = "mint";

/// The mint contract's provable circuit id as an owned [`CircuitId`].
#[must_use]
pub fn mint_circuit_id() -> CircuitId {
    CircuitId::new(MINT_CIRCUIT)
}

/// Concrete Rust [`ContractExecutable`] for the mint fixture.
///
/// Mirrors [`super::counter::CounterExecutable`]'s shape: a thin
/// wrapper around an optional embedded verifier key. Stateless
/// (`PrivateState = ()`) and constructor-arg-less (`ConstructorArgs =
/// ()`).
#[derive(Debug, Clone, Default)]
pub struct MintExecutable {
    embedded_vk: Option<VerifierKey>,
}

impl MintExecutable {
    #[must_use]
    pub fn new() -> Self {
        Self { embedded_vk: None }
    }

    #[must_use]
    pub fn with_verifier_key(vk: VerifierKey) -> Self {
        Self {
            embedded_vk: Some(vk),
        }
    }
}

/// Typed mint-call arguments — sugar so callers can pass real
/// values rather than raw [`AlignedValue`]s. The trait method takes
/// `Vec<AlignedValue>` to keep [`ContractExecutable`] object-safe;
/// [`MintArgs::to_aligned_values`] does the encoding for callers
/// that have a typed handle on the executable.
#[derive(Debug, Clone, Copy)]
pub struct MintArgs {
    pub domain_sep: HashOutput,
    pub value: u64,
    pub nonce: HashOutput,
    pub recipient: CoinPublicKey,
}

impl MintArgs {
    /// Encode the mint arguments as the four [`AlignedValue`]s the
    /// circuit's input encoding expects, in source-declaration order:
    /// `[domain_sep, value, nonce, recipient]`.
    #[must_use]
    pub fn to_aligned_values(self) -> Vec<AlignedValue> {
        vec![
            AlignedValue::from(self.domain_sep),
            AlignedValue::from(self.value),
            AlignedValue::from(self.nonce),
            AlignedValue::from(HashOutput(self.recipient.0)),
        ]
    }
}

/// Build the mint contract's initial [`ContractState`] skeleton —
/// matches `compactc`'s `mint.compact` `initialState` output: an
/// empty `Array`, the `mint` operation registered (with our embedded
/// VK if we have one), and the default maintenance authority.
fn initial_contract_state_skeleton(embedded_vk: Option<&VerifierKey>) -> ContractState<InMemoryDB> {
    let array = StateValue::Array(midnight_storage::storage::Array::from(Vec::<
        StateValue<InMemoryDB>,
    >::new()));
    let entry: EntryPointBuf = MINT_CIRCUIT.as_bytes().into();
    let op = match embedded_vk {
        Some(vk) => {
            let parsed: midnight_transient_crypto::proofs::VerifierKey =
                midnight_serialize::tagged_deserialize(&mut vk.as_bytes()).unwrap_or_else(|e| {
                    panic!(
                        "embedded verifier key failed to tagged_deserialize — \
                         fixture is corrupted or compiler version drifted: {e}",
                    )
                });
            ContractOperation::new(Some(parsed))
        }
        None => ContractOperation::new(None),
    };
    ContractState::<InMemoryDB>::new(
        array,
        StorageHashMap::new().insert(entry, op),
        ContractMaintenanceAuthority::default(),
    )
}

/// Decode the four-arg input tuple `[domain_sep, value, nonce,
/// recipient_cpk]` into typed Rust values. Errors loudly when the
/// argument count is off — the caller passed something other than
/// what the Compact source declares.
fn decode_args(args: &[AlignedValue]) -> Result<(HashOutput, u64, HashOutput, CoinPublicKey)> {
    if args.len() != 4 {
        return Err(ContractRuntimeError::Provider {
            provider: "MintExecutable",
            message: format!(
                "mint takes 4 arguments (domain_sep, value, nonce, recipient), got {}",
                args.len()
            ),
        });
    }
    let domain_sep = aligned_value_to_hash_output(&args[0], "domain_sep")?;
    let value = aligned_value_to_u64(&args[1], "value")?;
    let nonce = aligned_value_to_hash_output(&args[2], "nonce")?;
    let recipient = aligned_value_to_hash_output(&args[3], "recipient")?;
    Ok((domain_sep, value, nonce, CoinPublicKey(recipient.0)))
}

fn aligned_value_to_hash_output(value: &AlignedValue, name: &'static str) -> Result<HashOutput> {
    if value.value.0.len() != 1 {
        return Err(ContractRuntimeError::Provider {
            provider: "MintExecutable",
            message: format!(
                "argument '{name}' must be a single 32-byte value, got {} atoms",
                value.value.0.len()
            ),
        });
    }
    HashOutput::try_from(&value.value.0[0]).map_err(|e| ContractRuntimeError::Provider {
        provider: "MintExecutable",
        message: format!("argument '{name}' is not a 32-byte hash: {e:?}"),
    })
}

fn aligned_value_to_u64(value: &AlignedValue, name: &'static str) -> Result<u64> {
    if value.value.0.len() != 1 {
        return Err(ContractRuntimeError::Provider {
            provider: "MintExecutable",
            message: format!(
                "argument '{name}' must be a single u64-sized value, got {} atoms",
                value.value.0.len()
            ),
        });
    }
    u64::try_from(&value.value.0[0]).map_err(|e| ContractRuntimeError::Provider {
        provider: "MintExecutable",
        message: format!("argument '{name}' is not a u64: {e:?}"),
    })
}

/// Build the full VM op sequence the `mint` circuit emits, with all
/// dynamic values (domain_sep, value, coin_commitment) embedded as
/// `Cell` push immediates. Mirrors what `mint.compact`'s `_mint_0`
/// emits in JS — the three kernel macro fragments concatenated.
fn mint_ops(
    domain_sep: &HashOutput,
    value: u64,
    coin_commitment: &HashOutput,
) -> Vec<Op<ResultModeGather, InMemoryDB>> {
    let domain_sep_av = AlignedValue::from(*domain_sep);
    let value_av = AlignedValue::from(value);
    let cm_av = AlignedValue::from(*coin_commitment);

    let mut ops: Vec<Op<ResultModeGather, InMemoryDB>> = Vec::new();
    ops.extend(kernel_self!((), ()));
    ops.extend(kernel_mint!((), (), domain_sep_av, value_av));
    ops.extend(kernel_claim_zswap_coin_spend!((), (), cm_av));
    ops
}

/// Run a gather-mode query against a [`QueryContext`]. Same shape as
/// the counter executable's `run_gather` helper; surfaces the
/// transcript rejection as a [`ContractRuntimeError::CircuitExecution`]
/// so callers don't have to peek into the runtime's error type.
fn run_gather(
    context: &QueryContext<InMemoryDB>,
    ops: &[Op<ResultModeGather, InMemoryDB>],
) -> Result<midnight_onchain_runtime::context::QueryResults<ResultModeGather, InMemoryDB>> {
    context
        .query::<ResultModeGather>(ops, None, &INITIAL_COST_MODEL)
        .map_err(|e| ContractRuntimeError::CircuitExecution(format!("{e:?}")))
}

/// Pull the AlignedValue read results out of a gather-mode query's
/// events. Each `Op::Popeq` we ran fires one [`GatherEvent::Read`] —
/// the verify-mode translation in
/// [`crate::utils::ledger_utils::build_contract_call_prototype`] will
/// consume them in order.
fn gather_popeq_read_results(
    results: &midnight_onchain_runtime::context::QueryResults<ResultModeGather, InMemoryDB>,
) -> Vec<AlignedValue> {
    results
        .events
        .iter()
        .filter_map(|e| match e {
            GatherEvent::Read(av) => Some(av.clone()),
            GatherEvent::Log(_) => None,
        })
        .collect()
}

#[async_trait]
impl ContractExecutable for MintExecutable {
    type PrivateState = ();
    type ConstructorArgs = ();

    fn provable_circuit_ids(&self) -> Vec<CircuitId> {
        vec![mint_circuit_id()]
    }

    fn embedded_verifier_key(&self, circuit_id: &CircuitId) -> Option<VerifierKey> {
        if circuit_id.as_str() == MINT_CIRCUIT {
            self.embedded_vk.clone()
        } else {
            None
        }
    }

    async fn initialize(
        &self,
        ctx: ConstructorContext<Self::PrivateState>,
        _args: Self::ConstructorArgs,
    ) -> Result<InitializeResult<Self::PrivateState>> {
        // The compact-runtime mint constructor emits no VM ops — it
        // just installs an empty `Array` as the initial data and
        // registers the `mint` operation. Mirrors what `mint.compact`
        // produces for `initialState()`. So we don't need to call
        // `run_gather` at all; the skeleton already is the post-
        // constructor state.
        let post_state = initial_contract_state_skeleton(self.embedded_vk.as_ref());
        Ok(InitializeResult {
            initial_contract_state: post_state,
            initial_private_state: (),
            initial_zswap_local_state: CompactZswapLocalState::empty(ctx.coin_public_key),
        })
    }

    async fn execute_circuit(
        &self,
        circuit_id: &CircuitId,
        ctx: CircuitCallContext<Self::PrivateState>,
        args: Vec<AlignedValue>,
    ) -> Result<ExecuteCircuitResult<Self::PrivateState, serde_json::Value>> {
        if circuit_id.as_str() != MINT_CIRCUIT {
            return Err(ContractRuntimeError::Provider {
                provider: "MintExecutable",
                message: format!(
                    "unknown circuit '{}' — mint exports only 'mint'",
                    circuit_id.as_str()
                ),
            });
        }

        let (domain_sep, value, nonce_bytes, recipient_cpk) = decode_args(&args)?;

        // Off-chain crypto: derive the coin's color, build the coin
        // info, and compute the commitment that the on-chain
        // `claimZswapCoinSpend` step embeds.
        let color: ShieldedTokenType = ctx.contract_address.custom_shielded_token_type(domain_sep);
        let coin_info = CoinInfo {
            nonce: Nonce(nonce_bytes),
            type_: color,
            value: u128::from(value),
        };
        let recipient_pk = LedgerCoinPublicKey(HashOutput(recipient_cpk.0));
        let recipient = Recipient::User(recipient_pk);
        let commitment = coin_info.commitment(&recipient);

        // Build the public-transcript op sequence and run it through
        // the gather-mode VM so we can capture the popeq read result
        // (the contract address) and the post-execution state.
        let ops = mint_ops(&domain_sep, value, &commitment.0);
        let query_ctx = QueryContext::new(ctx.contract_state.data.clone(), ctx.contract_address);
        let result = run_gather(&query_ctx, &ops)?;
        let popeq_read_results = gather_popeq_read_results(&result);

        // Replace the contract's data with the post-execution state.
        // The mint circuit doesn't write to the contract's user-side
        // state slots (only to the kernel-side effects), so the
        // "data" is unchanged in the strict sense — but we read from
        // the QueryResults to keep the executable consistent with
        // counter.rs and to surface any VM-side state changes a
        // future variant might introduce.
        let mut post_state = ctx.contract_state.clone();
        post_state.data = result.context.state.clone();

        // Build the compact-runtime zswap state with one new output:
        // the freshly minted coin, addressed to `recipient`. The
        // call-tx pipeline reads this state and translates it into a
        // ledger-typed `Offer<ProofPreimage>` via
        // `zswap_state_to_offer`.
        let zswap_state = CompactZswapLocalState {
            coin_public_key: ctx.coin_public_key,
            current_index: 1,
            inputs: Vec::new(),
            outputs: vec![CompactZswapOutput {
                coin_info,
                recipient,
            }],
        };

        // The aligned-value input encoding the JS emits: concat of
        // the four typed args in source order. The verifier key
        // computes its own commitment from this; mismatch fails
        // proof verification.
        let input = AlignedValue::concat(
            args.iter()
                .collect::<Vec<&AlignedValue>>()
                .as_slice()
                .iter()
                .copied(),
        );

        Ok(ExecuteCircuitResult {
            next_contract_state: post_state,
            next_private_state: (),
            next_zswap_local_state: zswap_state,
            input,
            // Mint circuits return `[]` (unit) — encode as the empty
            // aligned value, matching what
            // `partialProofData.output = { value: [], alignment: [] }`
            // produces in the JS.
            output: AlignedValue::concat(std::iter::empty::<&AlignedValue>()),
            result: serde_json::Value::Null,
            public_transcript: ops,
            // The JS `_createZswapOutput_0` host call appends one
            // empty private-transcript output per emitted coin — see
            // `_createZswapOutput_0` in `mint/contract/index.js`.
            private_transcript_outputs: vec![AlignedValue::concat(
                std::iter::empty::<&AlignedValue>(),
            )],
            popeq_read_results,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use midnight_base_crypto::signatures::SigningKey;
    use midnight_base_crypto::time::Timestamp;
    use midnight_coin_structure::contract::ContractAddress;
    use midnight_ledger::structure::INITIAL_PARAMETERS;

    fn dummy_signing_key() -> SigningKey {
        SigningKey::from_bytes(&[0x42u8; 32]).expect("32 bytes parse")
    }

    fn dummy_ctor_context() -> ConstructorContext<()> {
        ConstructorContext {
            initial_private_state: (),
            initial_zswap_local_state: CompactZswapLocalState::empty(CoinPublicKey([0u8; 32])),
            coin_public_key: CoinPublicKey([0u8; 32]),
            signing_key: dummy_signing_key(),
        }
    }

    fn dummy_call_context(contract_state: ContractState<InMemoryDB>) -> CircuitCallContext<()> {
        CircuitCallContext {
            contract_address: ContractAddress(HashOutput([0x77u8; 32])),
            contract_state,
            private_state: (),
            ledger_parameters: INITIAL_PARAMETERS.clone(),
            coin_public_key: CoinPublicKey([0xAA; 32]),
            tblock: Timestamp::from_secs(0),
        }
    }

    fn sample_mint_args() -> MintArgs {
        MintArgs {
            domain_sep: HashOutput([0x11; 32]),
            value: 1_000,
            nonce: HashOutput([0x22; 32]),
            recipient: CoinPublicKey([0x33; 32]),
        }
    }

    #[test]
    fn provable_circuit_ids_lists_mint_only() {
        let m = MintExecutable::new();
        let ids = m.provable_circuit_ids();
        assert_eq!(ids.len(), 1);
        assert_eq!(ids[0].as_str(), "mint");
    }

    #[test]
    fn embedded_verifier_key_returns_none_for_unknown_circuit() {
        let m = MintExecutable::with_verifier_key(VerifierKey::new(vec![0u8; 32]));
        assert!(m.embedded_verifier_key(&CircuitId::new("other")).is_none());
    }

    #[tokio::test]
    async fn initialize_produces_well_formed_skeleton() {
        let m = MintExecutable::new();
        let init = m.initialize(dummy_ctor_context(), ()).await.unwrap();
        // Round-trip the initial state through tagged_serialize — if
        // the skeleton's shape is wrong this errors.
        let mut bytes = Vec::new();
        midnight_serialize::tagged_serialize(&init.initial_contract_state, &mut bytes)
            .expect("initial mint contract state must be tagged-serializable");
        assert!(!bytes.is_empty());
    }

    #[tokio::test]
    async fn initialize_registers_mint_operation() {
        let m = MintExecutable::new();
        let init = m.initialize(dummy_ctor_context(), ()).await.unwrap();
        let entry: EntryPointBuf = MINT_CIRCUIT.as_bytes().into();
        assert!(init.initial_contract_state.operations.get(&entry).is_some());
    }

    #[tokio::test]
    async fn execute_mint_rejects_unknown_circuit_id() {
        let m = MintExecutable::new();
        let init = m.initialize(dummy_ctor_context(), ()).await.unwrap();
        let err = m
            .execute_circuit(
                &CircuitId::new("unknown"),
                dummy_call_context(init.initial_contract_state),
                sample_mint_args().to_aligned_values(),
            )
            .await
            .unwrap_err();
        assert!(format!("{err}").contains("unknown circuit"));
    }

    #[tokio::test]
    async fn execute_mint_rejects_wrong_arg_count() {
        let m = MintExecutable::new();
        let init = m.initialize(dummy_ctor_context(), ()).await.unwrap();
        let err = m
            .execute_circuit(
                &mint_circuit_id(),
                dummy_call_context(init.initial_contract_state),
                vec![AlignedValue::from(0u8)],
            )
            .await
            .unwrap_err();
        assert!(format!("{err}").contains("4 arguments"));
    }

    #[tokio::test]
    async fn execute_mint_emits_one_zswap_output_to_recipient() {
        let m = MintExecutable::new();
        let init = m.initialize(dummy_ctor_context(), ()).await.unwrap();
        let args = sample_mint_args();
        let result = m
            .execute_circuit(
                &mint_circuit_id(),
                dummy_call_context(init.initial_contract_state.clone()),
                args.to_aligned_values(),
            )
            .await
            .unwrap();

        // One output, addressed to a User recipient with the cpk we
        // passed in.
        assert_eq!(result.next_zswap_local_state.outputs.len(), 1);
        match &result.next_zswap_local_state.outputs[0].recipient {
            Recipient::User(pk) => {
                assert_eq!(pk.0 .0, args.recipient.0);
            }
            Recipient::Contract(_) => panic!("mint emits to user recipients, not contracts"),
        }
        assert_eq!(
            u128::from(args.value),
            result.next_zswap_local_state.outputs[0].coin_info.value
        );
    }

    #[tokio::test]
    async fn execute_mint_uses_per_contract_token_color() {
        // Two distinct contract addresses produce two distinct
        // tokenType colors for the same domain_sep — that's the
        // load-bearing property of `tokenType(domain_sep, kernel.self())`.
        let m = MintExecutable::new();
        let init = m.initialize(dummy_ctor_context(), ()).await.unwrap();
        let args = sample_mint_args();

        let mut ctx_a = dummy_call_context(init.initial_contract_state.clone());
        ctx_a.contract_address = ContractAddress(HashOutput([0xA1; 32]));
        let result_a = m
            .execute_circuit(&mint_circuit_id(), ctx_a, args.to_aligned_values())
            .await
            .unwrap();

        let mut ctx_b = dummy_call_context(init.initial_contract_state);
        ctx_b.contract_address = ContractAddress(HashOutput([0xB2; 32]));
        let result_b = m
            .execute_circuit(&mint_circuit_id(), ctx_b, args.to_aligned_values())
            .await
            .unwrap();

        let color_a = result_a.next_zswap_local_state.outputs[0].coin_info.type_;
        let color_b = result_b.next_zswap_local_state.outputs[0].coin_info.type_;
        assert_ne!(
            color_a.0, color_b.0,
            "tokenType must be per-contract-address — different addresses → different colors"
        );
    }

    #[tokio::test]
    async fn execute_mint_captures_one_popeq_read_result() {
        let m = MintExecutable::new();
        let init = m.initialize(dummy_ctor_context(), ()).await.unwrap();
        let result = m
            .execute_circuit(
                &mint_circuit_id(),
                dummy_call_context(init.initial_contract_state),
                sample_mint_args().to_aligned_values(),
            )
            .await
            .unwrap();
        // Exactly one popeq fires (the kernel.self read) — the
        // public transcript partitioner consumes this when
        // translating gather → verify mode.
        assert_eq!(result.popeq_read_results.len(), 1);
    }

    #[test]
    fn mint_args_to_aligned_values_emits_four_values_in_declaration_order() {
        let args = sample_mint_args();
        let avs = args.to_aligned_values();
        assert_eq!(avs.len(), 4);
        // Round-trip the first arg back to a HashOutput — it must be
        // the domain_sep we put in.
        let domain_sep_back =
            aligned_value_to_hash_output(&avs[0], "domain_sep").expect("first arg decodes");
        assert_eq!(domain_sep_back.0, args.domain_sep.0);
    }
}
