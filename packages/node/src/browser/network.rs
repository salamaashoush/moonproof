//! Browser network chain: signs/balances and submits through a connected
//! Midnight dApp wallet (`ConnectedAPI` or `@moonproof/node`'s
//! `ConnectedWallet`), proves through an HTTP proof server
//! (`HttpProofProvider`), fetches contract ZK keys lazily by URL
//! (`HttpZkConfigProvider`), and reads chain state through the indexer
//! (`IndexerPublicDataProvider`).

use std::collections::HashMap;
use std::sync::Arc;

use futures::lock::Mutex;
use js_sys::{Function, Promise, Reflect};
use moonproof_contracts::error::ContractRuntimeError;
use moonproof_contracts::providers::{
    ErasedProviders, HttpProofProvider, HttpZkConfigProvider, InMemoryPrivateStateProvider,
    IndexerPublicDataProvider, MidnightProvider, PublicDataProvider, WalletProvider,
};
use moonproof_contracts::tx_phase::{FinalizedTx, ProvenTx};
use moonproof_contracts::types::{CoinPublicKey, EncPublicKey, TransactionId};
use moonproof_indexer_client::{HttpIndexerClient, PublicDataProvider as _};
use moonproof_macros::async_trait;
use moonproof_runtime_ir::RuntimeValue;
use moonproof_testkit::{
    Account, Artifact, Error, PrivateStatePersistence, ProviderChain, ProviderFactory, Result,
    Token,
};
use moonproof_wallet::address::{
    MidnightBech32m, ShieldedCoinPublicKey, ShieldedEncryptionPublicKey, UnshieldedAddress,
};
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::JsFuture;

use super::chain::PageChain;
use super::value::error;

/// A JS function held behind a `Send + Sync` wrapper.
/// Sound on `wasm32-unknown-unknown` because the target is single-threaded.
struct PageFn(Function);

// SAFETY: wasm32-unknown-unknown has a single execution thread.
unsafe impl Send for PageFn {}
// SAFETY: as above.
unsafe impl Sync for PageFn {}

impl std::fmt::Debug for PageFn {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("PageFn(..)")
    }
}

fn js_err_message(err: &JsValue) -> String {
    err.dyn_ref::<js_sys::Error>()
        .map_or_else(|| format!("{err:?}"), |e| String::from(e.message()))
}

async fn call_async_1(func: &PageFn, arg: &JsValue) -> std::result::Result<JsValue, String> {
    let pending = func
        .0
        .call1(&JsValue::NULL, arg)
        .map_err(|e| js_err_message(&e))?;
    JsFuture::from(Promise::resolve(&pending))
        .await
        .map_err(|e| js_err_message(&e))
}

/// [`WalletProvider`] delegating `balance_tx` to the connected JS wallet's
/// `balanceUnsealedTransaction(txHex, { payFees: true })`.
#[derive(Debug)]
struct ConnectorWalletProvider {
    coin_pk: CoinPublicKey,
    enc_pk: EncPublicKey,
    balance_tx: PageFn,
}

#[async_trait]
impl WalletProvider for ConnectorWalletProvider {
    async fn balance_tx(
        &self,
        tx: ProvenTx,
        _ttl_ms: Option<i64>,
    ) -> moonproof_contracts::Result<FinalizedTx> {
        let tx_bytes = tx.to_tagged_bytes()?;
        let tx_hex = hex::encode(&tx_bytes);
        let reply = call_async_1(&self.balance_tx, &JsValue::from_str(&tx_hex))
            .await
            .map_err(|message| ContractRuntimeError::Provider {
                provider: "wallet",
                message: format!("balanceUnsealedTransaction failed: {message}"),
            })?;
        let sealed_hex = reply
            .as_string()
            .ok_or_else(|| ContractRuntimeError::Provider {
                provider: "wallet",
                message: "balanceUnsealedTransaction did not return a hex string".to_owned(),
            })?;
        let trimmed = sealed_hex.strip_prefix("0x").unwrap_or(&sealed_hex);
        let sealed_bytes = hex::decode(trimmed).map_err(|e| ContractRuntimeError::Provider {
            provider: "wallet",
            message: format!("balanceUnsealedTransaction returned invalid hex: {e}"),
        })?;
        FinalizedTx::from_tagged_bytes(&sealed_bytes)
    }

    fn coin_public_key(&self) -> CoinPublicKey {
        self.coin_pk
    }

    fn encryption_public_key(&self) -> EncPublicKey {
        self.enc_pk
    }
}

