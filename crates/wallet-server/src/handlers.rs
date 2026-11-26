//! JSON handlers for the wallet host API.

use std::sync::Arc;

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use moonproof_node_client::{SubmissionEvent, SubmissionStage};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::host::WalletHost;
use crate::AppState;

/// Error envelope: every failure renders as
/// `{"error": "...", "kind": "..."}` with a meaningful status.
#[derive(Debug)]
pub struct ApiError {
    status: StatusCode,
    kind: &'static str,
    message: String,
}

impl ApiError {
    fn bad_request(message: impl Into<String>) -> Self {
        Self {
            status: StatusCode::BAD_REQUEST,
            kind: "bad_request",
            message: message.into(),
        }
    }

    fn internal(err: &anyhow::Error) -> Self {
        let message = format!("{err:#}");
        // Chain rejections and balance problems are caller errors,
        // not host faults — surface them as 422 so clients can
        // distinguish "fix your request" from "host is broken".
        let lowered = message.to_lowercase();
        if lowered.contains("insufficient funds") || lowered.contains("invalid transfer request") {
            return Self {
                status: StatusCode::UNPROCESSABLE_ENTITY,
                kind: "unprocessable",
                message,
            };
        }
        if lowered.contains("submission to") || lowered.contains("rejected") {
            return Self {
                status: StatusCode::BAD_GATEWAY,
                kind: "chain_rejected",
                message,
            };
        }
        Self {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            kind: "internal",
            message,
        }
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (
            self.status,
            Json(json!({ "error": self.message, "kind": self.kind })),
        )
            .into_response()
    }
}

fn event_json(event: &SubmissionEvent) -> serde_json::Value {
    let mut obj = json!({
        "tx_hash": event.tx_hash(),
        "stage": event.stage().as_tag(),
    });
    if let Some((hash, height)) = event.block() {
        obj["block_hash"] = json!(hash);
        obj["block_height"] = json!(height);
    }
    obj
}

fn parse_stage(s: Option<&str>) -> Result<SubmissionStage, ApiError> {
    match s {
        None | Some("in-block") => Ok(SubmissionStage::InBlock),
        Some("submitted") => Ok(SubmissionStage::Submitted),
        Some("finalized") => Ok(SubmissionStage::Finalized),
        Some(other) => Err(ApiError::bad_request(format!(
            "unknown wait stage `{other}`; expected submitted | in-block | finalized"
        ))),
    }
}

// --- info / liveness -------------------------------------------------------

pub async fn root() -> Json<serde_json::Value> {
    Json(json!({ "service": "moonproof-wallet-server" }))
}

pub async fn health() -> Json<serde_json::Value> {
    Json(json!({ "status": "ok", "timestamp": chrono::Utc::now().to_rfc3339() }))
}

pub async fn version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

/// Readiness = the sync loop is healthy. Returns 503 while degraded
/// so load balancers and OwlId-style sidecars can hold traffic.
pub async fn ready(State(state): State<AppState>) -> Response {
    let health = state.host.health().await;
    let status = if health.synced {
        StatusCode::OK
    } else {
        StatusCode::SERVICE_UNAVAILABLE
    };
    (status, Json(serde_json::to_value(&health).unwrap_or_default())).into_response()
}

// --- wallet info -----------------------------------------------------------

pub async fn wallet_info(
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    use midnight_serialize_shim::serialize_to_hex;
    let session = state.host.session().await;
    let wallet = &session.wallet;
    let network = &session.network;

    let synced = state.host.runtime.current().await;
    let coin_pk = synced.shielded.coin_public_key();
    let enc_pk = synced.shielded.encryption_public_key();
    let enc_pk_hex = serialize_to_hex(&enc_pk).map_err(|e| ApiError::internal(&e))?;
    let enc_pk_bytes: [u8; 32] = hex::decode(&enc_pk_hex)
        .ok()
        .and_then(|b| b.try_into().ok())
        .ok_or_else(|| ApiError::internal(&anyhow::anyhow!("encryption pk is not 32 bytes")))?;
    let shielded_address = moonproof_wallet::ShieldedAddress::new(
        moonproof_wallet::ShieldedCoinPublicKey(coin_pk.0 .0),
        moonproof_wallet::ShieldedEncryptionPublicKey(enc_pk_bytes),
    )
    .encode(&network.network_id)
    .and_then(|enc| enc.to_string())
    .map_err(|e| ApiError::internal(&anyhow::anyhow!("encode shielded address: {e}")))?;
    let verifying_key_hex =
        serialize_to_hex(&wallet.verifying_key).map_err(|e| ApiError::internal(&e))?;

    Ok(Json(json!({
        "network": network.name,
        "chain_kind": network.chain_kind,
        "night_address": wallet.bech32_address,
        "shielded_address": shielded_address,
        "coin_public_key_hex": hex::encode(coin_pk.0 .0),
        "encryption_public_key_hex": enc_pk_hex,
        "verifying_key_hex": verifying_key_hex,
    })))
}

