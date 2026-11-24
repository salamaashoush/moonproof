//! The wallet side of `@midnightntwrk/dapp-connector-api` 4.1.
//!
//! Every host that answers a dApp (the desktop wallet's loopback
//! bridge, the in-process Node session) decodes the same wire shapes
//! and reads the same answers out of a synced [`FacadeState`]. This
//! module holds both halves so the hosts only move bytes.
//!
//! Token types cross the wire as the ledger's raw 32-byte hex. The
//! wallet keys NIGHT as `"native"` internally; [`unshielded_token_type`]
//! and [`wire_unshielded_token_type`] translate between the two.

use std::collections::BTreeMap;

use moonproof_ledger::base_crypto::hash::HashOutput;
use moonproof_ledger::base_crypto::time::Timestamp;
use moonproof_ledger::coin_structure::coin::{ShieldedTokenType, UnshieldedTokenType};
use moonproof_ledger::signatures::SigningKey;
use moonproof_ledger::zswap::keys::SecretKeys as ZswapSecretKeys;
use rand::Rng;
use serde::{Deserialize, Deserializer, Serialize};

use crate::abstractions::NetworkId;
use crate::address::{MidnightBech32m, ShieldedAddress, UnshieldedAddress};
use crate::error::{Result, WalletError};
use crate::facade::{
    CombinedTokenTransfer, FacadeState, ShieldedTokenTransfer, SwapInputs, UnshieldedTokenTransfer,
};
use crate::pending_tx::{PendingTransactionEntry, PendingTransactionResult};
use crate::signing::{DataEncoding, SignedDataOutput};
use crate::tx_history::{TransactionHistoryEntry, TransactionHistoryStatus};
use crate::types::TokenType;

/// Which sub-wallet a desired input or output belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TokenKind {
    Shielded,
    Unshielded,
}

/// `DesiredOutput`: send `value` of `type` to `recipient`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct DesiredOutput {
    pub kind: TokenKind,
    #[serde(rename = "type")]
    pub token_type: String,
    #[serde(deserialize_with = "amount")]
    pub value: u128,
    pub recipient: String,
}

/// `DesiredInput`: put `value` of `type` into an intent.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct DesiredInput {
    pub kind: TokenKind,
    #[serde(rename = "type")]
    pub token_type: String,
    #[serde(deserialize_with = "amount")]
    pub value: u128,
}

/// `makeIntent`'s `intentId`: a segment of the caller's choosing, or
/// one the wallet draws.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IntentId {
    Random,
    Segment(u16),
}

impl<'de> Deserialize<'de> for IntentId {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        match serde_json::Value::deserialize(deserializer)? {
            serde_json::Value::String(s) if s == "random" => Ok(Self::Random),
            serde_json::Value::Number(n) => n
                .as_u64()
                .and_then(|n| u16::try_from(n).ok())
                .filter(|n| *n > 0)
                .map(Self::Segment)
                .ok_or_else(|| {
                    serde::de::Error::custom(format!(
                        "intentId {n} is not a segment id between 1 and {}",
                        u16::MAX
                    ))
                }),
            other => Err(serde::de::Error::custom(format!(
                "intentId must be a number or \"random\", got {other}"
            ))),
        }
    }
}

impl IntentId {
    /// The segment the intent goes to. A random one is never 0, the
    /// guaranteed section.
    #[must_use]
    pub fn resolve<R: Rng + ?Sized>(self, rng: &mut R) -> u16 {
        match self {
            Self::Segment(segment) => segment,
            Self::Random => rng.gen_range(1..=u16::MAX),
        }
    }
}

/// `makeIntent`'s options. Both fields are required by the API.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MakeIntentOptions {
    pub intent_id: IntentId,
    pub pay_fees: bool,
}

/// The key `signData` signs with. 4.1 defines only the unshielded key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SignDataKeyType {
    Unshielded,
}

/// How `signData`'s `data` is encoded.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SignDataEncoding {
    Hex,
    Base64,
    Text,
}

/// `signData`'s options.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SignDataOptions {
    pub encoding: SignDataEncoding,
    pub key_type: SignDataKeyType,
}

fn amount<'de, D: Deserializer<'de>>(deserializer: D) -> std::result::Result<u128, D::Error> {
    match serde_json::Value::deserialize(deserializer)? {
        serde_json::Value::String(s) => s
            .parse()
            .map_err(|e| serde::de::Error::custom(format!("value `{s}` is not a u128: {e}"))),
        serde_json::Value::Number(n) => n
            .as_u64()
            .map(u128::from)
            .ok_or_else(|| serde::de::Error::custom(format!("value {n} is not a u128"))),
        other => Err(serde::de::Error::custom(format!(
            "value must be a decimal string or a number, got {other}"
        ))),
    }
}