/// [`MidnightProvider`] delegating `submit_tx` to the connected JS wallet's
/// `submitTransaction(txHex)` and deriving the Midnight transaction hash
/// locally so `IndexerPublicDataProvider::watch_for_tx_data` can track it.
#[derive(Debug)]
struct ConnectorMidnightProvider {
    submit_tx: PageFn,
}

#[async_trait]
impl MidnightProvider for ConnectorMidnightProvider {
    async fn submit_tx(&self, tx: FinalizedTx) -> moonproof_contracts::Result<TransactionId> {
        let bytes = tx.to_tagged_bytes()?;
        let tx_hash = moonproof_utils::sha256_hex(&bytes);
        let tx_hex = hex::encode(&bytes);
        call_async_1(&self.submit_tx, &JsValue::from_str(&tx_hex))
            .await
            .map_err(|message| ContractRuntimeError::Provider {
                provider: "midnight",
                message: format!("submitTransaction failed: {message}"),
            })?;
        Ok(TransactionId::new(tx_hash))
    }
}

/// Opt-in browser storage persistence (`localStorage` / `sessionStorage` or
/// any `{ get(key), set(key, value) }` adapter) storing serialized
/// `RuntimeValue`s losslessly as JSON.
struct JsPrivateStatePersistence {
    prefix: String,
    get_item: PageFn,
    set_item: PageFn,
}

impl JsPrivateStatePersistence {
    fn key(&self, network_id: &str, address: &str) -> String {
        format!("{}{network_id}:{address}", self.prefix)
    }
}

impl PrivateStatePersistence for JsPrivateStatePersistence {
    fn load(&self, network_id: &str, address: &str) -> Result<Option<RuntimeValue>> {
        let key = self.key(network_id, address);
        let raw = self
            .get_item
            .0
            .call1(&JsValue::NULL, &JsValue::from_str(&key))
            .map_err(|e| Error::Network {
                network: network_id.to_owned(),
                message: format!("reading private state `{key}`: {}", js_err_message(&e)),
            })?;
        if raw.is_null() || raw.is_undefined() {
            return Ok(None);
        }
        let text = raw.as_string().ok_or_else(|| Error::Network {
            network: network_id.to_owned(),
            message: format!("stored private state `{key}` is not a string"),
        })?;
        let val: RuntimeValue = serde_json::from_str(&text).map_err(|e| Error::Network {
            network: network_id.to_owned(),
            message: format!("decoding private state `{key}`: {e}"),
        })?;
        Ok(Some(val))
    }

    fn save(&self, network_id: &str, address: &str, value: &RuntimeValue) -> Result<()> {
        let key = self.key(network_id, address);
        let text = serde_json::to_string(value).map_err(|e| Error::Network {
            network: network_id.to_owned(),
            message: format!("encoding private state `{key}`: {e}"),
        })?;
        self.set_item
            .0
            .call2(
                &JsValue::NULL,
                &JsValue::from_str(&key),
                &JsValue::from_str(&text),
            )
            .map_err(|e| Error::Network {
                network: network_id.to_owned(),
                message: format!("saving private state `{key}`: {}", js_err_message(&e)),
            })?;
        Ok(())
    }
}

struct BrowserProviderFactory {
    network_id: String,
    proof_server_url: String,
    indexer: HttpIndexerClient,
    public_data: Arc<IndexerPublicDataProvider>,
    wallet: Arc<ConnectorWalletProvider>,
    midnight: Arc<ConnectorMidnightProvider>,
    zk_url_resolver: Option<PageFn>,
    unshielded_balances: Option<PageFn>,
    account_user_address: [u8; 32],
    providers_cache: Mutex<HashMap<String, Arc<ErasedProviders>>>,
}

impl BrowserProviderFactory {
    fn resolve_zk_url(&self, artifact: &Artifact) -> Result<String> {
        if let Some(ref resolver) = self.zk_url_resolver {
            let val = resolver
                .0
                .call1(&JsValue::NULL, &JsValue::from_str(artifact.name()))
                .map_err(|e| Error::Deploy {
                    contract: artifact.name().to_owned(),
                    message: format!("resolving zkConfigUrl: {}", js_err_message(&e)),
                })?;
            if let Some(url) = val.as_string() {
                return Ok(url);
            }
        }
        artifact
            .url()
            .map(ToOwned::to_owned)
            .ok_or_else(|| Error::Deploy {
                contract: artifact.name().to_owned(),
                message: "no ZK artifact URL for this contract: load it with load(url) or pass zkConfigUrl to connect()".to_owned(),
            })
    }
}

