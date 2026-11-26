//! The session API for Node and Bun: `wallet`, `network`, `tx`, `rng`,
//! `address`, `prove` and `contracts`, each a thin call into the core
//! [`Session`], shown as every binding shows it.
//!
//! One session per process. Its network and wallet resolve as the core
//! resolves them: `MOONPROOF_NETWORK` / `MOONPROOF_WALLET` (which
//! `moonproof run` sets from its flags), then the configuration.

use std::sync::{Arc, OnceLock};
use std::time::Duration;

use moonproof_runtime_ir::present::{to_presented, Presented};
use moonproof_runtime_ir::RuntimeValue as IrValue;
use moonproof_session::session::{self as core, NetworkView, Session};
use napi::bindgen_prelude::*;
use napi_derive::napi;

use crate::presented::Shown;
use crate::runtime_value::RuntimeValue;

/// The process's session.
pub(crate) fn session() -> Arc<Session> {
    static SESSION: OnceLock<Arc<Session>> = OnceLock::new();
    Arc::clone(SESSION.get_or_init(|| Arc::new(Session::new(None, None))))
}

fn reason(error: impl std::fmt::Display) -> Error {
    Error::from_reason(format!("{error:#}"))
}

fn shown<T: serde::Serialize>(value: &T) -> Result<Shown> {
    to_presented(value).map(Shown).map_err(reason)
}

fn amount(value: &RuntimeValue) -> Result<u128> {
    match &value.0 {
        IrValue::Int(n) => u128::try_from(*n).map_err(|_| Error::from_reason("an amount is not negative")),
        IrValue::String(s) => s.trim().parse().map_err(|e| reason(format!("amount `{s}`: {e}"))),
        other => Err(reason(format!("an amount is a number, a bigint or a decimal string, not {other}"))),
    }
}

/// Unlock the session's wallet now (from the OS keychain,
/// `MOONPROOF_WALLET_PASSWORD`, or a prompt on the terminal), so later
/// calls need no prompt; `false` when no wallet is named or configured.
#[napi(namespace = "wallet")]
pub async fn unlock() -> Result<bool> {
    session().unlock().await.map_err(reason)
}

/// The wallet's unshielded address, bech32m-encoded.
#[napi(namespace = "wallet")]
pub async fn address() -> Result<String> {
    session().address().await.map_err(reason)
}

/// The signing wallet as an account.
#[napi(namespace = "wallet", ts_return_type = "Promise<{ name: string; address: string; coinPublicKey: string }>")]
pub async fn account() -> Result<Shown> {
    shown(&session().account().await.map_err(reason)?)
}

#[napi(
    namespace = "wallet",
    ts_return_type = "Promise<{ address: string; network: string; nightAvailable: bigint; nightPending: bigint; dustAvailable: bigint; shielded: Record<string, { available: bigint; pending: bigint }> }>"
)]
pub async fn balance() -> Result<Shown> {
    shown(&session().balance().await.map_err(reason)?)
}

/// Sync the wallet with the indexer now.
#[napi(namespace = "wallet")]
pub async fn sync() -> Result<bool> {
    session().sync().await.map_err(reason)?;
    Ok(true)
}

#[napi(
    namespace = "wallet",
    ts_return_type = "Promise<Array<{ color: string; value: bigint; nonce: string; mtIndex: number }>>"
)]
pub async fn coins() -> Result<Shown> {
    shown(&session().coins().await.map_err(reason)?)
}

/// Send `amount` of `token` (NIGHT by default) to `address`.
#[napi(
    namespace = "wallet",
    ts_args_type = "address: string, amount: bigint | number | string, token?: string",
    ts_return_type = "Promise<Submission>"
)]
pub async fn transfer(address: String, amount: RuntimeValue, token: Option<String>) -> Result<Shown> {
    let amount = self::amount(&amount)?;
    shown(&session().transfer(&address, amount, token.as_deref()).await.map_err(reason)?)
}

