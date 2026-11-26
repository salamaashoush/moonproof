//! A call's receipt as JS, and the token and holder values the testing
//! surface takes and answers.
//!
//! A token is a string: an unshielded type as 64 hex digits (NIGHT is all
//! zeros), `shielded:` and 64 hex digits for a shielded one, `dust` for
//! Dust. A holder is `{ user: hex }` or `{ contract: hex }`.

use anyhow::{anyhow, bail};
use ferrijs::rquickjs::{self, Array, Ctx, Object, TypedArray, Value};
use moonproof_runtime_ir::ir::TypeDescriptor;
use moonproof_testkit::{BalanceChange, CallEffects, CallOutcome, Event, Holder, Token};

use super::json_bridge::typed_to_js;

/// `{ result, effects, events, balanceChanges, calls }`, the result shaped
/// by the circuit's declared type.
pub(super) fn receipt_to_js<'js>(
    ctx: &Ctx<'js>,
    outcome: &CallOutcome,
    result_type: &TypeDescriptor,
) -> rquickjs::Result<Value<'js>> {
    let obj = Object::new(ctx.clone())?;
    obj.set("result", typed_to_js(ctx, &outcome.result, result_type)?)?;
    obj.set("effects", effects_to_js(ctx, &outcome.effects)?)?;
    let events = Array::new(ctx.clone())?;
    for (i, event) in outcome.events.iter().enumerate() {
        events.set(i, event_to_js(ctx, event)?)?;
    }
    obj.set("events", events)?;
    let changes = Array::new(ctx.clone())?;
    for (i, change) in outcome.balance_changes.iter().enumerate() {
        changes.set(i, balance_change_to_js(ctx, change)?)?;
    }
    obj.set("balanceChanges", changes)?;
    let calls = Array::new(ctx.clone())?;
    for (i, call) in outcome.calls.iter().enumerate() {
        let entry = Object::new(ctx.clone())?;
        entry.set("contract", hex(&call.contract))?;
        entry.set("circuit", call.circuit.as_str())?;
        entry.set("effects", effects_to_js(ctx, &call.effects)?)?;
        calls.set(i, entry)?;
    }
    obj.set("calls", calls)?;
    obj.set("publicData", TypedArray::<u8>::new(ctx.clone(), outcome.public_data.as_slice())?)?;
    if let Some(submitted) = &outcome.submitted {
        obj.set("txHash", submitted.tx_hash.as_str())?;
        obj.set("blockHeight", super::to_js(ctx, &submitted.block_height)?)?;
    }
    Ok(obj.into_value())
}

fn effects_to_js<'js>(ctx: &Ctx<'js>, effects: &CallEffects) -> rquickjs::Result<Object<'js>> {
    let obj = Object::new(ctx.clone())?;
    obj.set("claimedNullifiers", hex_list(&effects.claimed_nullifiers))?;
    obj.set("claimedShieldedReceives", hex_list(&effects.claimed_shielded_receives))?;
    obj.set("claimedShieldedSpends", hex_list(&effects.claimed_shielded_spends))?;
    let calls = Array::new(ctx.clone())?;
    for (i, call) in effects.claimed_contract_calls.iter().enumerate() {
        let entry = Object::new(ctx.clone())?;
        entry.set("sequence", bigint(ctx, u128::from(call.sequence))?)?;
        entry.set("address", hex(&call.address))?;
        entry.set("entryPoint", hex(&call.entry_point))?;
        calls.set(i, entry)?;
    }
    obj.set("claimedContractCalls", calls)?;
    obj.set("shieldedMints", mints(ctx, &effects.shielded_mints)?)?;
    obj.set("unshieldedMints", mints(ctx, &effects.unshielded_mints)?)?;
    obj.set("unshieldedInputs", amounts(ctx, &effects.unshielded_inputs)?)?;
    obj.set("unshieldedOutputs", amounts(ctx, &effects.unshielded_outputs)?)?;
    let spends = Array::new(ctx.clone())?;
    for (i, (token, holder, amount)) in effects.claimed_unshielded_spends.iter().enumerate() {
        let entry = Object::new(ctx.clone())?;
        entry.set("token", token_to_js(*token))?;
        entry.set("recipient", holder_to_js(ctx, *holder)?)?;
        entry.set("amount", bigint(ctx, *amount)?)?;
        spends.set(i, entry)?;
    }
    obj.set("claimedUnshieldedSpends", spends)?;
    Ok(obj)
}

fn mints<'js>(ctx: &Ctx<'js>, mints: &[([u8; 32], u64)]) -> rquickjs::Result<Array<'js>> {
    let out = Array::new(ctx.clone())?;
    for (i, (domain_sep, amount)) in mints.iter().enumerate() {
        let entry = Object::new(ctx.clone())?;
        entry.set("domainSep", hex(domain_sep))?;
        entry.set("amount", bigint(ctx, u128::from(*amount))?)?;
        out.set(i, entry)?;
    }
    Ok(out)
}