fn raw_token_type(wire: &str) -> Result<[u8; 32]> {
    let bytes = moonproof_utils::parse_hex(wire).map_err(|e| {
        WalletError::InvalidTokenType(format!("token type `{wire}` is not hex: {e}"))
    })?;
    <[u8; 32]>::try_from(bytes.as_slice()).map_err(|_| {
        WalletError::InvalidTokenType(format!(
            "token type `{wire}` is {} bytes; the ledger's raw token types are 32",
            bytes.len()
        ))
    })
}

/// The wallet's [`TokenType`] for a raw unshielded token type.
pub fn unshielded_token_type(wire: &str) -> Result<TokenType> {
    let raw = UnshieldedTokenType(HashOutput(raw_token_type(wire)?));
    Ok(crate::unshielded::sync::token_type_from_ledger(&raw))
}

/// The raw hex a dApp sees for one of the wallet's unshielded tokens.
pub fn wire_unshielded_token_type(token: &TokenType) -> Result<String> {
    let raw = crate::unshielded::ledger_adapter::to_ledger_token_type(token)?;
    Ok(hex::encode(raw.0 .0))
}

/// A raw shielded token type.
pub fn shielded_token_type(wire: &str) -> Result<ShieldedTokenType> {
    Ok(ShieldedTokenType(HashOutput(raw_token_type(wire)?)))
}

/// Parse `recipient` as a Bech32m address for `network`, refusing one
/// minted for another network.
fn address_on(recipient: &str, network: &NetworkId) -> Result<MidnightBech32m> {
    let repr = MidnightBech32m::parse(recipient)?;
    if &repr.network != network {
        return Err(WalletError::Bech32(format!(
            "recipient `{recipient}` is for network `{}`, the wallet is on `{}`",
            repr.network.as_str(),
            network.as_str()
        )));
    }
    Ok(repr)
}

/// The transfers `outputs` describe, grouped by sub-wallet. Recipients
/// must be addresses of their output's kind on `network`, and every
/// value positive.
pub fn transfer_outputs(
    outputs: &[DesiredOutput],
    network: &NetworkId,
) -> Result<Vec<CombinedTokenTransfer>> {
    let mut shielded = Vec::new();
    let mut unshielded = Vec::new();
    for output in outputs {
        if output.value == 0 {
            return Err(WalletError::InvalidAmount(
                "every desired output needs a positive value".to_owned(),
            ));
        }
        let address = address_on(&output.recipient, network)?;
        match output.kind {
            TokenKind::Shielded => shielded.push(ShieldedTokenTransfer {
                token_type: shielded_token_type(&output.token_type)?,
                recipient: ShieldedAddress::decode(&address)?,
                amount: output.value,
            }),
            TokenKind::Unshielded => unshielded.push(UnshieldedTokenTransfer {
                token_type: unshielded_token_type(&output.token_type)?,
                recipient: UnshieldedAddress::decode(&address)?.0,
                amount: output.value,
            }),
        }
    }
    let mut grouped = Vec::with_capacity(2);
    if !shielded.is_empty() {
        grouped.push(CombinedTokenTransfer::Shielded(shielded));
    }
    if !unshielded.is_empty() {
        grouped.push(CombinedTokenTransfer::Unshielded(unshielded));
    }
    Ok(grouped)
}

/// The amounts `inputs` commit, summed per sub-wallet and token type.
pub fn swap_inputs(inputs: &[DesiredInput]) -> Result<SwapInputs> {
    let mut out = SwapInputs::default();
    for input in inputs {
        if input.value == 0 {
            return Err(WalletError::InvalidAmount(
                "every desired input needs a positive value".to_owned(),
            ));
        }
        let total = match input.kind {
            TokenKind::Shielded => out
                .shielded
                .entry(shielded_token_type(&input.token_type)?)
                .or_insert(0),
            TokenKind::Unshielded => out
                .unshielded
                .entry(unshielded_token_type(&input.token_type)?)
                .or_insert(0),
        };
        *total = total
            .checked_add(input.value)
            .ok_or(WalletError::AmountOverflow)?;
    }
    Ok(out)
}