#[async_trait]
impl ProviderFactory for BrowserProviderFactory {
    async fn providers_for(&self, artifact: &Artifact) -> Result<Arc<ErasedProviders>> {
        let url = self.resolve_zk_url(artifact)?;
        let cache_key = format!("{}@{url}", artifact.name());
        let mut cache = self.providers_cache.lock().await;
        if let Some(found) = cache.get(&cache_key) {
            return Ok(Arc::clone(found));
        }

        let zk_config = Arc::new(
            HttpZkConfigProvider::new(&url)
                .with_preloaded_verifier_keys(artifact.verifier_keys().clone()),
        );
        let proof = Arc::new(
            HttpProofProvider::new(&self.proof_server_url).with_zk_config(zk_config.clone()),
        );
        let providers = Arc::new(
            ErasedProviders::builder()
                .private_state(Arc::new(InMemoryPrivateStateProvider::new()))
                .public_data(Arc::clone(&self.public_data) as Arc<dyn PublicDataProvider>)
                .zk_config(zk_config)
                .proof(proof)
                .wallet(Arc::clone(&self.wallet) as Arc<dyn WalletProvider>)
                .midnight(Arc::clone(&self.midnight) as Arc<dyn MidnightProvider>)
                .build(),
        );
        cache.insert(cache_key, Arc::clone(&providers));
        Ok(providers)
    }

    async fn current_time_secs(&self) -> Result<u64> {
        if let Ok(Some(block)) = self.indexer.block(None).await
            && let Ok(secs) = u64::try_from(block.timestamp)
            && secs > 0
        {
            // Indexer timestamps may be in milliseconds or seconds.
            return Ok(if secs > 100_000_000_000 {
                secs / 1000
            } else {
                secs
            });
        }
        let secs = moonproof_utils::rt::SystemTime::now()
            .duration_since(moonproof_utils::rt::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        Ok(secs)
    }

    async fn user_balance(&self, user: [u8; 32], token: Token) -> Result<Option<u128>> {
        if user != self.account_user_address {
            return Ok(None);
        }
        let Token::Unshielded(token_bytes) = token else {
            return Ok(None);
        };
        let Some(ref fetch_balances) = self.unshielded_balances else {
            return Ok(None);
        };
        let pending = fetch_balances
            .0
            .call0(&JsValue::NULL)
            .map_err(|e| Error::Network {
                network: self.network_id.clone(),
                message: format!("getUnshieldedBalances failed: {}", js_err_message(&e)),
            })?;
        let map = JsFuture::from(Promise::resolve(&pending))
            .await
            .map_err(|e| Error::Network {
                network: self.network_id.clone(),
                message: format!("getUnshieldedBalances failed: {}", js_err_message(&e)),
            })?;
        let token_hex = hex::encode(token_bytes);
        let raw = Reflect::get(&map, &JsValue::from_str(&token_hex)).unwrap_or(JsValue::UNDEFINED);
        if raw.is_undefined() || raw.is_null() {
            return Ok(Some(0));
        }
        if raw.is_bigint() {
            let bal = u128::try_from(raw).map_err(|_| Error::Network {
                network: self.network_id.clone(),
                message: "wallet balance is outside u128 range".to_owned(),
            })?;
            return Ok(Some(bal));
        }
        if let Some(s) = raw.as_string() {
            let bal: u128 = s.parse().map_err(|e| Error::Network {
                network: self.network_id.clone(),
                message: format!("wallet balance `{s}` is not a u128: {e}"),
            })?;
            return Ok(Some(bal));
        }
        Ok(Some(0))
    }
}

fn parse_coin_pk(s: &str) -> std::result::Result<CoinPublicKey, JsValue> {
    let trimmed = s.strip_prefix("0x").unwrap_or(s);
    if let Ok(pk) = ShieldedCoinPublicKey::from_hex(trimmed) {
        return Ok(CoinPublicKey(pk.0));
    }
    let bech = MidnightBech32m::parse(s)
        .map_err(|e| error(format!("invalid shieldedCoinPublicKey `{s}`: {e}")))?;
    let pk = ShieldedCoinPublicKey::decode(&bech)
        .map_err(|e| error(format!("invalid shieldedCoinPublicKey `{s}`: {e}")))?;
    Ok(CoinPublicKey(pk.0))
}

fn parse_enc_pk(s: &str) -> std::result::Result<EncPublicKey, JsValue> {
    let trimmed = s.strip_prefix("0x").unwrap_or(s);
    if let Ok(pk) = ShieldedEncryptionPublicKey::from_hex(trimmed) {
        return Ok(EncPublicKey(pk.0));
    }
    let bech = MidnightBech32m::parse(s)
        .map_err(|e| error(format!("invalid shieldedEncryptionPublicKey `{s}`: {e}")))?;
    let pk = ShieldedEncryptionPublicKey::decode(&bech)
        .map_err(|e| error(format!("invalid shieldedEncryptionPublicKey `{s}`: {e}")))?;
    Ok(EncPublicKey(pk.0))
}

fn parse_unshielded_address(s: &str) -> std::result::Result<([u8; 32], String), JsValue> {
    let trimmed = s.strip_prefix("0x").unwrap_or(s);
    if let Ok(addr) = UnshieldedAddress::from_hex(trimmed) {
        return Ok((addr.0, s.to_owned()));
    }
    let addr = UnshieldedAddress::parse(s)
        .map_err(|e| error(format!("invalid unshieldedAddress `{s}`: {e}")))?;
    Ok((addr.0, s.to_owned()))
}

fn required_string(obj: &JsValue, field: &str) -> std::result::Result<String, JsValue> {
    Reflect::get(obj, &JsValue::from_str(field))?
        .as_string()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| error(format!("connect: missing required string `{field}`")))
}