/// NIGHT from the local chain's genesis wallet: 50 000 when no amount is
/// given.
#[napi(namespace = "wallet", ts_args_type = "amount?: bigint | number | string", ts_return_type = "Promise<Submission>")]
pub async fn faucet(amount: Option<RuntimeValue>) -> Result<Shown> {
    let amount = amount.as_ref().map(self::amount).transpose()?;
    shown(&session().faucet(amount).await.map_err(reason)?)
}

/// Register the wallet's NIGHT to generate DUST.
#[napi(namespace = "wallet", ts_return_type = "Promise<Submission>")]
pub async fn register_dust() -> Result<Shown> {
    shown(&session().register_dust().await.map_err(reason)?)
}

/// Sign `message` (`text`, `hex`, `base64` or `file`) with the wallet's
/// signing key.
#[napi(
    namespace = "wallet",
    ts_return_type = "Promise<{ dataHex: string; signatureHex: string; verifyingKeyHex: string; scheme: string }>"
)]
pub async fn sign(message: String, encoding: Option<String>) -> Result<Shown> {
    let payload = core::message_bytes(&message, encoding.as_deref()).map_err(reason)?;
    shown(&session().sign(&payload).await.map_err(reason)?)
}

#[napi(namespace = "wallet")]
pub fn verify(
    message: String,
    signature_hex: String,
    verifying_key_hex: String,
    encoding: Option<String>,
    scheme: Option<String>,
) -> Result<bool> {
    let payload = core::message_bytes(&message, encoding.as_deref()).map_err(reason)?;
    core::verify(&payload, &signature_hex, &verifying_key_hex, scheme.as_deref()).map_err(reason)
}

#[napi(
    namespace = "wallet",
    ts_return_type = "Promise<Array<{ hash: string; status: string; timestampMs: number | null; fees: bigint | null }>>"
)]
pub async fn history() -> Result<Shown> {
    shown(&session().history().await.map_err(reason)?)
}

/// The network the session talks to.
#[napi(
    namespace = "network",
    ts_return_type = "{ name: string; chainKind: string; indexerHttp: string; nodeWs: string; proofServerUrl: string | null }"
)]
pub fn current() -> Result<Shown> {
    shown(&NetworkView::from(&session().network().map_err(reason)?))
}

#[napi(
    namespace = "network",
    ts_return_type = "Array<{ name: string; indexerHttp: string | null; nodeWs: string | null; proofServerUrl: string | null }>"
)]
pub fn list() -> Result<Shown> {
    shown(&core::networks().map_err(reason)?)
}

/// Switch the session to network `name`.
#[napi(
    namespace = "network",
    js_name = "use",
    ts_return_type = "{ name: string; chainKind: string; indexerHttp: string; nodeWs: string; proofServerUrl: string | null }"
)]
pub fn use_network(name: String) -> Result<Shown> {
    shown(&NetworkView::from(&session().use_network(&name).map_err(reason)?))
}

/// The finalized transaction at `hash`.
#[napi(namespace = "tx", ts_return_type = "Promise<unknown>")]
pub async fn get(hash: String) -> Result<Shown> {
    shown(&session().transaction(&hash).await.map_err(reason)?)
}

#[napi(object)]
pub struct WaitOptions {
    pub interval_ms: Option<u32>,
    pub timeout_ms: Option<u32>,
}

/// The transaction at `hash`, polled until it appears (every 500 ms, for
/// up to 60 s, unless told otherwise).
#[napi(namespace = "tx", ts_return_type = "Promise<unknown>")]
pub async fn wait(hash: String, options: Option<WaitOptions>) -> Result<Shown> {
    let (interval, timeout) = options.map_or((500, 60_000), |o| {
        (o.interval_ms.unwrap_or(500), o.timeout_ms.unwrap_or(60_000))
    });
    let found = session()
        .wait_for_transaction(
            &hash,
            Duration::from_millis(u64::from(interval)),
            Duration::from_millis(u64::from(timeout)),
        )
        .await
        .map_err(reason)?;
    shown(&found)
}