mod midnight_serialize_shim {
    pub fn serialize_to_hex<T: moonproof_ledger::serialize::Serializable>(
        value: &T,
    ) -> anyhow::Result<String> {
        let mut buf = Vec::new();
        value
            .serialize(&mut buf)
            .map_err(|e| anyhow::anyhow!("serialize: {e}"))?;
        Ok(hex::encode(buf))
    }
}

pub async fn balance(State(state): State<AppState>) -> Json<serde_json::Value> {
    let synced = state.host.runtime.current().await;
    let session = state.host.session().await;
    let wallet = &session.wallet;

    let native = moonproof_wallet::TokenType::new("native");
    let night = synced.unshielded.balance_for(&native);
    let dust = moonproof_wallet::dust_wallet_balance(&synced.dust, synced.chain_tip_ts());
    let shielded =
        moonproof_wallet::shielded::wallet_balance(&synced.shielded, &wallet.zswap_secret_keys());
    let progress = synced.progress();

    let mut shielded_obj = serde_json::Map::new();
    for (token, summary) in &shielded {
        let key = if token.0 .0 == [0u8; 32] {
            "NIGHT".to_owned()
        } else {
            hex::encode(token.0 .0)
        };
        shielded_obj.insert(
            key,
            json!({
                "available": summary.available.to_string(),
                "pending": summary.pending.to_string(),
            }),
        );
    }

    Json(json!({
        "night": {
            "available": night.available.to_string(),
            "pending": night.pending.to_string(),
        },
        "dust": { "available": dust.to_string() },
        "shielded": shielded_obj,
        "sync": {
            "applied": progress.min_applied_index(),
            "highest": progress.max_highest_index(),
            "connected": progress.is_connected(),
            "strictly_complete": progress.is_strictly_complete(),
        },
    }))
}

pub async fn sync_status(State(state): State<AppState>) -> Json<serde_json::Value> {
    let synced = state.host.runtime.current().await;
    let progress = synced.progress();
    let health = state.host.health().await;
    Json(json!({
        "shielded": progress.shielded,
        "unshielded": progress.unshielded,
        "dust": progress.dust,
        "strictly_complete": progress.is_strictly_complete(),
        "host": health,
    }))
}

pub async fn sync_now(State(state): State<AppState>) -> Json<serde_json::Value> {
    state.host.sync_soon();
    Json(json!({ "status": "scheduled" }))
}

// --- spending --------------------------------------------------------------

#[derive(Debug, Deserialize)]
pub struct TransferRequest {
    pub to: String,
    /// Amount in smallest units, as number or decimal string.
    pub amount: serde_json::Value,
    #[serde(default)]
    pub token: Option<String>,
    #[serde(default)]
    pub wait: Option<String>,
}

fn parse_amount(v: &serde_json::Value) -> Result<u128, ApiError> {
    match v {
        serde_json::Value::Number(n) => n
            .as_u128()
            .ok_or_else(|| ApiError::bad_request("amount must be a non-negative integer")),
        serde_json::Value::String(s) => s
            .trim()
            .parse::<u128>()
            .map_err(|_| ApiError::bad_request(format!("amount `{s}` is not a valid integer"))),
        _ => Err(ApiError::bad_request(
            "amount must be an integer or integer string (smallest units)",
        )),
    }
}

pub async fn transfer(
    State(state): State<AppState>,
    Json(req): Json<TransferRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let amount = parse_amount(&req.amount)?;
    if amount == 0 {
        return Err(ApiError::bad_request("amount must be greater than zero"));
    }
    let submission_stage = parse_stage(req.wait.as_deref())?;
    let token = req.token.as_deref().unwrap_or("NIGHT");
    let event = Box::pin(
        state
            .host
            .transfer(&req.to, amount, token, submission_stage),
    )
    .await
    .map_err(|e| ApiError::internal(&e))?;
    Ok(Json(event_json(&event)))
}

#[derive(Debug, Deserialize, Default)]
pub struct RegisterDustRequest {
    #[serde(default)]
    pub wait: Option<String>,
}

