//! A call's receipt and the chain's values as every binding shows them,
//! built on [`moonproof_runtime_ir::present`]: the result shaped by the
//! circuit's declared type, amounts as big integers, addresses as hex,
//! tokens in their string form, a holder as `{ user }` or `{ contract }`.

use moonproof_runtime_ir::ir::TypeDescriptor;
use moonproof_runtime_ir::present::{self, Presented, ShapeError};

use crate::chain::{CallOutcome, Submitted};
use crate::effects::{hex, BalanceChange, CallEffects, Holder, Token};
use crate::events::Event;

/// `{ result, effects, events, balanceChanges, calls, publicData }`, and
/// `txHash` and `blockHeight` where it was submitted.
///
/// # Errors
///
/// When the result is not the shape `result_type` declares.
pub fn receipt(
    outcome: &CallOutcome,
    result_type: &TypeDescriptor,
) -> Result<Presented, ShapeError> {
    let mut fields = vec![
        (
            "result".to_owned(),
            present::typed(&outcome.result, result_type)?,
        ),
        ("effects".to_owned(), effects(&outcome.effects)),
        (
            "events".to_owned(),
            Presented::Array(outcome.events.iter().map(event).collect()),
        ),
        (
            "balanceChanges".to_owned(),
            Presented::Array(outcome.balance_changes.iter().map(balance_change).collect()),
        ),
        (
            "calls".to_owned(),
            Presented::Array(
                outcome
                    .calls
                    .iter()
                    .map(|call| {
                        Presented::object([
                            ("contract", Presented::String(hex(&call.contract))),
                            ("circuit", Presented::String(call.circuit.clone())),
                            ("effects", effects(&call.effects)),
                        ])
                    })
                    .collect(),
            ),
        ),
        (
            "publicData".to_owned(),
            Presented::Bytes(outcome.public_data.clone()),
        ),
    ];
    if let Some(Presented::Object(landed)) = outcome.submitted.as_ref().map(submitted) {
        fields.extend(landed);
    }
    Ok(Presented::Object(fields))
}

/// `{ txHash, blockHeight }`.
#[must_use]
pub fn submitted(submitted: &Submitted) -> Presented {
    Presented::object([
        ("txHash", Presented::String(submitted.tx_hash.clone())),
        (
            "blockHeight",
            Presented::whole(u128::from(submitted.block_height)),
        ),
    ])
}

/// `{ user: hex }` or `{ contract: hex }`.
#[must_use]
pub fn holder(holder: Holder) -> Presented {
    match holder {
        Holder::User(address) => Presented::object([("user", Presented::String(hex(&address)))]),
        Holder::Contract(address) => {
            Presented::object([("contract", Presented::String(hex(&address)))])
        }
    }
}

#[must_use]
pub fn token(token: Token) -> Presented {
    Presented::String(token.to_string())
}

#[must_use]
pub fn effects(effects: &CallEffects) -> Presented {
    let hexes = |items: &[[u8; 32]]| {
        Presented::Array(items.iter().map(|b| Presented::String(hex(b))).collect())
    };
    let mints = |items: &[([u8; 32], u64)]| {
        Presented::Array(
            items
                .iter()
                .map(|(domain_sep, amount)| {
                    Presented::object([
                        ("domainSep", Presented::String(hex(domain_sep))),
                        ("amount", Presented::big(u128::from(*amount))),
                    ])
                })
                .collect(),
        )
    };
    let amounts = |items: &[(Token, u128)]| {
        Presented::Array(
            items
                .iter()
                .map(|(t, amount)| {
                    Presented::object([("token", token(*t)), ("amount", Presented::big(*amount))])
                })
                .collect(),
        )
    };
    Presented::object([
        ("claimedNullifiers", hexes(&effects.claimed_nullifiers)),
        (
            "claimedShieldedReceives",
            hexes(&effects.claimed_shielded_receives),
        ),
        (
            "claimedShieldedSpends",
            hexes(&effects.claimed_shielded_spends),
        ),
        (
            "claimedContractCalls",
            Presented::Array(
                effects
                    .claimed_contract_calls
                    .iter()
                    .map(|call| {
                        Presented::object([
                            ("sequence", Presented::big(u128::from(call.sequence))),
                            ("address", Presented::String(hex(&call.address))),
                            ("entryPoint", Presented::String(hex(&call.entry_point))),
                        ])
                    })
                    .collect(),
            ),
        ),
        ("shieldedMints", mints(&effects.shielded_mints)),
        ("unshieldedMints", mints(&effects.unshielded_mints)),
        ("unshieldedInputs", amounts(&effects.unshielded_inputs)),
        ("unshieldedOutputs", amounts(&effects.unshielded_outputs)),
        (
            "claimedUnshieldedSpends",
            Presented::Array(
                effects
                    .claimed_unshielded_spends
                    .iter()
                    .map(|(t, recipient, amount)| {
                        Presented::object([
                            ("token", token(*t)),
                            ("recipient", holder(*recipient)),
                            ("amount", Presented::big(*amount)),
                        ])
                    })
                    .collect(),
            ),
        ),
    ])
}

/// `{ contract, version, tag, kind, data }`; `kind` is null for a tag the
/// ledger does not name.
#[must_use]
pub fn event(event: &Event) -> Presented {
    Presented::object([
        ("contract", Presented::String(hex(&event.contract))),
        ("version", Presented::whole(u128::from(event.version))),
        ("tag", Presented::whole(u128::from(event.tag))),
        (
            "kind",
            event
                .kind()
                .map_or(Presented::Null, |k| Presented::String(k.to_owned())),
        ),
        (
            "data",
            Presented::Array(
                event
                    .data
                    .iter()
                    .map(|atom| Presented::Bytes(atom.clone()))
                    .collect(),
            ),
        ),
    ])
}

#[must_use]
pub fn balance_change(change: &BalanceChange) -> Presented {
    Presented::object([
        ("holder", holder(change.holder)),
        ("token", token(change.token)),
        ("delta", Presented::signed_big(change.delta)),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_token_round_trips_its_string_form() {
        for t in [
            Token::NIGHT,
            Token::Shielded([7; 32]),
            Token::Dust,
            Token::Unshielded([0xab; 32]),
        ] {
            assert_eq!(t.to_string().parse::<Token>(), Ok(t));
        }
        assert!("shielded:12".parse::<Token>().is_err());
    }
}
