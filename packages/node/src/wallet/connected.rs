//! In-process dApp connector session: [`ConnectedWallet`] over
//! `moonproof_wallet::session::ConnectedWallet`.
//!
//! Amounts cross as decimal strings (JS `bigint` has no N-API mapping
//! wide enough for `u128`) and transactions as hex, the encodings the
//! dApp connector API uses.

use std::collections::HashMap;
use std::sync::Arc;

use moonproof_wallet::connector::{self, IntentId, TokenKind, TxStatus};
use moonproof_wallet::session::{
    ConnectedWallet as RustConnectedWallet, ProvingBackend, WalletSessionBuilder,
};
use napi::bindgen_prelude::*;
use napi_derive::napi;

use crate::wallet::network::NetworkConfig;

fn reason(e: impl std::fmt::Display) -> Error {
    Error::from_reason(e.to_string())
}

/// The error with its causes, as `anyhow` renders `{:#}`.
fn chained(e: &impl std::fmt::Display) -> Error {
    Error::from_reason(format!("{e:#}"))
}

fn amount(field: &str, value: &str) -> Result<u128> {
    value
        .parse()
        .map_err(|e| reason(format!("{field} `{value}` is not a u128: {e}")))
}

fn amounts(map: std::collections::BTreeMap<String, u128>) -> HashMap<String, String> {
    map.into_iter()
        .map(|(token, value)| (token, value.to_string()))
        .collect()
}

fn hex_bytes(tx: &str) -> Result<Vec<u8>> {
    hex::decode(tx.strip_prefix("0x").unwrap_or(tx))
        .map_err(|e| reason(format!("tx is not hex: {e}")))
}

/// How to open a [`ConnectedWallet`]. Exactly one of `seedHex` and
/// `mnemonic` is required.
#[napi(object)]
pub struct ConnectedWalletOptions {
    pub network: NetworkConfig,
    /// Hex BIP32 master seed.
    pub seed_hex: Option<String>,
    /// BIP39 phrase.
    pub mnemonic: Option<String>,
    pub mnemonic_passphrase: Option<String>,
    /// Prove through this proof server instead of in process.
    pub proof_server_url: Option<String>,
}

/// `DesiredOutput`.
#[napi(object)]
pub struct DesiredOutput {
    pub kind: String,
    #[napi(js_name = "type")]
    pub token_type: String,
    pub value: String,
    pub recipient: String,
}

/// `DesiredInput`.
#[napi(object)]
pub struct DesiredInput {
    pub kind: String,
    #[napi(js_name = "type")]
    pub token_type: String,
    pub value: String,
}

/// `makeIntent`'s options.
#[napi(object)]
pub struct MakeIntentOptions {
    /// A segment id, or `"random"`.
    pub intent_id: Either<u32, String>,
    pub pay_fees: bool,
}

/// `signData`'s options.
#[napi(object)]
pub struct SignDataOptions {
    pub encoding: String,
    pub key_type: String,
}

/// `Signature`.
#[napi(object)]
pub struct DappSignature {
    pub data: String,
    pub signature: String,
    pub verifying_key: String,
    pub scheme: String,
}

/// `getDustBalance`.
#[napi(object)]
pub struct DustBalance {
    pub cap: String,
    pub balance: String,
}

/// `getShieldedAddresses`.
#[napi(object)]
pub struct ShieldedAddresses {
    pub shielded_address: String,
    pub shielded_coin_public_key: String,
    pub shielded_encryption_public_key: String,
}

/// `getConfiguration`.
#[napi(object)]
pub struct ConnectorConfiguration {
    pub indexer_uri: String,
    pub indexer_ws_uri: String,
    pub prover_server_uri: Option<String>,
    pub substrate_node_uri: String,
    pub network_id: String,
}

/// `TxStatus`: `executionStatus` is set for `finalized`.
#[napi(object)]
pub struct DappTxStatus {
    pub status: String,
    pub execution_status: Option<HashMap<String, String>>,
}

/// `HistoryEntry`.
#[napi(object)]
pub struct DappHistoryEntry {
    pub tx_hash: String,
    pub tx_status: DappTxStatus,
}

fn to_outputs(outputs: Vec<DesiredOutput>) -> Result<Vec<connector::DesiredOutput>> {
    outputs
        .into_iter()
        .map(|o| {
            Ok(connector::DesiredOutput {
                kind: o.kind.parse::<TokenKind>().map_err(reason)?,
                value: amount("value", &o.value)?,
                token_type: o.token_type,
                recipient: o.recipient,
            })
        })
        .collect()
}

