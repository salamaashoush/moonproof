//! What the Node and browser bindings decide alike: how an account, a
//! receipt and a ledger are shown, and how a token, a secret, an event
//! or a leaf index is read from a script's value. Each binding only
//! marshals between its JavaScript and these.

use moonproof_runtime_ir::RuntimeValue as IrValue;
use moonproof_runtime_ir::present::{self, Presented};
use moonproof_testkit::expect::{EventMatch, Secret};
use moonproof_testkit::{Account, Artifact, CallOutcome, Submitted, Token};

/// `n` as a whole number, when it is one JavaScript holds exactly.
pub(crate) fn whole(n: f64) -> Result<i128, String> {
    const MAX_SAFE: f64 = 9_007_199_254_740_991.0;
    if n.fract() != 0.0 || !(-MAX_SAFE..=MAX_SAFE).contains(&n) {
        return Err(format!(
            "{n} is not a whole number JavaScript holds exactly; pass a bigint"
        ));
    }
    #[expect(
        clippy::cast_possible_truncation,
        reason = "whole and within ±(2^53 - 1), checked above, so exact"
    )]
    Ok(n as i128)
}

/// An account as scripts see it.
pub(crate) fn account(account: &Account, name: &str) -> Presented {
    Presented::object([
        ("name", Presented::String(name.to_owned())),
        ("address", Presented::String(account.address().to_owned())),
        (
            "coinPublicKey",
            Presented::String(hex::encode(account.coin_public_key().0)),
        ),
        (
            "userAddress",
            Presented::String(hex::encode(account.user_address())),
        ),
    ])
}

/// A token from its string form, or from a 32-byte color as a circuit
/// answers one (an unshielded token's type); NIGHT when absent.
pub(crate) fn token(token: Option<IrValue>) -> Result<Token, String> {
    match token {
        None | Some(IrValue::Null) => Ok(Token::NIGHT),
        Some(IrValue::String(text)) => text.parse(),
        Some(IrValue::Bytes(bytes)) => <[u8; 32]>::try_from(bytes.as_slice())
            .map(Token::Unshielded)
            .map_err(|_| format!("a token color is 32 bytes, not {}", bytes.len())),
        Some(other) => Err(format!(
            "a token is a string or a 32-byte color, not {other}"
        )),
    }
}

/// A secret to look for in public data: bytes, UTF-8 text or a
/// non-negative integer.
pub(crate) fn secret(value: IrValue) -> Result<Secret, String> {
    match value {
        IrValue::Bytes(bytes) => Ok(Secret::Bytes(bytes)),
        IrValue::String(text) => Ok(Secret::Text(text)),
        IrValue::Int(n) => u128::try_from(n)
            .map(Secret::Integer)
            .map_err(|_| "a secret integer is not negative".to_owned()),
        other => Err(format!(
            "a secret is a Uint8Array, a string or an integer, not {other}"
        )),
    }
}

/// An event by its standard-library kind (`"UnshieldedMint"`) or tag.
pub(crate) fn event(value: IrValue) -> Result<EventMatch, String> {
    match value {
        IrValue::String(kind) => Ok(EventMatch::Kind(kind)),
        IrValue::Int(tag) => u32::try_from(tag)
            .map(EventMatch::Tag)
            .map_err(|_| "an event tag is a small whole number".to_owned()),
        other => Err(format!("an event is a kind or a tag, not {other}")),
    }
}

/// A Merkle-tree leaf index, when one is given.
pub(crate) fn leaf_index(index: Option<IrValue>) -> Result<Option<u64>, String> {
    match index {
        None | Some(IrValue::Null) => Ok(None),
        Some(IrValue::Int(i)) => u64::try_from(i)
            .map(Some)
            .map_err(|_| "a leaf index is not negative".to_owned()),
        Some(other) => Err(format!("a leaf index is a whole number, not {other}")),
    }
}

/// Every ledger field of `artifact`'s contract, keyed by name, each shown
/// as its storage type shows it.
pub(crate) fn ledger(artifact: &Artifact, value: &IrValue) -> Result<Presented, String> {
    let IrValue::Object(fields) = value else {
        return Ok(present::plain(value));
    };
    artifact
        .ledger_fields()
        .iter()
        .filter_map(|field| {
            fields.get(&field.name).map(|v| {
                present::stored(v, &field.storage)
                    .map(|shown| (field.name.clone(), shown))
                    .map_err(|e| e.to_string())
            })
        })
        .collect::<Result<Vec<_>, _>>()
        .map(Presented::Object)
}

/// Where a transaction landed; `undefined` on the simulator.
pub(crate) fn landed(submitted: Option<&Submitted>) -> Presented {
    submitted.map_or(Presented::Undefined, moonproof_testkit::present::submitted)
}

pub(crate) fn events(outcome: &CallOutcome) -> Presented {
    Presented::Array(
        outcome
            .events
            .iter()
            .map(moonproof_testkit::present::event)
            .collect(),
    )
}

pub(crate) fn balance_changes(outcome: &CallOutcome) -> Presented {
    Presented::Array(
        outcome
            .balance_changes
            .iter()
            .map(moonproof_testkit::present::balance_change)
            .collect(),
    )
}

/// Each call the call made to another contract, in order.
pub(crate) fn calls(outcome: &CallOutcome) -> Presented {
    Presented::Array(
        outcome
            .calls
            .iter()
            .map(|call| {
                Presented::object([
                    ("contract", Presented::String(hex::encode(call.contract))),
                    ("circuit", Presented::String(call.circuit.clone())),
                    (
                        "effects",
                        moonproof_testkit::present::effects(&call.effects),
                    ),
                ])
            })
            .collect(),
    )
}

/// A call whose circuit's `assert` did not hold.
pub(crate) struct Revert {
    pub(crate) contract: String,
    pub(crate) circuit: String,
    pub(crate) reason: String,
}

impl Revert {
    /// The message a revert rejects with.
    pub(crate) fn message(&self) -> String {
        format!(
            "{}.{} reverted: {}",
            self.contract, self.circuit, self.reason
        )
    }
}

/// A call's outcome, a revert apart from any other failure: a revert
/// rejects with the assertion's message for a test to match.
pub(crate) fn called(
    result: moonproof_testkit::Result<CallOutcome>,
) -> moonproof_testkit::Result<Result<CallOutcome, Revert>> {
    match result {
        Ok(outcome) => Ok(Ok(outcome)),
        Err(moonproof_testkit::Error::Reverted {
            contract,
            circuit,
            reason,
        }) => Ok(Err(Revert {
            contract,
            circuit,
            reason,
        })),
        Err(other) => Err(other),
    }
}