/// `getShieldedBalances`: spendable value per raw token type.
#[must_use]
pub fn shielded_balances(
    facade: &FacadeState,
    secret_keys: &ZswapSecretKeys,
) -> BTreeMap<String, u128> {
    crate::shielded::wallet_balance(&facade.shielded, secret_keys)
        .into_iter()
        .map(|(token, summary)| (hex::encode(token.0 .0), summary.available))
        .collect()
}

/// `getUnshieldedBalances`: spendable value per raw token type.
pub fn unshielded_balances(facade: &FacadeState) -> Result<BTreeMap<String, u128>> {
    let mut out = BTreeMap::new();
    for utxo in facade.unshielded.available() {
        let total = out
            .entry(wire_unshielded_token_type(&utxo.utxo.token_type)?)
            .or_insert(0u128);
        *total = total
            .checked_add(utxo.utxo.value)
            .ok_or(WalletError::AmountOverflow)?;
    }
    Ok(out)
}

/// `getDustBalance`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DustBalance {
    /// The most Dust the wallet's current NIGHT can generate: the sum
    /// of the cap of every Dust UTXO whose NIGHT is still unspent.
    pub cap: u128,
    /// Dust spendable at `now`.
    pub balance: u128,
}

/// The wallet's Dust balance and cap at `now`.
#[must_use]
pub fn dust_balance(facade: &FacadeState, now: Timestamp) -> DustBalance {
    let cap = crate::dust::available_coins(&facade.dust, Some(now))
        .into_iter()
        .filter(|coin| coin.details.dtime.is_none())
        .map(|coin| coin.details.max_cap)
        .fold(0u128, u128::saturating_add);
    DustBalance {
        cap,
        balance: crate::dust::wallet_balance(&facade.dust, now),
    }
}

/// How one segment of an included transaction went.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SegmentOutcome {
    Success,
    Failure,
}

/// `TxStatus`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "status", rename_all = "lowercase")]
pub enum TxStatus {
    /// In a finalized block. The indexer only reports finalized
    /// blocks, so every outcome the wallet learns from it is final.
    Finalized {
        #[serde(rename = "executionStatus")]
        execution_status: BTreeMap<u16, SegmentOutcome>,
    },
    Pending,
    /// Never included: refused, or past its TTL.
    Discarded,
}

/// `HistoryEntry`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryEntry {
    pub tx_hash: String,
    pub tx_status: TxStatus,
}

/// Key in a [`TransactionHistoryEntry`]'s `extra` that holds the
/// [`execution_status`] of its transaction.
pub const EXECUTION_STATUS_KEY: &str = "execution_status";

/// What each of `segments` did, given the result the indexer reported.
/// Segment 0, the guaranteed section, is always among them. A segment
/// the result does not name failed only when the result says so as a
/// whole.
#[must_use]
pub fn execution_status(
    segments: &[u16],
    result: &PendingTransactionResult,
) -> BTreeMap<u16, SegmentOutcome> {
    let failed_whole = result.status == crate::pending_tx::PendingTransactionStatus::Failure;
    std::iter::once(0)
        .chain(segments.iter().copied())
        .map(|segment| {
            let named = result.segments.iter().find(|s| s.id == segment);
            let success = named.map_or(!failed_whole, |s| s.success);
            let outcome = if success {
                SegmentOutcome::Success
            } else {
                SegmentOutcome::Failure
            };
            (segment, outcome)
        })
        .collect()
}

fn history_status(entry: &TransactionHistoryEntry) -> TxStatus {
    if entry.status == TransactionHistoryStatus::Failure {
        return TxStatus::Discarded;
    }
    let recorded = entry
        .extra
        .get(EXECUTION_STATUS_KEY)
        .cloned()
        .and_then(|v| serde_json::from_value::<BTreeMap<u16, SegmentOutcome>>(v).ok());
    TxStatus::Finalized {
        execution_status: recorded
            .unwrap_or_else(|| BTreeMap::from([(0, SegmentOutcome::Success)])),
    }
}