fn to_inputs(inputs: Vec<DesiredInput>) -> Result<Vec<connector::DesiredInput>> {
    inputs
        .into_iter()
        .map(|i| {
            Ok(connector::DesiredInput {
                kind: i.kind.parse::<TokenKind>().map_err(reason)?,
                value: amount("value", &i.value)?,
                token_type: i.token_type,
            })
        })
        .collect()
}

fn tx_status(status: TxStatus) -> DappTxStatus {
    match status {
        TxStatus::Finalized { execution_status } => DappTxStatus {
            status: "finalized".to_owned(),
            execution_status: Some(
                execution_status
                    .into_iter()
                    .map(|(segment, outcome)| {
                        let outcome = match outcome {
                            connector::SegmentOutcome::Success => "Success",
                            connector::SegmentOutcome::Failure => "Failure",
                        };
                        (segment.to_string(), outcome.to_owned())
                    })
                    .collect(),
            ),
        },
        TxStatus::Pending => DappTxStatus {
            status: "pending".to_owned(),
            execution_status: None,
        },
        TxStatus::Discarded => DappTxStatus {
            status: "discarded".to_owned(),
            execution_status: None,
        },
    }
}

/// A synced wallet answering the dApp connector surface in this
/// process.
#[napi]
pub struct ConnectedWallet {
    inner: Arc<RustConnectedWallet>,
}

#[napi]
impl ConnectedWallet {
    /// Connect to `options.network`, sync the wallet from genesis, and
    /// serve it.
    #[napi(factory)]
    pub async fn open(options: ConnectedWalletOptions) -> Result<ConnectedWallet> {
        let builder = WalletSessionBuilder::new().network(options.network.into());
        let builder = match (options.seed_hex, options.mnemonic) {
            (Some(seed), None) => builder.hex_seed(seed),
            (None, Some(phrase)) => {
                builder.mnemonic(phrase, options.mnemonic_passphrase.unwrap_or_default())
            }
            _ => return Err(reason("pass exactly one of seedHex and mnemonic")),
        };
        let session = builder.build().await.map_err(|e| chained(&e))?;
        let backend = match options.proof_server_url {
            Some(base_url) => ProvingBackend::HttpServer { base_url },
            None => ProvingBackend::InProcess,
        };
        let inner = RustConnectedWallet::open(session, backend)
            .await
            .map_err(|e| chained(&e))?;
        Ok(Self { inner })
    }

    /// Fold what the chain did since the last sync.
    #[napi]
    pub async fn sync(&self) -> Result<()> {
        self.inner.sync().await.map_err(|e| chained(&e))
    }

    #[napi]
    pub fn get_configuration(&self) -> ConnectorConfiguration {
        let c = self.inner.configuration();
        ConnectorConfiguration {
            indexer_uri: c.indexer_uri,
            indexer_ws_uri: c.indexer_ws_uri,
            prover_server_uri: c.prover_server_uri,
            substrate_node_uri: c.substrate_node_uri,
            network_id: c.network_id,
        }
    }

    #[napi]
    pub fn get_shielded_addresses(&self) -> Result<ShieldedAddresses> {
        let a = self.inner.addresses().map_err(reason)?;
        Ok(ShieldedAddresses {
            shielded_address: a.shielded_address,
            shielded_coin_public_key: a.shielded_coin_public_key,
            shielded_encryption_public_key: a.shielded_encryption_public_key,
        })
    }

    #[napi]
    pub fn get_unshielded_address(&self) -> Result<String> {
        Ok(self.inner.addresses().map_err(reason)?.unshielded_address)
    }

    #[napi]
    pub fn get_dust_address(&self) -> Result<String> {
        Ok(self.inner.addresses().map_err(reason)?.dust_address)
    }

    #[napi]
    pub async fn get_shielded_balances(&self) -> HashMap<String, String> {
        amounts(self.inner.shielded_balances().await)
    }

    #[napi]
    pub async fn get_unshielded_balances(&self) -> Result<HashMap<String, String>> {
        Ok(amounts(
            self.inner.unshielded_balances().await.map_err(reason)?,
        ))
    }