fn amounts<'js>(ctx: &Ctx<'js>, amounts: &[(Token, u128)]) -> rquickjs::Result<Array<'js>> {
    let out = Array::new(ctx.clone())?;
    for (i, (token, amount)) in amounts.iter().enumerate() {
        let entry = Object::new(ctx.clone())?;
        entry.set("token", token_to_js(*token))?;
        entry.set("amount", bigint(ctx, *amount)?)?;
        out.set(i, entry)?;
    }
    Ok(out)
}

fn event_to_js<'js>(ctx: &Ctx<'js>, event: &Event) -> rquickjs::Result<Object<'js>> {
    let obj = Object::new(ctx.clone())?;
    obj.set("contract", hex(&event.contract))?;
    obj.set("version", event.version)?;
    obj.set("tag", event.tag)?;
    obj.set("kind", event.kind())?;
    let data = Array::new(ctx.clone())?;
    for (i, atom) in event.data.iter().enumerate() {
        data.set(i, TypedArray::<u8>::new(ctx.clone(), atom.as_slice())?)?;
    }
    obj.set("data", data)?;
    Ok(obj)
}

fn balance_change_to_js<'js>(ctx: &Ctx<'js>, change: &BalanceChange) -> rquickjs::Result<Object<'js>> {
    let obj = Object::new(ctx.clone())?;
    obj.set("holder", holder_to_js(ctx, change.holder)?)?;
    obj.set("token", token_to_js(change.token))?;
    obj.set("delta", signed_bigint(ctx, change.delta)?)?;
    Ok(obj)
}

pub(super) fn holder_to_js<'js>(ctx: &Ctx<'js>, holder: Holder) -> rquickjs::Result<Object<'js>> {
    let obj = Object::new(ctx.clone())?;
    match holder {
        Holder::User(address) => obj.set("user", hex(&address))?,
        Holder::Contract(address) => obj.set("contract", hex(&address))?,
    }
    Ok(obj)
}

/// A holder from `kind` (`"user"` or `"contract"`) and its address in hex.
pub(super) fn holder_from(kind: &str, address: &str) -> anyhow::Result<Holder> {
    let address = bytes32(address)?;
    Ok(match kind {
        "user" => Holder::User(address),
        "contract" => Holder::Contract(address),
        other => bail!("a holder is a user or a contract, not `{other}`"),
    })
}

pub(super) fn token_to_js(token: Token) -> String {
    match token {
        Token::Unshielded(t) => hex(&t),
        Token::Shielded(t) => format!("shielded:{}", hex(&t)),
        Token::Dust => "dust".to_owned(),
    }
}

/// A token from its string form, or from a 32-byte color as a circuit
/// answers one (an unshielded token's type).
pub(super) fn token_from<'js>(ctx: &Ctx<'js>, value: &Value<'js>) -> anyhow::Result<Token> {
    if let Some(s) = value.as_string() {
        let s = s.to_string().map_err(|e| anyhow!("reading a token: {e}"))?;
        return Ok(match s.as_str() {
            "dust" => Token::Dust,
            other => match other.strip_prefix("shielded:") {
                Some(hex) => Token::Shielded(bytes32(hex)?),
                None => Token::Unshielded(bytes32(other)?),
            },
        });
    }
    if let Ok(moonproof_runtime_ir::RuntimeValue::Bytes(bytes)) = super::json_bridge::js_to_runtime(ctx, value.clone()) {
        return Ok(Token::Unshielded(
            bytes
                .as_slice()
                .try_into()
                .map_err(|_| anyhow!("a token color is 32 bytes, not {}", bytes.len()))?,
        ));
    }
    bail!("a token is a string (64 hex digits, `shielded:` and 64 hex digits, or `dust`) or a 32-byte color")
}

fn bytes32(text: &str) -> anyhow::Result<[u8; 32]> {
    let text = text.strip_prefix("0x").unwrap_or(text);
    let bytes = hex::decode(text).map_err(|e| anyhow!("`{text}` is not hex: {e}"))?;
    bytes
        .try_into()
        .map_err(|b: Vec<u8>| anyhow!("expected 32 bytes, got {}", b.len()))
}

fn hex(bytes: &[u8]) -> String {
    hex::encode(bytes)
}

fn hex_list(items: &[[u8; 32]]) -> Vec<String> {
    items.iter().map(|b| hex(b)).collect()
}

fn signed_bigint<'js>(ctx: &Ctx<'js>, n: i128) -> rquickjs::Result<Value<'js>> {
    match i64::try_from(n) {
        Ok(small) => Ok(rquickjs::BigInt::from_i64(ctx.clone(), small)?.into_value()),
        Err(_) => ferrijs::value::serde_to_js(ctx, &n),
    }
}

pub(super) fn bigint<'js>(ctx: &Ctx<'js>, n: u128) -> rquickjs::Result<Value<'js>> {
    match u64::try_from(n) {
        Ok(small) => Ok(rquickjs::BigInt::from_u64(ctx.clone(), small)?.into_value()),
        Err(_) => ferrijs::value::serde_to_js(ctx, &n),
    }
}
