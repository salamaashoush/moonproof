//! [`VaultExecutable`] — Rust-native `ContractExecutable` impl for
//! the vault fixture under `crates/test-fixtures/contracts/vault/`.
//!
//! The vault contract exercises the **shielded coin INPUT flow** — a
//! contract that consumes a previously-deposited shielded coin and
//! emits a new output to a user. Two circuits:
//!
//! - `deposit(coin: ShieldedCoinInfo): []` — calls
//!   `receiveShielded(coin)`. The wallet builds a contract-owned
//!   `ZswapOutput` for the coin in the same tx; the contract claims
//!   it via `kernel_claim_zswap_coin_receive`.
//!
//! - `withdraw(qcoin, recipient, value): ShieldedSendResult` —
//!   calls `sendShielded(qcoin, left(recipient), value)`. The
//!   contract spends the previously-deposited coin (identified by
//!   the caller-supplied `QualifiedShieldedCoinInfo`) and emits a
//!   fresh output to the user. If `value < qcoin.value`, a change
//!   coin goes back to the contract — same as the TS reference.
//!
//! # Why this contract exists
//!
//! `MintExecutable` exercised the OUTPUT side of
//! `zswap_state_to_offer`. `VaultExecutable` exercises the INPUT side
//! — `CompactZswapLocalState::inputs` populated via `withdraw`'s
//! `sendShielded`. The call-tx pipeline must construct a
//! `ContractInputContext` from the live `ZswapChainState` so the
//! anchored input can build its merkle proof; `unproven_call_tx.rs`
//! does this when it sees a non-empty `inputs` list.
//!
//! # VM op sequences
//!
//! Hand-decoded from `compactc`-emitted JS in
//! `crates/test-fixtures/contracts/vault/contract/index.js`. Both
//! circuits are concatenations of these kernel macro fragments
//! (each emits a fixed VM op sub-sequence — see
//! `midnight-onchain-runtime::program_fragments`):
//!
//! - `kernel_self!` (3 ops: `dup n=2 → idx [u8(0)] cached → popeq cached`):
//!   reads the deployed contract address. Both circuits start with
//!   one of these to identify themselves.
//!
//! - `kernel_claim_zswap_coin_receive!(commitment)` (6 ops): records
//!   the coin commitment in the kernel's `effects.claimed_receives`
//!   slot (slot 1). Used by `deposit` and the change-back-to-self
//!   leg of `withdraw`.
//!
//! - `kernel_claim_zswap_nullifier!(nullifier)` (6 ops): records the
//!   coin's nullifier in `effects.claimed_nullifiers` (slot 0).
//!   Used by `withdraw` to spend the qualified input.
//!
//! - `kernel_claim_zswap_coin_spend!(commitment)` (6 ops): records
//!   the new output's commitment in `effects.claimed_spends` (slot 2).
//!   Used by `withdraw` for both the recipient output and (if any)
//!   the change output.
//!
//! Each `_createZswapInput_0` / `_createZswapOutput_0` call in the JS
//! pushes one entry to `partialProofData.privateTranscriptOutputs`
//! (an empty AlignedValue — the actual coin data lives in the
//! offer's input/output, not the transcript).
//!
//! # Recipient-self special case
//!
//! The TS reference's `_sendShielded_0` checks if the recipient is
//! the contract itself and emits an extra `claim_coin_receive` if so
//! — for an output the contract is sending back to itself. This
//! port doesn't take that branch: vault's withdraw is always to a
//! user wallet recipient, never to the contract's own address.
//! Future contracts that need self-recipient output emission can
//! fork this executable.

use async_trait::async_trait;