    #[napi]
    pub async fn get_dust_balance(&self) -> DustBalance {
        let d = self.inner.dust_balance().await;
        DustBalance {
            cap: d.cap.to_string(),
            balance: d.balance.to_string(),
        }
    }

    #[napi]
    pub async fn get_tx_history(
        &self,
        page_number: u32,
        page_size: u32,
    ) -> Result<Vec<DappHistoryEntry>> {
        Ok(self
            .inner
            .tx_history(page_number, page_size)
            .await
            .map_err(reason)?
            .into_iter()
            .map(|e| DappHistoryEntry {
                tx_hash: e.tx_hash,
                tx_status: tx_status(e.tx_status),
            })
            .collect())
    }

    /// Hex of a proven transaction ready to submit.
    #[napi]
    pub async fn make_transfer(
        &self,
        desired_outputs: Vec<DesiredOutput>,
        pay_fees: bool,
    ) -> Result<String> {
        let outputs = to_outputs(desired_outputs)?;
        let tx = self
            .inner
            .make_transfer(&outputs, pay_fees)
            .await
            .map_err(|e| chained(&e))?;
        Ok(hex::encode(tx))
    }

    /// Hex of this wallet's proven half of a swap.
    #[napi]
    pub async fn make_intent(
        &self,
        desired_inputs: Vec<DesiredInput>,
        desired_outputs: Vec<DesiredOutput>,
        options: MakeIntentOptions,
    ) -> Result<String> {
        let inputs = to_inputs(desired_inputs)?;
        let outputs = to_outputs(desired_outputs)?;
        let intent_id = match options.intent_id {
            Either::A(segment) => IntentId::segment(u64::from(segment)).map_err(reason)?,
            Either::B(label) if label == "random" => IntentId::Random,
            Either::B(label) => {
                return Err(reason(format!(
                    "intentId must be a segment id or \"random\", got \"{label}\""
                )));
            }
        };
        let tx = self
            .inner
            .make_intent(
                &inputs,
                &outputs,
                connector::MakeIntentOptions {
                    intent_id,
                    pay_fees: options.pay_fees,
                },
            )
            .await
            .map_err(|e| chained(&e))?;
        Ok(hex::encode(tx))
    }

    /// Hex of `tx`, an unsealed transaction, sealed and fee-paid.
    #[napi]
    pub async fn balance_unsealed_transaction(&self, tx: String, pay_fees: bool) -> Result<String> {
        let base = moonproof_ledger::serialize::tagged_deserialize(hex_bytes(&tx)?.as_slice())
            .map_err(|e| reason(format!("not an unsealed tx: {e}")))?;
        let out = self
            .inner
            .balance_unsealed(base, pay_fees)
            .await
            .map_err(|e| chained(&e))?;
        Ok(hex::encode(out))
    }

    /// Hex of `tx`, a sealed transaction, fee-paid.
    #[napi]
    pub async fn balance_sealed_transaction(&self, tx: String, pay_fees: bool) -> Result<String> {
        let original = moonproof_ledger::serialize::tagged_deserialize(hex_bytes(&tx)?.as_slice())
            .map_err(|e| reason(format!("not a sealed tx: {e}")))?;
        let out = self
            .inner
            .balance_sealed(original, pay_fees)
            .await
            .map_err(|e| chained(&e))?;
        Ok(hex::encode(out))
    }

    #[napi]
    pub fn sign_data(
        &self,
        #[expect(
            clippy::needless_pass_by_value,
            reason = "napi passes exported arguments by value"
        )]
        data: String,
        #[expect(
            clippy::needless_pass_by_value,
            reason = "napi passes exported arguments by value"
        )]
        options: SignDataOptions,
    ) -> Result<DappSignature> {
        let options = connector::SignDataOptions {
            encoding: options.encoding.parse().map_err(reason)?,
            key_type: options.key_type.parse().map_err(reason)?,
        };
        let out = self.inner.sign_data(&data, &options).map_err(reason)?;
        Ok(DappSignature {
            data: out.data_hex,
            signature: out.signature_hex,
            verifying_key: out.verifying_key_hex,
            scheme: out.scheme.to_owned(),
        })
    }

    /// Submit a sealed transaction; resolves once the node accepts it.
    #[napi]
    pub async fn submit_transaction(&self, tx: String) -> Result<()> {
        self.inner
            .submit_transaction(hex_bytes(&tx)?)
            .await
            .map_err(|e| chained(&e))
    }
}
