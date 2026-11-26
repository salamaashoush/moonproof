//! A call's receipt as JS, and the token and holder values the chain
//! surface takes. Both are shown as [`moonproof_testkit::present`] shows
//! them in every binding.

use anyhow::{anyhow, bail};
use ferrijs::rquickjs::{self, Ctx, Value};
use moonproof_runtime_ir::ir::TypeDescriptor;
use moonproof_testkit::{CallOutcome, Holder, Token};

use super::json_bridge::presented_to_js;

/// The receipt of `outcome`, its result shaped by `result_type`.
pub(super) fn receipt_to_js<'js>(
    ctx: &Ctx<'js>,
    outcome: &CallOutcome,
    result_type: &TypeDescriptor,
) -> rquickjs::Result<Value<'js>> {
    let shown = moonproof_testkit::present::receipt(outcome, result_type)
        .map_err(|e| ferrijs::value::throw_error(ctx, "TypeError", None, &e.to_string()))?;
    presented_to_js(ctx, &shown)
}

/// A holder from `kind` (`"user"` or `"contract"`) and its address in hex.
pub(super) fn holder_from(kind: &str, address: &str) -> anyhow::Result<Holder> {
    let address = moonproof_testkit::bytes32(address).map_err(|e| anyhow!(e))?;
    Ok(match kind {
        "user" => Holder::User(address),
        "contract" => Holder::Contract(address),
        other => bail!("a holder is a user or a contract, not `{other}`"),
    })
}

/// A token from its string form, or from a 32-byte color as a circuit
/// answers one (an unshielded token's type).
pub(super) fn token_from<'js>(ctx: &Ctx<'js>, value: &Value<'js>) -> anyhow::Result<Token> {
    if let Some(s) = value.as_string() {
        let s = s.to_string().map_err(|e| anyhow!("reading a token: {e}"))?;
        return s.parse().map_err(|e| anyhow!("{e}"));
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