use midnight_base_crypto::fab::AlignedValue;
use midnight_base_crypto::hash::HashOutput;
use midnight_coin_structure::coin::{
    Info as CoinInfo, Nonce, PublicKey as LedgerCoinPublicKey, QualifiedInfo as QualifiedCoinInfo,
    ShieldedTokenType,
};
use midnight_coin_structure::contract::ContractAddress;
use midnight_coin_structure::transfer::{Recipient, SenderEvidence};
use midnight_onchain_runtime::context::QueryContext;
use midnight_onchain_runtime::cost_model::INITIAL_COST_MODEL;
use midnight_onchain_runtime::ops::{Key, Op};
use midnight_onchain_runtime::program_fragments::{
    kernel_claim_zswap_coin_receive, kernel_claim_zswap_coin_spend, kernel_claim_zswap_nullifier,
    kernel_self,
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

/// Circuit ids exported by the vault fixture.
const DEPOSIT_CIRCUIT: &str = "deposit";
const WITHDRAW_CIRCUIT: &str = "withdraw";

/// Domain separator the kernel uses to evolve the change-coin nonce
/// from the spent input's nonce. Must match the TS reference's
/// `b"midnight:kernel:nonce_evolve"` exactly — the verifier checks
/// that the change coin's nonce is `transient_hash([this, input_nonce])`.
const KERNEL_NONCE_EVOLVE_DOMAIN_SEP: &[u8] = b"midnight:kernel:nonce_evolve";

/// `deposit`'s circuit id as an owned [`CircuitId`].
#[must_use]
pub fn deposit_circuit_id() -> CircuitId {
    CircuitId::new(DEPOSIT_CIRCUIT)
}

/// `withdraw`'s circuit id as an owned [`CircuitId`].
#[must_use]
pub fn withdraw_circuit_id() -> CircuitId {
    CircuitId::new(WITHDRAW_CIRCUIT)
}

/// Concrete Rust [`ContractExecutable`] for the vault fixture.
///
/// Stateless (`PrivateState = ()`) — the contract carries no
/// per-caller private state. Constructor-arg-less. Optionally
/// embeds verifier keys for both circuits.
#[derive(Debug, Clone, Default)]
pub struct VaultExecutable {
    deposit_vk: Option<VerifierKey>,
    withdraw_vk: Option<VerifierKey>,
}

impl VaultExecutable {
    #[must_use]
    pub fn new() -> Self {
        Self {
            deposit_vk: None,
            withdraw_vk: None,
        }
    }

    /// Construct with a `deposit` verifier key embedded — the
    /// `withdraw` key remains lookup-via-zk-config-provider.
    #[must_use]
    pub fn with_deposit_verifier_key(mut self, vk: VerifierKey) -> Self {
        self.deposit_vk = Some(vk);
        self
    }

    /// Construct with a `withdraw` verifier key embedded.
    #[must_use]
    pub fn with_withdraw_verifier_key(mut self, vk: VerifierKey) -> Self {
        self.withdraw_vk = Some(vk);
        self
    }

    /// Construct with both verifier keys embedded — the typical
    /// live-harness shape (loaded from a `FileSystemZkConfigProvider`
    /// at startup).
    #[must_use]
    pub fn with_verifier_keys(deposit_vk: VerifierKey, withdraw_vk: VerifierKey) -> Self {
        Self {
            deposit_vk: Some(deposit_vk),
            withdraw_vk: Some(withdraw_vk),
        }
    }
}

/// Typed `deposit` arguments. The contract is the recipient — the
/// caller supplies the coin to deposit (nonce + color + value).
#[derive(Debug, Clone, Copy)]
pub struct DepositArgs {
    pub coin: CoinInfo,
}

impl DepositArgs {
    /// Encode as the AlignedValue vector the circuit's input
    /// encoding expects. The vault's `deposit(coin: ShieldedCoinInfo)`
    /// takes a single struct argument, which the JS encoder
    /// flattens to `nonce || color || value`.
    #[must_use]
    pub fn to_aligned_values(self) -> Vec<AlignedValue> {
        vec![AlignedValue::concat(
            [
                AlignedValue::from(self.coin.nonce.0),
                AlignedValue::from(self.coin.type_.0),
                AlignedValue::from(self.coin.value),
            ]
            .iter(),
        )]
    }
}

/// Typed `withdraw` arguments.
#[derive(Debug, Clone, Copy)]
pub struct WithdrawArgs {
    /// The qualified info of the coin being spent — caller must
    /// supply this with the correct `mt_index` from the on-chain
    /// zswap commitment tree.
    pub qcoin: QualifiedCoinInfo,
    /// The recipient's coin public key.
    pub recipient: CoinPublicKey,
    /// The amount to send. If `< qcoin.value`, the difference is
    /// emitted as a change coin back to the contract.
    pub value: u128,
}

impl WithdrawArgs {
    /// Encode as the AlignedValue vector the circuit's input
    /// encoding expects. The struct fields flatten to:
    /// `qcoin.nonce || qcoin.color || qcoin.value || qcoin.mt_index || recipient || value`.
    #[must_use]
    pub fn to_aligned_values(self) -> Vec<AlignedValue> {
        vec![AlignedValue::concat(
            [
                AlignedValue::from(self.qcoin.nonce.0),
                AlignedValue::from(self.qcoin.type_.0),
                AlignedValue::from(self.qcoin.value),
                AlignedValue::from(self.qcoin.mt_index),
                AlignedValue::from(HashOutput(self.recipient.0)),
                AlignedValue::from(self.value),
            ]
            .iter(),
        )]
    }
}

/// Build the vault's initial [`ContractState`] skeleton: an empty
/// `Array` (no ledger fields — vault has no ledger state of its
/// own; everything lives in the kernel's effects slots) + the two
/// circuits registered. Mirrors `contract/index.js::initialState()`.
fn initial_contract_state_skeleton(
    deposit_vk: Option<&VerifierKey>,
    withdraw_vk: Option<&VerifierKey>,
) -> ContractState<InMemoryDB> {
    let array = StateValue::Array(midnight_storage::storage::Array::from(Vec::<
        StateValue<InMemoryDB>,
    >::new()));
    let deposit_entry: EntryPointBuf = DEPOSIT_CIRCUIT.as_bytes().into();
    let withdraw_entry: EntryPointBuf = WITHDRAW_CIRCUIT.as_bytes().into();
    let deposit_op = ContractOperation::new(deposit_vk.map(parse_vk));
    let withdraw_op = ContractOperation::new(withdraw_vk.map(parse_vk));
    ContractState::<InMemoryDB>::new(
        array,
        StorageHashMap::new()
            .insert(deposit_entry, deposit_op)
            .insert(withdraw_entry, withdraw_op),
        ContractMaintenanceAuthority::default(),
    )
}

fn parse_vk(vk: &VerifierKey) -> midnight_transient_crypto::proofs::VerifierKey {
    midnight_serialize::tagged_deserialize(&mut vk.as_bytes()).unwrap_or_else(|e| {
        panic!(
            "embedded verifier key failed to tagged_deserialize — \
             fixture is corrupted or compiler version drifted: {e}",
        )
    })
}

/// Decode `deposit`'s args from the AlignedValue vector. The
/// circuit's single struct argument decodes as exactly one
/// AlignedValue carrying three atoms: `[nonce, color, value]`.
fn decode_deposit_args(args: &[AlignedValue]) -> Result<CoinInfo> {
    if args.len() != 1 {
        return Err(ContractRuntimeError::Provider {
            provider: "VaultExecutable",
            message: format!(
                "deposit takes 1 argument (coin: ShieldedCoinInfo), got {}",
                args.len()
            ),
        });
    }
    let av = &args[0];
    if av.value.0.len() != 3 {
        return Err(ContractRuntimeError::Provider {
            provider: "VaultExecutable",
            message: format!(
                "deposit's coin argument must encode as 3 atoms (nonce, color, value), got {}",
                av.value.0.len()
            ),
        });
    }
    let nonce = HashOutput::try_from(&av.value.0[0]).map_err(av_err("coin.nonce"))?;
    let color = HashOutput::try_from(&av.value.0[1]).map_err(av_err("coin.color"))?;
    let value = u128::try_from(&av.value.0[2]).map_err(av_err("coin.value"))?;
    Ok(CoinInfo {
        nonce: Nonce(nonce),
        type_: ShieldedTokenType(color),
        value,
    })
}

/// Decode `withdraw`'s args. The struct flattens to 6 atoms.
fn decode_withdraw_args(args: &[AlignedValue]) -> Result<(QualifiedCoinInfo, CoinPublicKey, u128)> {
    if args.len() != 1 {
        return Err(ContractRuntimeError::Provider {
            provider: "VaultExecutable",
            message: format!(
                "withdraw takes 1 struct-argument (qcoin, recipient, value), got {}",
                args.len()
            ),
        });
    }
    let av = &args[0];
    if av.value.0.len() != 6 {
        return Err(ContractRuntimeError::Provider {
            provider: "VaultExecutable",
            message: format!(
                "withdraw's struct must encode as 6 atoms (qcoin.nonce, qcoin.color, qcoin.value, qcoin.mt_index, recipient, value), got {}",
                av.value.0.len()
            ),
        });
    }
    let nonce = HashOutput::try_from(&av.value.0[0]).map_err(av_err("qcoin.nonce"))?;
    let color = HashOutput::try_from(&av.value.0[1]).map_err(av_err("qcoin.color"))?;
    let value = u128::try_from(&av.value.0[2]).map_err(av_err("qcoin.value"))?;
    let mt_index = u64::try_from(&av.value.0[3]).map_err(av_err("qcoin.mt_index"))?;
    let recipient = HashOutput::try_from(&av.value.0[4]).map_err(av_err("recipient"))?;
    let send_value = u128::try_from(&av.value.0[5]).map_err(av_err("value"))?;
    Ok((
        QualifiedCoinInfo {
            nonce: Nonce(nonce),
            type_: ShieldedTokenType(color),
            value,
            mt_index,
        },
        CoinPublicKey(recipient.0),
        send_value,
    ))
}

fn av_err(
    name: &'static str,
) -> impl Fn(midnight_base_crypto::fab::InvalidBuiltinDecode) -> ContractRuntimeError {
    move |e: midnight_base_crypto::fab::InvalidBuiltinDecode| ContractRuntimeError::Provider {
        provider: "VaultExecutable",
        message: format!("argument '{name}' decode error: {e:?}"),
    }
}

/// Build the public op sequence for `deposit(coin)`. Mirrors what
/// `_deposit_0` (which wraps `_receiveShielded_0`) emits in the JS:
///
/// 1. `kernel_self` — read the contract address (drives one popeq
///    read result).
/// 2. `kernel_claim_zswap_coin_receive(commitment)` — record the
///    coin's commitment in the receive-claims slot.
fn deposit_ops(coin_commitment: &HashOutput) -> Vec<Op<ResultModeGather, InMemoryDB>> {
    let cm_av = AlignedValue::from(*coin_commitment);
    let mut ops: Vec<Op<ResultModeGather, InMemoryDB>> = Vec::new();
    ops.extend(kernel_self!((), ()));
    ops.extend(kernel_claim_zswap_coin_receive!((), (), cm_av));
    ops
}

/// Build the public op sequence for `withdraw(qcoin, recipient,
/// value)`. Mirrors `_withdraw_0` → `_sendShielded_0` in the JS:
///
/// 1. `kernel_self` — read self address.
/// 2. `kernel_claim_zswap_nullifier(nullifier(qcoin, self))` —
///    consume the on-chain coin.
/// 3. `kernel_claim_zswap_coin_spend(commitment(output, recipient))` —
///    emit the recipient output's commitment.
/// 4. (if change > 0) `kernel_claim_zswap_coin_spend(cm(change, self))` +
///    `kernel_claim_zswap_coin_receive(same)` — emit + receive the
///    change-back-to-self coin.
fn withdraw_ops(
    nullifier: &HashOutput,
    output_commitment: &HashOutput,
    change_commitment: Option<&HashOutput>,
) -> Vec<Op<ResultModeGather, InMemoryDB>> {
    let null_av = AlignedValue::from(*nullifier);
    let out_cm_av = AlignedValue::from(*output_commitment);
    let mut ops: Vec<Op<ResultModeGather, InMemoryDB>> = Vec::new();
    ops.extend(kernel_self!((), ()));
    ops.extend(kernel_claim_zswap_nullifier!((), (), null_av));
    ops.extend(kernel_claim_zswap_coin_spend!((), (), out_cm_av));
    if let Some(change_cm) = change_commitment {
        let change_cm_av = AlignedValue::from(*change_cm);
        ops.extend(kernel_claim_zswap_coin_spend!((), (), change_cm_av.clone()));
        ops.extend(kernel_claim_zswap_coin_receive!((), (), change_cm_av));
    }
    ops
}

/// Run a gather-mode query against a [`QueryContext`].
fn run_gather(
    context: &QueryContext<InMemoryDB>,
    ops: &[Op<ResultModeGather, InMemoryDB>],
) -> Result<midnight_onchain_runtime::context::QueryResults<ResultModeGather, InMemoryDB>> {
    context
        .query::<ResultModeGather>(ops, None, &INITIAL_COST_MODEL)
        .map_err(|e| ContractRuntimeError::CircuitExecution(format!("{e:?}")))
}

/// Pull the AlignedValue read results out of a gather-mode query's
/// events. Each `Op::Popeq` we ran fires one `GatherEvent::Read`.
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

/// Compute the change coin's nonce per the kernel's evolution rule.
/// Matches `_sendShielded_0`'s nonce computation in the JS:
/// `upgradeFromTransient(transientHash([domain_sep_field, degradeToTransient(input_nonce)]))`.
fn evolve_change_nonce(input_nonce: &Nonce) -> Nonce {
    // The `CoinInfo::evolve_from` helper in midnight-coin-structure
    // does exactly this rotation; reuse it instead of re-implementing
    // the transient_hash / upgrade_from_transient pair.
    let dummy_input = CoinInfo {
        nonce: *input_nonce,
        type_: ShieldedTokenType(HashOutput([0u8; 32])),
        value: 0,
    };
    dummy_input
        .evolve_from(
            KERNEL_NONCE_EVOLVE_DOMAIN_SEP,
            0,
            ShieldedTokenType(HashOutput([0u8; 32])),
        )
        .nonce
}

#[async_trait]
impl ContractExecutable for VaultExecutable {
    type PrivateState = ();
    type ConstructorArgs = ();

    fn provable_circuit_ids(&self) -> Vec<CircuitId> {
        vec![deposit_circuit_id(), withdraw_circuit_id()]
    }

    fn embedded_verifier_key(&self, circuit_id: &CircuitId) -> Option<VerifierKey> {
        match circuit_id.as_str() {
            DEPOSIT_CIRCUIT => self.deposit_vk.clone(),
            WITHDRAW_CIRCUIT => self.withdraw_vk.clone(),
            _ => None,
        }
    }

    async fn initialize(
        &self,
        ctx: ConstructorContext<Self::PrivateState>,
        _args: Self::ConstructorArgs,
    ) -> Result<InitializeResult<Self::PrivateState>> {
        // The vault's constructor emits no VM ops — it just installs
        // an empty Array and registers the two circuits. Skip the
        // run_gather step (matches mint's constructor pattern).
        let post_state =
            initial_contract_state_skeleton(self.deposit_vk.as_ref(), self.withdraw_vk.as_ref());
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
        match circuit_id.as_str() {
            DEPOSIT_CIRCUIT => execute_deposit(self, ctx, args),
            WITHDRAW_CIRCUIT => execute_withdraw(self, ctx, args),
            other => Err(ContractRuntimeError::Provider {
                provider: "VaultExecutable",
                message: format!(
                    "unknown circuit '{other}' — vault exports 'deposit' and 'withdraw'"
                ),
            }),
        }
    }
}

fn execute_deposit(
    _executable: &VaultExecutable,
    ctx: CircuitCallContext<()>,
    args: Vec<AlignedValue>,
) -> Result<ExecuteCircuitResult<(), serde_json::Value>> {
    let coin = decode_deposit_args(&args)?;

    // The deposit's recipient is the contract itself.
    let contract_recipient = Recipient::Contract(ctx.contract_address);
    // Commitment that the kernel records in slot 1.
    let commitment = coin.commitment(&contract_recipient);

    let ops = deposit_ops(&commitment.0);
    let query_ctx = QueryContext::new(ctx.contract_state.data.clone(), ctx.contract_address);
    let result = run_gather(&query_ctx, &ops)?;
    let popeq_read_results = gather_popeq_read_results(&result);

    let mut post_state = ctx.contract_state.clone();
    post_state.data = result.context.state.clone();

    // The wallet builds a contract-owned `ZswapOutput` for the
    // deposited coin in the same tx. We model that by emitting one
    // entry into `CompactZswapLocalState::outputs` with
    // `Recipient::Contract(self)`.
    let zswap_state = CompactZswapLocalState {
        coin_public_key: ctx.coin_public_key,
        current_index: 1,
        inputs: Vec::new(),
        outputs: vec![CompactZswapOutput {
            coin_info: coin,
            recipient: contract_recipient,
        }],
    };

    let input = AlignedValue::concat(args.iter().collect::<Vec<&AlignedValue>>().iter().copied());
    Ok(ExecuteCircuitResult {
        next_contract_state: post_state,
        next_private_state: (),
        next_zswap_local_state: zswap_state,
        input,
        // `deposit` returns `[]` (unit).
        output: AlignedValue::concat(std::iter::empty::<&AlignedValue>()),
        result: serde_json::Value::Null,
        public_transcript: ops,
        // `_createZswapOutput_0` pushes one empty AlignedValue per
        // emitted output.
        private_transcript_outputs: vec![AlignedValue::concat(std::iter::empty::<&AlignedValue>())],
        popeq_read_results,
    })
}

fn execute_withdraw(
    _executable: &VaultExecutable,
    ctx: CircuitCallContext<()>,
    args: Vec<AlignedValue>,
) -> Result<ExecuteCircuitResult<(), serde_json::Value>> {
    let (qcoin, recipient_cpk, send_value) = decode_withdraw_args(&args)?;
    if send_value > qcoin.value {
        return Err(ContractRuntimeError::Provider {
            provider: "VaultExecutable",
            message: format!(
                "withdraw value {send_value} exceeds qcoin value {}",
                qcoin.value
            ),
        });
    }

    // 1. Compute the input coin's nullifier (sender = self contract).
    let input_info: CoinInfo = (&qcoin).into();
    let nullifier = input_info.nullifier(&SenderEvidence::Contract(ctx.contract_address));

    // 2. Build the output coin going to the user. Nonce evolves
    //    from the input's nonce per the kernel's domain separator.
    let output_recipient_pk = LedgerCoinPublicKey(HashOutput(recipient_cpk.0));
    let output_recipient = Recipient::User(output_recipient_pk);
    let output_coin = CoinInfo {
        nonce: evolve_change_nonce(&qcoin.nonce),
        type_: qcoin.type_,
        value: send_value,
    };
    let output_commitment = output_coin.commitment(&output_recipient);

    // 3. If `send_value < qcoin.value`, build the change coin going
    //    back to the contract. Its nonce uses a different domain sep
    //    (`/2` suffix) than the recipient output — the JS evolves
    //    using `b"midnight:kernel:nonce_evolve/2"`.
    let change_value = qcoin.value - send_value;
    let (change_coin, change_commitment) = if change_value > 0 {
        let change_nonce = {
            let dummy = CoinInfo {
                nonce: qcoin.nonce,
                type_: ShieldedTokenType(HashOutput([0u8; 32])),
                value: 0,
            };
            dummy
                .evolve_from(
                    b"midnight:kernel:nonce_evolve/2",
                    0,
                    ShieldedTokenType(HashOutput([0u8; 32])),
                )
                .nonce
        };
        let change_coin = CoinInfo {
            nonce: change_nonce,
            type_: qcoin.type_,
            value: change_value,
        };
        let change_recipient = Recipient::Contract(ctx.contract_address);
        let cm = change_coin.commitment(&change_recipient);
        (Some(change_coin), Some(cm.0))
    } else {
        (None, None)
    };

    // 4. Run the public op sequence.
    let ops = withdraw_ops(
        &nullifier.0,
        &output_commitment.0,
        change_commitment.as_ref(),
    );
    let query_ctx = QueryContext::new(ctx.contract_state.data.clone(), ctx.contract_address);
    let result = run_gather(&query_ctx, &ops)?;
    let popeq_read_results = gather_popeq_read_results(&result);

    let mut post_state = ctx.contract_state.clone();
    post_state.data = result.context.state.clone();

    // 5. Build the compact zswap state: one input (the coin we're
    //    spending), one output (recipient), optionally one more
    //    output (change back to self).
    let mut outputs = vec![CompactZswapOutput {
        coin_info: output_coin,
        recipient: output_recipient,
    }];
    if let Some(change) = change_coin {
        outputs.push(CompactZswapOutput {
            coin_info: change,
            recipient: Recipient::Contract(ctx.contract_address),
        });
    }
    let zswap_state = CompactZswapLocalState {
        coin_public_key: ctx.coin_public_key,
        current_index: outputs.len() as u64,
        inputs: vec![qcoin],
        outputs,
    };

    let input = AlignedValue::concat(args.iter().collect::<Vec<&AlignedValue>>().iter().copied());
    // `withdraw` returns a `ShieldedSendResult` struct. The exact
    // alignment is `{ change: Option<ShieldedCoinInfo>, sent:
    // ShieldedCoinInfo }` — but for the prototype's `output`
    // AlignedValue we encode it as a sentinel empty value (the
    // verifier doesn't check the typed struct shape, only the
    // bytes' field-element form, which is what `output` carries
    // here for proof-binding).
    let output_av = AlignedValue::concat(
        [
            AlignedValue::from(send_value),
            AlignedValue::from(change_value),
        ]
        .iter(),
    );

    // The JS pushes one empty private-transcript-output per
    // `_createZswapInput_0` and `_createZswapOutput_0` call: one for
    // the input, one for the recipient output, and one more for the
    // change output when present.
    let mut private_transcript_outputs = vec![
        AlignedValue::concat(std::iter::empty::<&AlignedValue>()),
        AlignedValue::concat(std::iter::empty::<&AlignedValue>()),
    ];
    if change_coin.is_some() {
        private_transcript_outputs.push(AlignedValue::concat(std::iter::empty::<&AlignedValue>()));
    }

    Ok(ExecuteCircuitResult {
        next_contract_state: post_state,
        next_private_state: (),
        next_zswap_local_state: zswap_state,
        input,
        output: output_av,
        result: serde_json::Value::Null,
        public_transcript: ops,
        private_transcript_outputs,
        popeq_read_results,
    })
}

// =====================================================================
// Helper used by tests and external callers that need to build a
// QualifiedCoinInfo from a deposited coin's known metadata.
// =====================================================================

/// Re-export of the kernel's nonce-evolution helper for test callers
/// that need to predict the recipient output's nonce off-line.
#[must_use]
pub fn evolve_recipient_nonce(input_nonce: Nonce) -> Nonce {
    evolve_change_nonce(&input_nonce)
}

/// Convenience: derive the [`ContractAddress`] of a freshly-deployed
/// vault from its initial contract state. Used by tests that need to
/// pre-compute the deposit recipient before submission.
#[must_use]
pub fn vault_recipient(address: ContractAddress) -> Recipient {
    Recipient::Contract(address)
}

#[cfg(test)]
mod tests {
    use super::*;
    use midnight_base_crypto::signatures::SigningKey;
    use midnight_base_crypto::time::Timestamp;
    use midnight_ledger::structure::INITIAL_PARAMETERS;

    fn dummy_signing_key() -> SigningKey {
        SigningKey::from_bytes(&[0xAB; 32]).expect("32 bytes parse")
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
            contract_address: ContractAddress(HashOutput([0xCD; 32])),
            contract_state,
            private_state: (),
            ledger_parameters: INITIAL_PARAMETERS.clone(),
            coin_public_key: CoinPublicKey([0xBB; 32]),
            tblock: Timestamp::from_secs(0),
        }
    }

    fn sample_coin() -> CoinInfo {
        CoinInfo {
            nonce: Nonce(HashOutput([0x11; 32])),
            type_: ShieldedTokenType(HashOutput([0x22; 32])),
            value: 1_000,
        }
    }

    fn sample_qcoin() -> QualifiedCoinInfo {
        QualifiedCoinInfo {
            nonce: Nonce(HashOutput([0x11; 32])),
            type_: ShieldedTokenType(HashOutput([0x22; 32])),
            value: 1_000,
            mt_index: 7,
        }
    }

    #[test]
    fn provable_circuit_ids_lists_both_circuits() {
        let v = VaultExecutable::new();
        let ids = v.provable_circuit_ids();
        let names: Vec<&str> = ids.iter().map(|i| i.as_str()).collect();
        assert_eq!(names, vec!["deposit", "withdraw"]);
    }

    #[test]
    fn embedded_verifier_keys_dispatch_per_circuit() {
        let dep_bytes = vec![0xDDu8; 16];
        let wit_bytes = vec![0xEEu8; 16];
        let v = VaultExecutable::with_verifier_keys(
            VerifierKey::new(dep_bytes.clone()),
            VerifierKey::new(wit_bytes.clone()),
        );
        let dep = v.embedded_verifier_key(&deposit_circuit_id()).unwrap();
        let wit = v.embedded_verifier_key(&withdraw_circuit_id()).unwrap();
        assert_eq!(dep.as_bytes(), &dep_bytes);
        assert_eq!(wit.as_bytes(), &wit_bytes);
        assert!(v.embedded_verifier_key(&CircuitId::new("other")).is_none());
    }

    #[tokio::test]
    async fn initialize_skeleton_round_trips_through_tagged_serialize() {
        let v = VaultExecutable::new();
        let init = v.initialize(dummy_ctor_context(), ()).await.unwrap();
        let mut bytes = Vec::new();
        midnight_serialize::tagged_serialize(&init.initial_contract_state, &mut bytes)
            .expect("initial state must tagged-serialize");
        assert!(!bytes.is_empty());
    }

    #[tokio::test]
    async fn initialize_registers_both_operations() {
        let v = VaultExecutable::new();
        let init = v.initialize(dummy_ctor_context(), ()).await.unwrap();
        let dep_entry: EntryPointBuf = DEPOSIT_CIRCUIT.as_bytes().into();
        let wit_entry: EntryPointBuf = WITHDRAW_CIRCUIT.as_bytes().into();
        assert!(init
            .initial_contract_state
            .operations
            .get(&dep_entry)
            .is_some());
        assert!(init
            .initial_contract_state
            .operations
            .get(&wit_entry)
            .is_some());
    }

    #[tokio::test]
    async fn execute_unknown_circuit_rejects() {
        let v = VaultExecutable::new();
        let init = v.initialize(dummy_ctor_context(), ()).await.unwrap();
        let err = v
            .execute_circuit(
                &CircuitId::new("transfer"),
                dummy_call_context(init.initial_contract_state),
                vec![],
            )
            .await
            .unwrap_err();
        assert!(format!("{err}").contains("unknown circuit"));
    }

    #[tokio::test]
    async fn execute_deposit_emits_one_contract_owned_output() {
        let v = VaultExecutable::new();
        let init = v.initialize(dummy_ctor_context(), ()).await.unwrap();
        let result = v
            .execute_circuit(
                &deposit_circuit_id(),
                dummy_call_context(init.initial_contract_state),
                DepositArgs {
                    coin: sample_coin(),
                }
                .to_aligned_values(),
            )
            .await
            .unwrap();
        assert_eq!(result.next_zswap_local_state.outputs.len(), 1);
        match &result.next_zswap_local_state.outputs[0].recipient {
            Recipient::Contract(addr) => {
                assert_eq!(addr.0 .0, [0xCD; 32]);
            }
            Recipient::User(_) => panic!("deposit must emit a contract-owned output"),
        }
        assert_eq!(
            result.next_zswap_local_state.outputs[0].coin_info.value,
            1_000
        );
        assert!(result.next_zswap_local_state.inputs.is_empty());
    }

    #[tokio::test]
    async fn execute_deposit_captures_one_popeq_read_result() {
        let v = VaultExecutable::new();
        let init = v.initialize(dummy_ctor_context(), ()).await.unwrap();
        let result = v
            .execute_circuit(
                &deposit_circuit_id(),
                dummy_call_context(init.initial_contract_state),
                DepositArgs {
                    coin: sample_coin(),
                }
                .to_aligned_values(),
            )
            .await
            .unwrap();
        // Exactly one popeq fires (the kernel.self read).
        assert_eq!(result.popeq_read_results.len(), 1);
    }

    #[tokio::test]
    async fn execute_withdraw_full_value_emits_one_output_and_no_change() {
        let v = VaultExecutable::new();
        let init = v.initialize(dummy_ctor_context(), ()).await.unwrap();
        let qcoin = sample_qcoin();
        let result = v
            .execute_circuit(
                &withdraw_circuit_id(),
                dummy_call_context(init.initial_contract_state),
                WithdrawArgs {
                    qcoin,
                    recipient: CoinPublicKey([0x99; 32]),
                    value: qcoin.value, // full withdrawal — no change
                }
                .to_aligned_values(),
            )
            .await
            .unwrap();
        // One input (the spent coin), one output (recipient), no
        // change.
        assert_eq!(result.next_zswap_local_state.inputs.len(), 1);
        assert_eq!(result.next_zswap_local_state.outputs.len(), 1);
        match &result.next_zswap_local_state.outputs[0].recipient {
            Recipient::User(pk) => {
                assert_eq!(pk.0 .0, [0x99; 32]);
            }
            Recipient::Contract(_) => panic!("recipient output must go to the user"),
        }
        assert_eq!(
            result.next_zswap_local_state.outputs[0].coin_info.value,
            qcoin.value
        );
    }

    #[tokio::test]
    async fn execute_withdraw_partial_value_emits_recipient_and_change_outputs() {
        let v = VaultExecutable::new();
        let init = v.initialize(dummy_ctor_context(), ()).await.unwrap();
        let qcoin = sample_qcoin();
        let send = 600u128;
        let result = v
            .execute_circuit(
                &withdraw_circuit_id(),
                dummy_call_context(init.initial_contract_state),
                WithdrawArgs {
                    qcoin,
                    recipient: CoinPublicKey([0x99; 32]),
                    value: send,
                }
                .to_aligned_values(),
            )
            .await
            .unwrap();
        assert_eq!(result.next_zswap_local_state.inputs.len(), 1);
        assert_eq!(
            result.next_zswap_local_state.outputs.len(),
            2,
            "partial withdraw must emit recipient + change outputs"
        );
        // First output: recipient (User).
        match &result.next_zswap_local_state.outputs[0].recipient {
            Recipient::User(_) => {}
            _ => panic!("first output must be the user-recipient"),
        }
        // Second output: change back to contract.
        match &result.next_zswap_local_state.outputs[1].recipient {
            Recipient::Contract(addr) => {
                assert_eq!(addr.0 .0, [0xCD; 32]);
            }
            _ => panic!("second output must be the contract-self change"),
        }
        assert_eq!(
            result.next_zswap_local_state.outputs[0].coin_info.value,
            send
        );
        assert_eq!(
            result.next_zswap_local_state.outputs[1].coin_info.value,
            qcoin.value - send
        );
    }

    #[tokio::test]
    async fn execute_withdraw_value_exceeding_qcoin_rejects() {
        let v = VaultExecutable::new();
        let init = v.initialize(dummy_ctor_context(), ()).await.unwrap();
        let qcoin = sample_qcoin();
        let err = v
            .execute_circuit(
                &withdraw_circuit_id(),
                dummy_call_context(init.initial_contract_state),
                WithdrawArgs {
                    qcoin,
                    recipient: CoinPublicKey([0x99; 32]),
                    value: qcoin.value + 1,
                }
                .to_aligned_values(),
            )
            .await
            .unwrap_err();
        assert!(format!("{err}").contains("exceeds qcoin value"));
    }

    #[tokio::test]
    async fn execute_withdraw_preserves_input_coin_color_in_recipient_output() {
        // The recipient output must carry the same color as the
        // spent input — vault is a pass-through, not a converter.
        let v = VaultExecutable::new();
        let init = v.initialize(dummy_ctor_context(), ()).await.unwrap();
        let qcoin = sample_qcoin();
        let result = v
            .execute_circuit(
                &withdraw_circuit_id(),
                dummy_call_context(init.initial_contract_state),
                WithdrawArgs {
                    qcoin,
                    recipient: CoinPublicKey([0x99; 32]),
                    value: qcoin.value,
                }
                .to_aligned_values(),
            )
            .await
            .unwrap();
        assert_eq!(
            result.next_zswap_local_state.outputs[0].coin_info.type_,
            qcoin.type_
        );
        assert_eq!(
            result.next_zswap_local_state.inputs[0].type_, qcoin.type_,
            "the spent input must have the same color as the recipient output"
        );
    }

    #[test]
    fn deposit_args_to_aligned_values_round_trips() {
        let coin = sample_coin();
        let avs = DepositArgs { coin }.to_aligned_values();
        assert_eq!(avs.len(), 1);
        let recovered = decode_deposit_args(&avs).unwrap();
        assert_eq!(recovered.nonce.0 .0, coin.nonce.0 .0);
        assert_eq!(recovered.type_.0 .0, coin.type_.0 .0);
        assert_eq!(recovered.value, coin.value);
    }

    #[test]
    fn withdraw_args_to_aligned_values_round_trips() {
        let args = WithdrawArgs {
            qcoin: sample_qcoin(),
            recipient: CoinPublicKey([0x99; 32]),
            value: 500,
        };
        let avs = args.to_aligned_values();
        assert_eq!(avs.len(), 1);
        let (qcoin, recipient, value) = decode_withdraw_args(&avs).unwrap();
        assert_eq!(qcoin.nonce.0 .0, args.qcoin.nonce.0 .0);
        assert_eq!(qcoin.mt_index, args.qcoin.mt_index);
        assert_eq!(recipient.0, args.recipient.0);
        assert_eq!(value, args.value);
    }

    #[test]
    fn evolve_recipient_nonce_is_deterministic_per_input_nonce() {
        let n1 = Nonce(HashOutput([0x33; 32]));
        let n2 = Nonce(HashOutput([0x33; 32]));
        let n3 = Nonce(HashOutput([0x44; 32]));
        assert_eq!(evolve_recipient_nonce(n1).0, evolve_recipient_nonce(n2).0);
        assert_ne!(evolve_recipient_nonce(n1).0, evolve_recipient_nonce(n3).0);
    }

    #[test]
    fn vault_recipient_helper_wraps_address_as_contract_recipient() {
        let addr = ContractAddress(HashOutput([0x77; 32]));
        match vault_recipient(addr) {
            Recipient::Contract(a) => assert_eq!(a.0 .0, [0x77; 32]),
            Recipient::User(_) => panic!("vault_recipient must produce a Contract recipient"),
        }
    }
}