/// Derive every transaction's randomness from `seed`, so a script's
/// transactions are reproducible.
#[napi(namespace = "rng")]
pub fn seed(seed: BigInt) -> Result<()> {
    let (negative, value, lossless) = seed.get_u64();
    if negative || !lossless {
        return Err(Error::from_reason("a seed is a non-negative 64-bit integer"));
    }
    session().seed_rng(value);
    Ok(())
}

#[napi(namespace = "rng")]
pub fn reset() {
    session().reset_rng();
}

#[napi(namespace = "rng")]
pub fn seeded() -> bool {
    session().rng_seeded()
}

#[napi(namespace = "rng")]
pub fn bytes(count: u32) -> Uint8Array {
    Uint8Array::new(session().rng_bytes(count as usize))
}

#[napi(namespace = "address", ts_return_type = "{ kind: 'unshielded'; hex: string }")]
pub fn parse_unshielded(address: String) -> Result<Shown> {
    shown(&core::parse_unshielded(&address).map_err(reason)?)
}

#[napi(
    namespace = "address",
    ts_return_type = "{ kind: 'shielded'; coinPublicKeyHex: string; encryptionPublicKeyHex: string }"
)]
pub fn parse_shielded(address: String) -> Result<Shown> {
    shown(&core::parse_shielded(&address).map_err(reason)?)
}

/// The unshielded address with bytes `hex`, for network id `network` (the
/// session's when omitted).
#[napi(namespace = "address")]
pub fn format_unshielded(hex: String, network: Option<String>) -> Result<String> {
    session().format_unshielded(&hex, network.as_deref()).map_err(reason)
}

/// Every contract the project declares.
#[napi(
    namespace = "contracts",
    js_name = "list",
    ts_return_type = "Array<{ name: string; source: string | null; outputDir: string | null }>"
)]
pub fn list_contracts() -> Result<Shown> {
    shown(&core::project_contracts().map_err(reason)?)
}

/// Where the project last deployed contract `name` on the session's
/// network; `null` when it has not.
#[napi(
    namespace = "contracts",
    ts_return_type = "{ name: string; network: string; address: string; txHash: string } | null"
)]
pub fn deployed(name: String) -> Result<Shown> {
    Ok(match session().deployed(&name).map_err(reason)? {
        Some(record) => shown(&record)?,
        None => Shown(Presented::Null),
    })
}

/// What project contract `name` declares: its compiler, keys, circuits,
/// ledger fields and witnesses.
#[napi(namespace = "contracts", ts_return_type = "Record<string, unknown>")]
pub fn inspect(name: String) -> Result<Shown> {
    let artifact = crate::chain::project()?.artifact(&name).map_err(reason)?;
    shown(&artifact.summary())
}

/// Whether the deployment of `name` (at `address`, else where the project
/// last deployed it on the session's network) runs the circuits the local
/// build compiled.
#[napi(
    namespace = "contracts",
    js_name = "verify",
    ts_return_type = "Promise<{ address: string; matched: string[]; mismatched: string[]; ok: boolean }>"
)]
pub async fn verify_contract(name: String, address: Option<String>) -> Result<Shown> {
    let session = session();
    let address = match address {
        Some(address) => address,
        None => {
            session
                .deployed(&name)
                .map_err(reason)?
                .ok_or_else(|| reason(format!("`{name}` has no deployment on this network: pass its address")))?
                .address
        },
    };
    let address = moonproof_testkit::bytes32(&address).map_err(Error::from_reason)?;
    let artifact = crate::chain::project()?.artifact(&name).map_err(reason)?;
    let network = session.network().map_err(reason)?;
    let verification = moonproof_testkit::verify::verify_deployment(&artifact, address, &network.indexer_http)
        .await
        .map_err(reason)?;
    shown(&verification)
}