/// `getTxHistory(page, pageSize)`: transactions still in flight first,
/// newest first, then those with an outcome, newest first. Pending
/// entries that already have their history row are listed once.
#[must_use]
pub fn history_page(
    pending: &[PendingTransactionEntry],
    history: &[TransactionHistoryEntry],
    page: u32,
    page_size: u32,
) -> Vec<HistoryEntry> {
    let mut in_flight: Vec<&PendingTransactionEntry> = pending
        .iter()
        .filter(|p| p.is_pending() && history.iter().all(|h| h.hash != p.hash))
        .collect();
    in_flight.sort_by_key(|p| std::cmp::Reverse(p.creation_time_ms));
    let mut settled: Vec<&TransactionHistoryEntry> = history.iter().collect();
    settled.sort_by_key(|h| std::cmp::Reverse(h.timestamp_ms));

    let start = usize::try_from(page)
        .unwrap_or(usize::MAX)
        .saturating_mul(usize::try_from(page_size).unwrap_or(usize::MAX));
    in_flight
        .into_iter()
        .map(|p| HistoryEntry {
            tx_hash: p.hash.clone(),
            tx_status: TxStatus::Pending,
        })
        .chain(settled.into_iter().map(|h| HistoryEntry {
            tx_hash: h.hash.clone(),
            tx_status: history_status(h),
        }))
        .skip(start)
        .take(usize::try_from(page_size).unwrap_or(usize::MAX))
        .collect()
}