pub async fn register_dust(
    State(state): State<AppState>,
    body: Option<Json<RegisterDustRequest>>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let req = body.map_or_default(|Json(r)| r);
    let submission_stage = parse_stage(req.wait.as_deref())?;
    let event = Box::pin(state.host.register_dust(submission_stage))
        .await
        .map_err(|e| ApiError::internal(&e))?;
    Ok(Json(event_json(&event)))
}

// --- contract tx balancing (WalletProvider) --------------------------------

#[derive(Debug, Deserialize)]
pub struct BalanceTxRequest {
    /// Hex of the tagged-serialized proven, unbound transaction (the
    /// `UnboundTransaction` a contract layer produces after proving).
    pub proven_tx_hex: String,
    /// Optional intent TTL, UNIX millis. Defaults to the network's
    /// standard window from the chain tip.
    #[serde(default)]
    pub ttl_ms: Option<i64>,
}

/// `WalletProvider.balanceTx` — balance + seal a proven contract tx,
/// returning the finalized tx hex to submit via `/v1/tx/submit`.
pub async fn balance_tx(
    State(state): State<AppState>,
    Json(req): Json<BalanceTxRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let proven = hex::decode(req.proven_tx_hex.trim_start_matches("0x"))
        .map_err(|e| ApiError::bad_request(format!("invalid proven_tx_hex: {e}")))?;
    let balanced = Box::pin(state.host.balance_tx(&proven, req.ttl_ms))
        .await
        .map_err(|e| ApiError::internal(&e))?;
    Ok(Json(json!({ "balanced_tx_hex": hex::encode(balanced) })))
}

#[derive(Debug, Deserialize)]
pub struct SubmitTxRequest {
    /// Hex of the tagged-serialized finalized (balanced + sealed) tx
    /// returned by `/v1/tx/balance`.
    pub finalized_tx_hex: String,
    #[serde(default)]
    pub wait: Option<String>,
}

/// `MidnightProvider.submitTx` — submit a finalized tx.
pub async fn submit_tx(
    State(state): State<AppState>,
    Json(req): Json<SubmitTxRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let submission_stage = parse_stage(req.wait.as_deref())?;
    let bytes = hex::decode(req.finalized_tx_hex.trim_start_matches("0x"))
        .map_err(|e| ApiError::bad_request(format!("invalid finalized_tx_hex: {e}")))?;
    let event = state
        .host
        .submit_finalized_tx(bytes, submission_stage)
        .await
        .map_err(|e| ApiError::internal(&e))?;
    Ok(Json(event_json(&event)))
}

// --- off-chain signing -----------------------------------------------------

#[derive(Debug, Deserialize)]
pub struct SignRequest {
    /// Exactly one of these encodes the payload.
    #[serde(default)]
    pub payload_text: Option<String>,
    #[serde(default)]
    pub payload_hex: Option<String>,
    #[serde(default)]
    pub payload_base64: Option<String>,
}

fn decode_payload(req: &SignRequest) -> Result<Vec<u8>, ApiError> {
    use base64::Engine;
    let provided = [
        req.payload_text.is_some(),
        req.payload_hex.is_some(),
        req.payload_base64.is_some(),
    ]
    .iter()
    .filter(|b| **b)
    .count();
    if provided != 1 {
        return Err(ApiError::bad_request(
            "provide exactly one of payload_text, payload_hex, payload_base64",
        ));
    }
    if let Some(t) = &req.payload_text {
        return Ok(t.as_bytes().to_vec());
    }
    if let Some(h) = &req.payload_hex {
        return hex::decode(h.trim_start_matches("0x"))
            .map_err(|e| ApiError::bad_request(format!("invalid hex payload: {e}")));
    }
    let b = req.payload_base64.as_ref().unwrap();
    base64::engine::general_purpose::STANDARD
        .decode(b)
        .map_err(|e| ApiError::bad_request(format!("invalid base64 payload: {e}")))
}

pub async fn sign(
    State(state): State<AppState>,
    Json(req): Json<SignRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let payload = decode_payload(&req)?;
    let session = state.host.session().await;
    let out = moonproof_wallet::sign_data(&session.wallet.signing_key, &payload)
        .map_err(|e| ApiError::internal(&anyhow::anyhow!("sign: {e}")))?;
    Ok(Json(json!({
        "data_hex": out.data_hex,
        "signature_hex": out.signature_hex,
        "verifying_key_hex": out.verifying_key_hex,
        "scheme": out.scheme,
    })))
}

#[derive(Debug, Deserialize)]
pub struct VerifyRequest {
    #[serde(flatten)]
    pub payload: SignRequest,
    pub signature_hex: String,
    pub verifying_key_hex: String,
    /// `schnorr_bip340` (the default when absent) or
    /// `ecdsa_secp256k1_sha256`.
    #[serde(default)]
    pub scheme: Option<String>,
}