fn required_fn(obj: &JsValue, field: &str) -> std::result::Result<PageFn, JsValue> {
    Reflect::get(obj, &JsValue::from_str(field))?
        .dyn_into::<Function>()
        .map(PageFn)
        .map_err(|_| error(format!("connect: missing required function `{field}`")))
}

fn optional_fn(obj: &JsValue, field: &str) -> std::result::Result<Option<PageFn>, JsValue> {
    let val = Reflect::get(obj, &JsValue::from_str(field))?;
    if val.is_undefined() || val.is_null() {
        return Ok(None);
    }
    val.dyn_into::<Function>()
        .map(|f| Some(PageFn(f)))
        .map_err(|_| error(format!("connect: `{field}` must be a function")))
}

/// Build a network [`PageChain`] wired to a connected browser wallet,
/// HTTP proof server, indexer, and optional private-state persistence.
/// Called by `browser.js`'s `connect(wallet, options?)`.
#[wasm_bindgen::prelude::wasm_bindgen(js_name = "connectNetwork")]
pub fn connect_network(config: &JsValue) -> std::result::Result<PageChain, JsValue> {
    let network_id = required_string(config, "networkId")?;
    let indexer_url = required_string(config, "indexerUrl")?;
    let proof_server_url = required_string(config, "proofServerUrl")?;
    let coin_pk = parse_coin_pk(&required_string(config, "coinPublicKey")?)?;
    let enc_pk = parse_enc_pk(&required_string(config, "encryptionPublicKey")?)?;
    let (user_address, bech32_addr) =
        parse_unshielded_address(&required_string(config, "unshieldedAddress")?)?;
    let account_name = Reflect::get(config, &JsValue::from_str("accountName"))?
        .as_string()
        .unwrap_or_else(|| "wallet".to_owned());

    let balance_tx = required_fn(config, "balanceTx")?;
    let submit_tx = required_fn(config, "submitTx")?;
    let zk_url_resolver = optional_fn(config, "resolveZkUrl")?;
    let unshielded_balances = optional_fn(config, "getUnshieldedBalances")?;

    let indexer = HttpIndexerClient::new(&indexer_url)
        .map_err(|e| error(format!("connect: invalid indexerUrl `{indexer_url}`: {e}")))?;
    let public_data = Arc::new(
        IndexerPublicDataProvider::new(&indexer_url)
            .map_err(|e| error(format!("connect: invalid indexerUrl `{indexer_url}`: {e}")))?,
    );
    let wallet = Arc::new(ConnectorWalletProvider {
        coin_pk,
        enc_pk,
        balance_tx,
    });
    let midnight = Arc::new(ConnectorMidnightProvider { submit_tx });
    let account = Account::from_public(&account_name, bech32_addr, user_address, coin_pk);

    let factory = Arc::new(BrowserProviderFactory {
        network_id: network_id.clone(),
        proof_server_url,
        indexer,
        public_data,
        wallet,
        midnight,
        zk_url_resolver,
        unshielded_balances,
        account_user_address: user_address,
        providers_cache: Mutex::new(HashMap::new()),
    });

    let mut chain = ProviderChain::new(&network_id, &network_id, account, factory);

    let storage_get = optional_fn(config, "storageGet")?;
    let storage_set = optional_fn(config, "storageSet")?;
    if let (Some(get_item), Some(set_item)) = (storage_get, storage_set) {
        let prefix = Reflect::get(config, &JsValue::from_str("storagePrefix"))?
            .as_string()
            .unwrap_or_else(|| "moonproof:private-state:".to_owned());
        chain = chain.with_persistence(Arc::new(JsPrivateStatePersistence {
            prefix,
            get_item,
            set_item,
        }));
    }

    Ok(PageChain::from_chain(Arc::new(chain)))
}