/// `signData(data, options)`: sign the decoded bytes with the key
/// `options.key_type` names.
pub fn sign_data(
    unshielded_key: &SigningKey,
    data: &str,
    options: &SignDataOptions,
) -> Result<SignedDataOutput> {
    let encoding = match options.encoding {
        SignDataEncoding::Hex => DataEncoding::Hex,
        SignDataEncoding::Base64 => DataEncoding::Base64,
        SignDataEncoding::Text => DataEncoding::Text,
    };
    let bytes = encoding.decode(data)?;
    match options.key_type {
        SignDataKeyType::Unshielded => crate::signing::sign_data(unshielded_key, &bytes),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dust::DustState;
    use crate::pending_tx::{PendingTransactionStatus, SegmentResult};
    use crate::shielded::ShieldedState;
    use crate::unshielded::{
        UnshieldedState, UnshieldedUpdate, UnshieldedUtxo, UtxoId, UtxoMeta, UtxoWithMeta,
    };
    use crate::ProtocolVersion;
    use moonproof_ledger::base_crypto::time::Duration;
    use moonproof_ledger::ledger::dust::DustParameters;
    use serde_json::json;

    const NIGHT_HEX: &str = "0000000000000000000000000000000000000000000000000000000000000000";

    fn addresses(network: &NetworkId) -> moonproof_keystore::format::KeystoreAddresses {
        crate::keystore_addresses::derive_addresses(&[0x42; 32], network).unwrap()
    }

    fn output(kind: &str, token_type: &str, value: serde_json::Value, to: &str) -> DesiredOutput {
        serde_json::from_value(json!({
            "kind": kind, "type": token_type, "value": value, "recipient": to,
        }))
        .unwrap()
    }

    #[test]
    fn desired_outputs_group_by_kind_and_map_night_to_native() {
        let addrs = addresses(&NetworkId::Undeployed);
        let night = addrs.night_bech32.unwrap();
        let shielded = addrs.shielded_bech32.unwrap();
        let outputs = [
            output("unshielded", NIGHT_HEX, json!("12"), &night),
            output("shielded", &"ab".repeat(32), json!(7), &shielded),
        ];
        let grouped = transfer_outputs(&outputs, &NetworkId::Undeployed).unwrap();
        assert_eq!(grouped.len(), 2);
        match (&grouped[0], &grouped[1]) {
            (CombinedTokenTransfer::Shielded(s), CombinedTokenTransfer::Unshielded(u)) => {
                assert_eq!(s[0].amount, 7);
                assert_eq!(s[0].token_type, ShieldedTokenType(HashOutput([0xAB; 32])));
                assert_eq!(u[0].amount, 12);
                assert_eq!(u[0].token_type, TokenType::new("native"));
            }
            other => panic!("unexpected grouping {other:?}"),
        }
    }

    #[test]
    fn desired_outputs_refuse_another_network_a_wrong_kind_and_zero() {
        let devnet = addresses(&NetworkId::DevNet).night_bech32.unwrap();
        let err = transfer_outputs(
            &[output("unshielded", NIGHT_HEX, json!("1"), &devnet)],
            &NetworkId::Undeployed,
        )
        .unwrap_err();
        assert!(err.to_string().contains("devnet"), "{err}");

        let shielded = addresses(&NetworkId::Undeployed).shielded_bech32.unwrap();
        assert!(transfer_outputs(
            &[output("unshielded", NIGHT_HEX, json!("1"), &shielded)],
            &NetworkId::Undeployed,
        )
        .is_err());

        let night = addresses(&NetworkId::Undeployed).night_bech32.unwrap();
        assert!(matches!(
            transfer_outputs(
                &[output("unshielded", NIGHT_HEX, json!("0"), &night)],
                &NetworkId::Undeployed,
            ),
            Err(WalletError::InvalidAmount(_))
        ));
    }

    #[test]
    fn token_types_must_be_32_bytes_of_hex() {
        assert!(matches!(
            shielded_token_type("abcd"),
            Err(WalletError::InvalidTokenType(_))
        ));
        assert!(matches!(
            unshielded_token_type("native"),
            Err(WalletError::InvalidTokenType(_))
        ));
        let custom = "cd".repeat(32);
        let token = unshielded_token_type(&custom).unwrap();
        assert_eq!(wire_unshielded_token_type(&token).unwrap(), custom);
        assert_eq!(
            wire_unshielded_token_type(&TokenType::new("native")).unwrap(),
            NIGHT_HEX
        );
    }

    #[test]
    fn swap_inputs_sum_repeated_token_types() {
        let inputs: Vec<DesiredInput> = serde_json::from_value(json!([
            {"kind": "unshielded", "type": NIGHT_HEX, "value": "5"},
            {"kind": "unshielded", "type": NIGHT_HEX, "value": 6},
            {"kind": "shielded", "type": "ab".repeat(32), "value": "9"},
        ]))
        .unwrap();
        let swap = swap_inputs(&inputs).unwrap();
        assert_eq!(swap.unshielded.get(&TokenType::new("native")), Some(&11));
        assert_eq!(
            swap.shielded
                .get(&ShieldedTokenType(HashOutput([0xAB; 32]))),
            Some(&9)
        );
        let zero: Vec<DesiredInput> = serde_json::from_value(json!([
            {"kind": "shielded", "type": "ab".repeat(32), "value": "0"},
        ]))
        .unwrap();
        assert!(matches!(
            swap_inputs(&zero),
            Err(WalletError::InvalidAmount(_))
        ));
    }

    #[test]
    fn intent_ids_are_a_segment_or_random() {
        let options: MakeIntentOptions =
            serde_json::from_value(json!({"intentId": 1, "payFees": true})).unwrap();
        assert_eq!(options.intent_id, IntentId::Segment(1));
        assert!(options.pay_fees);
        let random: MakeIntentOptions =
            serde_json::from_value(json!({"intentId": "random", "payFees": false})).unwrap();
        assert_eq!(random.intent_id, IntentId::Random);
        let mut rng = rand::rngs::OsRng;
        assert!((0..64).all(|_| IntentId::Random.resolve(&mut rng) != 0));
        for bad in [json!(0), json!(70_000), json!("first"), json!(-1)] {
            assert!(
                serde_json::from_value::<IntentId>(bad.clone()).is_err(),
                "{bad} must be refused"
            );
        }
        assert!(serde_json::from_value::<MakeIntentOptions>(json!({"intentId": 1})).is_err());
    }

    #[test]
    fn sign_data_uses_the_unshielded_key_and_refuses_other_key_types() {
        let key = moonproof_ledger::signatures::sample_signing_key(rand::rngs::OsRng);
        let options: SignDataOptions =
            serde_json::from_value(json!({"encoding": "hex", "keyType": "unshielded"})).unwrap();
        let signed = sign_data(&key, "0102", &options).unwrap();
        assert_eq!(signed.data_hex, "0102");
        assert!(crate::signing::verify_data(
            &signed.verifying_key_hex,
            &[1, 2],
            &signed.signature_hex,
            Some(signed.scheme),
        )
        .unwrap());
        for bad in [
            json!({"encoding": "hex", "keyType": "shielded"}),
            json!({"encoding": "utf16", "keyType": "unshielded"}),
            json!({"encoding": "hex"}),
        ] {
            assert!(serde_json::from_value::<SignDataOptions>(bad).is_err());
        }
    }

    fn facade() -> FacadeState {
        let wallet = crate::testing::Wallet::from_seed(&[0x42; 32], NetworkId::Undeployed).unwrap();
        let utxo = |byte: u8, value: u128, token: &str| {
            UtxoWithMeta::new(
                UnshieldedUtxo::new(
                    UtxoId::new([byte; 32], 0),
                    value,
                    TokenType::new(token),
                    wallet.owner_bytes(),
                ),
                UtxoMeta::new(0, false),
            )
        };
        let custom = "cd".repeat(32);
        let unshielded = UnshieldedState::empty()
            .apply_update(&UnshieldedUpdate::success(
                vec![
                    utxo(1, 100, "native"),
                    utxo(2, 250, "native"),
                    utxo(3, 7, &custom),
                ],
                vec![],
            ))
            .unwrap();
        FacadeState::new(
            ShieldedState::init_empty(&wallet.zswap_secret_keys(), NetworkId::Undeployed),
            unshielded,
            DustState::init_empty(
                DustParameters {
                    night_dust_ratio: 1_000,
                    generation_decay_rate: 1,
                    dust_grace_period: Duration::from_secs(60),
                },
                &wallet.dust_secret_key(),
                NetworkId::Undeployed,
            ),
            NetworkId::Undeployed,
        )
    }

    #[test]
    fn unshielded_balances_sum_every_utxo_of_a_token() {
        let balances = unshielded_balances(&facade()).unwrap();
        assert_eq!(balances.get(NIGHT_HEX), Some(&350));
        assert_eq!(balances.get(&"cd".repeat(32)), Some(&7));
    }

    #[test]
    fn a_wallet_without_dust_has_no_cap_and_no_balance() {
        let dust = dust_balance(&facade(), Timestamp::from_secs(1_000));
        assert_eq!(dust, DustBalance { cap: 0, balance: 0 });
    }

    fn pending(hash: &str, created: i64) -> PendingTransactionEntry {
        PendingTransactionEntry {
            hash: hash.to_owned(),
            creation_time_ms: created,
            segment_ids: vec![1],
            ttl_secs: Some(600),
            raw_tx_hex: None,
            result: None,
        }
    }

    fn settled(
        hash: &str,
        at: i64,
        status: TransactionHistoryStatus,
        extra: serde_json::Value,
    ) -> TransactionHistoryEntry {
        TransactionHistoryEntry {
            hash: hash.to_owned(),
            protocol_version: ProtocolVersion(2_001_100),
            status,
            identifiers: None,
            timestamp_ms: Some(at),
            fees: None,
            shielded: None,
            unshielded: None,
            dust: None,
            extra,
        }
    }

    #[test]
    fn execution_status_marks_only_the_failed_segments() {
        let partial = PendingTransactionResult {
            status: PendingTransactionStatus::PartialSuccess,
            segments: vec![SegmentResult {
                id: 2,
                success: false,
            }],
        };
        assert_eq!(
            execution_status(&[1, 2], &partial),
            BTreeMap::from([
                (0, SegmentOutcome::Success),
                (1, SegmentOutcome::Success),
                (2, SegmentOutcome::Failure),
            ])
        );
        let failed = PendingTransactionResult {
            status: PendingTransactionStatus::Failure,
            segments: Vec::new(),
        };
        assert!(execution_status(&[1], &failed)
            .values()
            .all(|o| *o == SegmentOutcome::Failure));
    }

    #[test]
    fn history_lists_in_flight_first_then_outcomes_newest_first() {
        let execution = execution_status(
            &[1],
            &PendingTransactionResult {
                status: PendingTransactionStatus::PartialSuccess,
                segments: vec![SegmentResult {
                    id: 1,
                    success: false,
                }],
            },
        );
        let pendings = [pending("aa", 10), pending("bb", 30), pending("cc", 5)];
        let history = [
            settled(
                "cc",
                6,
                TransactionHistoryStatus::Success,
                serde_json::Value::Null,
            ),
            settled(
                "dd",
                20,
                TransactionHistoryStatus::PartialSuccess,
                json!({ EXECUTION_STATUS_KEY: execution }),
            ),
            settled(
                "ee",
                1,
                TransactionHistoryStatus::Failure,
                serde_json::Value::Null,
            ),
        ];
        let page = serde_json::to_value(history_page(&pendings, &history, 0, 10)).unwrap();
        assert_eq!(
            page,
            json!([
                {"txHash": "bb", "txStatus": {"status": "pending"}},
                {"txHash": "aa", "txStatus": {"status": "pending"}},
                {"txHash": "dd", "txStatus": {"status": "finalized",
                    "executionStatus": {"0": "Success", "1": "Failure"}}},
                {"txHash": "cc", "txStatus": {"status": "finalized",
                    "executionStatus": {"0": "Success"}}},
                {"txHash": "ee", "txStatus": {"status": "discarded"}},
            ])
        );
        let second = history_page(&pendings, &history, 1, 2);
        assert_eq!(
            second
                .iter()
                .map(|e| e.tx_hash.as_str())
                .collect::<Vec<_>>(),
            vec!["dd", "cc"]
        );
        assert!(history_page(&pendings, &history, 9, 2).is_empty());
    }
}