pub async fn verify(
    Json(req): Json<VerifyRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let payload = decode_payload(&req.payload)?;
    let ok =
        moonproof_wallet::verify_data(
            &req.verifying_key_hex,
            &payload,
            &req.signature_hex,
            req.scheme.as_deref(),
        )
            .map_err(|e| ApiError::bad_request(format!("verify: {e}")))?;
    Ok(Json(json!({ "valid": ok })))
}

// --- auth middleware --------------------------------------------------------

#[derive(Debug, Serialize)]
pub struct Unauthorized;

/// Bearer-token check applied to every route when a token is
/// configured. Constant-time comparison is unnecessary here (the
/// token is high-entropy and the comparison is not a password oracle),
/// but we use one anyway since it costs nothing.
pub async fn require_bearer(
    State(state): State<AppState>,
    req: axum::extract::Request,
    next: axum::middleware::Next,
) -> Response {
    let Some(expected) = &state.auth_token else {
        return next.run(req).await;
    };
    let provided = req
        .headers()
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "));
    let ok = provided.is_some_and(|p| {
        p.len() == expected.len()
            && p.bytes()
                .zip(expected.bytes())
                .fold(0u8, |acc, (a, b)| acc | (a ^ b))
                == 0
    });
    if ok {
        next.run(req).await
    } else {
        (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": "missing or invalid bearer token", "kind": "unauthorized" })),
        )
            .into_response()
    }
}

pub type SharedHost = Arc<WalletHost>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_amount_accepts_number_and_string() {
        assert_eq!(parse_amount(&json!(1000u64)).unwrap(), 1000);
        assert_eq!(parse_amount(&json!("50000000000")).unwrap(), 50_000_000_000);
        assert_eq!(parse_amount(&json!(" 42 ")).unwrap(), 42);
    }

    #[test]
    fn parse_amount_rejects_non_integers() {
        assert!(parse_amount(&json!(-5i64)).is_err());
        assert!(parse_amount(&json!(1.5f64)).is_err());
        assert!(parse_amount(&json!("abc")).is_err());
        assert!(parse_amount(&json!(true)).is_err());
    }

    #[test]
    fn parse_stage_maps_known_and_rejects_unknown() {
        assert_eq!(parse_stage(None).unwrap(), SubmissionStage::InBlock);
        assert_eq!(
            parse_stage(Some("submitted")).unwrap(),
            SubmissionStage::Submitted
        );
        assert_eq!(
            parse_stage(Some("finalized")).unwrap(),
            SubmissionStage::Finalized
        );
        assert!(parse_stage(Some("eventually")).is_err());
    }

    #[test]
    fn decode_payload_requires_exactly_one_encoding() {
        let none = SignRequest {
            payload_text: None,
            payload_hex: None,
            payload_base64: None,
        };
        assert!(decode_payload(&none).is_err());

        let two = SignRequest {
            payload_text: Some("a".into()),
            payload_hex: Some("00".into()),
            payload_base64: None,
        };
        assert!(decode_payload(&two).is_err());
    }

    #[test]
    fn decode_payload_decodes_each_encoding_to_same_bytes() {
        use base64::Engine;
        let text = SignRequest {
            payload_text: Some("hi".into()),
            payload_hex: None,
            payload_base64: None,
        };
        assert_eq!(decode_payload(&text).unwrap(), b"hi");

        let hex = SignRequest {
            payload_text: None,
            payload_hex: Some("0x6869".into()),
            payload_base64: None,
        };
        assert_eq!(decode_payload(&hex).unwrap(), b"hi");

        let b64 = SignRequest {
            payload_text: None,
            payload_hex: None,
            payload_base64: Some(base64::engine::general_purpose::STANDARD.encode("hi")),
        };
        assert_eq!(decode_payload(&b64).unwrap(), b"hi");
    }

    #[test]
    fn chain_rejection_maps_to_bad_gateway() {
        let err = ApiError::internal(&anyhow::anyhow!(
            "submission to localdev failed: transaction rejected as invalid by node"
        ));
        assert_eq!(err.status, StatusCode::BAD_GATEWAY);
    }

    #[test]
    fn insufficient_funds_maps_to_unprocessable() {
        let err = ApiError::internal(&anyhow::anyhow!(
            "build transfer: insufficient funds: could not balance token `native`"
        ));
        assert_eq!(err.status, StatusCode::UNPROCESSABLE_ENTITY);
    }
}
