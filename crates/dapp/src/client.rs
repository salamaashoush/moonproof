//! Unified, declarative Rust client for driving Compact contracts on EITHER
//! the in-process Moonproof simulator OR a live Midnight network (indexer +
//! node + optional proof server + optional signing wallet).
//!
//! Consumers construct one [`Client`] via [`Client::simulator`] or
//! [`Client::network`] and interact through [`ContractHandle`] without ever
//! importing internal Moonproof crates or duplicating simulator/network code.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;

use futures_util::{Stream, StreamExt};
use moonproof_contracts::providers::{
    ContractModule, ContractModuleProvider, ContractModuleRegistry, ErasedProviders,
    FacadeWalletProvider, FileSystemZkConfigProvider, HasContractModules, HasPrivateState,
    HasPublicData, HasWallet, HttpProofProvider, InMemoryPrivateStateProvider,
    InProcessProofProvider, IndexerPublicDataProvider, NodeClientMidnightProvider,
    PrivateStateProvider, ProofProvider, ProveTxConfig, PublicDataProvider, WalletProvider,
    ZkConfigProvider,
};
use moonproof_contracts::tx_interfaces::CallOptions;
use moonproof_contracts::types::{
    CircuitId, CoinPublicKey, ContractAddress, ContractStateStreamStart, EncPublicKey,
    TransactionId, TxStatus,
};
use moonproof_contracts::unproven_call_tx::{create_unproven_call_tx, BuildCallOptions};
use moonproof_contracts::{
    find_deployed_contract, FeeBalancingConfig, FindDeployedContractOptions, ProvenTx,
};
use moonproof_ledger::base_crypto::hash::HashOutput;
use moonproof_ledger::base_crypto::time::Timestamp;
use moonproof_ledger::ledger::structure::INITIAL_PARAMETERS;
use moonproof_ledger::onchain_runtime::state::ContractState;
use moonproof_ledger::serialize::{tagged_serialize, Serializable as _};
use moonproof_ledger::storage::db::InMemoryDB;
use moonproof_ledger::zswap::ledger::State as ZswapChainState;
use moonproof_prover::{EngineProvingProvider, ProverEngine};
use moonproof_runtime::witnesses::Witnesses;
use moonproof_runtime::IrExecutable;
use moonproof_runtime_ir::RuntimeValue;
use moonproof_testkit::{Account, Artifact, Chain, ContractId};
use moonproof_wallet::session::{
    connect_node, derive_wallet, network_id_for_chain_kind, ttl_from, ConnectedWallet,
    NetworkConfig, ProvingBackend, WalletSession,
};
use rand::rngs::OsRng;
use tokio::sync::Mutex;
use zeroize::Zeroizing;

use crate::crypto::{historic_merkle_path_from_state, owner_either_coin_pk};
use crate::error::{SdkError, SdkResult};
use crate::keystore::{seed_from_hex, seed_from_mnemonic};
use crate::tx::{sealed_tx_hash_hex, BalancedTx};
use crate::witness::{DynWitnesses, NoWitnesses};

/// Snapshot of a contract's public state + Zswap state + ledger parameters,
/// tagged-serialized for off-chain / browser proof generation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContractSnapshot {
    /// Lowercase 64-char hex contract address.
    pub address: String,
    /// Tagged-serialized `ZswapChainState` bytes.
    pub zswap_chain_state_bytes: Vec<u8>,
    /// Tagged-serialized `ContractState` bytes.
    pub contract_state_bytes: Vec<u8>,
    /// Tagged-serialized `LedgerParameters` bytes.
    pub ledger_parameters_bytes: Vec<u8>,
}

/// Boxed stream of live [`ContractState`] updates from the indexer.
pub type ContractStateStream =
    Pin<Box<dyn Stream<Item = SdkResult<ContractState<InMemoryDB>>> + Send>>;

/// Declarative builder for a simulator [`Client`].
#[derive(Debug, Clone)]
pub struct SimulatorBuilder {
    account_name: String,
    managed_dir: Option<PathBuf>,
}

impl Default for SimulatorBuilder {
    fn default() -> Self {
        Self {
            account_name: "default".to_owned(),
            managed_dir: None,
        }
    }
}

impl SimulatorBuilder {
    /// Set the default simulator account name (deterministic key derivation).
    #[must_use]
    pub fn account(mut self, name: impl Into<String>) -> Self {
        self.account_name = name.into();
        self
    }

    /// Set the directory containing compiled `managed/<contract>/` artifacts.
    #[must_use]
    pub fn managed_dir(mut self, dir: impl Into<PathBuf>) -> Self {
        self.managed_dir = Some(dir.into());
        self
    }

    /// Build the in-process simulator [`Client`].
    pub fn build(self) -> SdkResult<Client> {
        let chain = Chain::simulator();
        let owner = Account::named(None, &self.account_name)?;
        Ok(Client {
            inner: Arc::new(ClientInner {
                managed_dir: self.managed_dir,
                backend: Backend::Simulator(Box::new(SimulatorState {
                    chain,
                    owner,
                    call_lock: Mutex::new(()),
                })),
            }),
        })
    }
}

/// Declarative builder for a live-network [`Client`].
#[derive(Clone)]
pub struct NetworkBuilder {
    indexer_uri: String,
    node_ws_url: String,
    network_id: String,
    proof_server_url: Option<String>,
    wallet_mnemonic: Option<Zeroizing<String>>,
    wallet_seed_hex: Option<Zeroizing<String>>,
    wallet_seed_bytes: Option<Zeroizing<Vec<u8>>>,
    managed_dir: Option<PathBuf>,
}

impl std::fmt::Debug for NetworkBuilder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NetworkBuilder")
            .field("indexer_uri", &self.indexer_uri)
            .field("node_ws_url", &self.node_ws_url)
            .field("network_id", &self.network_id)
            .field("proof_server_url", &self.proof_server_url)
            .field(
                "has_wallet",
                &(self.wallet_mnemonic.is_some()
                    || self.wallet_seed_hex.is_some()
                    || self.wallet_seed_bytes.is_some()),
            )
            .field("managed_dir", &self.managed_dir)
            .finish()
    }
}

impl NetworkBuilder {
    /// Set the Midnight node WebSocket endpoint (e.g. `ws://127.0.0.1:9944`).
    #[must_use]
    pub fn node_ws(mut self, url: impl Into<String>) -> Self {
        self.node_ws_url = url.into();
        self
    }

    /// Set the Midnight network id (`undeployed`, `preview`, `preprod`, ...).
    #[must_use]
    pub fn network_id(mut self, id: impl Into<String>) -> Self {
        self.network_id = id.into();
        self
    }

    /// Optionally configure an external HTTP proof server. When `None`, the
    /// client proves circuits in-process via `ProverEngine`.
    #[must_use]
    pub fn proof_server(mut self, url: Option<String>) -> Self {
        self.proof_server_url = url.filter(|u| !u.trim().is_empty());
        self
    }

    /// Configure the signing wallet from a BIP39 mnemonic phrase.
    #[must_use]
    pub fn wallet_mnemonic(mut self, phrase: Option<String>) -> Self {
        self.wallet_mnemonic = phrase.filter(|s| !s.trim().is_empty()).map(Zeroizing::new);
        self
    }

    /// Configure the signing wallet from a hex-encoded seed.
    #[must_use]
    pub fn wallet_seed_hex(mut self, hex_seed: Option<String>) -> Self {
        self.wallet_seed_hex = hex_seed
            .filter(|s| !s.trim().is_empty())
            .map(Zeroizing::new);
        self
    }

    /// Configure the signing wallet from raw seed bytes.
    #[must_use]
    pub fn wallet_seed_bytes(mut self, bytes: Vec<u8>) -> Self {
        self.wallet_seed_bytes = Some(Zeroizing::new(bytes));
        self
    }

    /// Set the directory containing compiled `managed/<contract>/` ZK artifacts.
    #[must_use]
    pub fn managed_dir(mut self, dir: impl Into<PathBuf>) -> Self {
        self.managed_dir = Some(dir.into());
        self
    }

    /// Connect to the configured Midnight network.
    ///
    /// If no wallet mnemonic/seed is supplied, the client opens in read-only
    /// mode (indexer queries and live state subscriptions work; write calls and
    /// transaction balancing return [`SdkError::Config`]).
    pub async fn build(self) -> SdkResult<Client> {
        let public_data = Arc::new(
            IndexerPublicDataProvider::new(&self.indexer_uri)
                .map_err(|e| SdkError::Config(format!("invalid indexer URI: {e}")))?,
        );

        let proving_backend = match &self.proof_server_url {
            Some(url) => ProvingBackend::HttpServer {
                base_url: url.clone(),
            },
            None => ProvingBackend::InProcess,
        };

        let network_cfg = NetworkConfig {
            name: self.network_id.clone(),
            indexer_http: self.indexer_uri.clone(),
            node_ws: self.node_ws_url.clone(),
            proof_server_url: self.proof_server_url.clone(),
            proof_server_remote_url: None,
            network_id: network_id_for_chain_kind(&self.network_id, &self.network_id),
            chain_kind: self.network_id.clone(),
        };

        let seed = if let Some(bytes) = self.wallet_seed_bytes {
            Some(bytes)
        } else if let Some(mnemonic) = self.wallet_mnemonic {
            Some(seed_from_mnemonic(&mnemonic)?)
        } else if let Some(seed_hex) = self.wallet_seed_hex {
            Some(seed_from_hex(&seed_hex)?)
        } else {
            None
        };

        let network_id = network_cfg.network_id.to_string();
        let connected_wallet = if let Some(seed_bytes) = seed {
            let wallet = derive_wallet(&seed_bytes, &network_cfg)
                .map_err(|e| SdkError::Config(format!("derive wallet: {e}")))?;
            let node = connect_node(&network_cfg)
                .await
                .map_err(|e| SdkError::Chain(format!("connect node: {e}")))?;
            let session = WalletSession {
                network: network_cfg,
                wallet,
                node,
            };
            let connected = ConnectedWallet::open(session, proving_backend.clone())
                .await
                .map_err(|e| SdkError::Chain(format!("sync wallet: {e}")))?;
            Some(connected)
        } else {
            None
        };

        Ok(Client {
            inner: Arc::new(ClientInner {
                managed_dir: self.managed_dir,
                backend: Backend::Network(Box::new(NetworkState {
                    indexer_uri: self.indexer_uri,
                    network_id,
                    public_data,
                    connected_wallet,
                    proving_backend,
                    write_lock: Mutex::new(()),
                    callees: Arc::new(std::sync::RwLock::new(HashMap::new())),
                })),
            }),
        })
    }
}

/// High-level, cloneable Midnight client abstracting Simulator and Network modes
/// behind one ergonomic API.
#[derive(Clone)]
pub struct Client {
    inner: Arc<ClientInner>,
}

impl std::fmt::Debug for Client {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Client")
            .field("endpoint", &self.endpoint_label())
            .field("is_simulator", &self.is_simulator())
            .finish_non_exhaustive()
    }
}

struct ClientInner {
    managed_dir: Option<PathBuf>,
    backend: Backend,
}

enum Backend {
    Simulator(Box<SimulatorState>),
    Network(Box<NetworkState>),
}

struct SimulatorState {
    chain: Chain,
    owner: Account,
    call_lock: Mutex<()>,
}

type CalleeMap =
    std::sync::RwLock<HashMap<ContractAddress, (String, Arc<moonproof_runtime_ir::ir::RuntimeIr>)>>;
type CalleeResolution = (
    Option<Arc<dyn ContractModuleProvider>>,
    Vec<Arc<dyn ZkConfigProvider>>,
);

struct NetworkState {
    indexer_uri: String,
    network_id: String,
    public_data: Arc<IndexerPublicDataProvider>,
    connected_wallet: Option<Arc<ConnectedWallet>>,
    proving_backend: ProvingBackend,
    write_lock: Mutex<()>,
    /// Deployed sibling contracts attached to or registered with this client,
    /// used automatically for cross-contract call resolution and proving.
    callees: Arc<CalleeMap>,
}

impl Client {
    /// Start building an in-process simulator client.
    #[must_use]
    pub fn simulator() -> SimulatorBuilder {
        SimulatorBuilder::default()
    }

    /// Start building a live Midnight network client pointed at `indexer_uri`.
    #[must_use]
    pub fn network(indexer_uri: impl Into<String>) -> NetworkBuilder {
        NetworkBuilder {
            indexer_uri: indexer_uri.into(),
            node_ws_url: "ws://127.0.0.1:9944".to_owned(),
            network_id: "undeployed".to_owned(),
            proof_server_url: None,
            wallet_mnemonic: None,
            wallet_seed_hex: None,
            wallet_seed_bytes: None,
            managed_dir: None,
        }
    }

    /// `true` when backed by the in-process simulator.
    #[must_use]
    pub fn is_simulator(&self) -> bool {
        matches!(self.inner.backend, Backend::Simulator(_))
    }

    /// `true` when backed by a live Midnight network.
    #[must_use]
    pub fn is_network(&self) -> bool {
        matches!(self.inner.backend, Backend::Network(_))
    }

    /// Human-readable endpoint label (for logs and status endpoints).
    #[must_use]
    pub fn endpoint_label(&self) -> String {
        match &self.inner.backend {
            Backend::Simulator(_) => "moonproof:simulator".to_owned(),
            Backend::Network(net) => format!("moonproof:{}", net.indexer_uri),
        }
    }

    /// Probe connectivity. Returns `Ok(true)` on simulator; queries the
    /// indexer's latest protocol version on network.
    pub async fn health_check(&self) -> SdkResult<bool> {
        match &self.inner.backend {
            Backend::Simulator(_) => Ok(true),
            Backend::Network(net) => {
                let version = net
                    .public_data
                    .query_latest_protocol_version()
                    .await
                    .map_err(|e| SdkError::Chain(format!("indexer health probe: {e}")))?;
                Ok(version > 0)
            }
        }
    }

    /// The 32-byte coin public key of this client's default owner/wallet account.
    pub fn owner_coin_public_key(&self) -> SdkResult<[u8; 32]> {
        match &self.inner.backend {
            Backend::Simulator(sim) => Ok(sim.owner.coin_public_key().0),
            Backend::Network(net) => {
                let connected = net.connected_wallet.as_ref().ok_or_else(|| {
                    SdkError::Config(
                        "signing wallet required to derive owner coin public key".to_owned(),
                    )
                })?;
                Ok(connected
                    .session()
                    .wallet
                    .zswap_secret_keys()
                    .coin_public_key()
                    .0
                     .0)
            }
        }
    }

    /// `OpenZeppelin` `Either<ZswapCoinPublicKey, ContractAddress>` constructor
    /// argument naming this client's default owner/wallet coin public key.
    pub fn owner_either_arg(&self) -> SdkResult<RuntimeValue> {
        Ok(owner_either_coin_pk(self.owner_coin_public_key()?))
    }

    /// Load a compiled contract [`Artifact`] from `<managed_dir>/<name>`.
    pub fn load_artifact(&self, contract_name: &str) -> SdkResult<Artifact> {
        let dir = self
            .inner
            .managed_dir
            .as_ref()
            .ok_or_else(|| {
                SdkError::Config(format!(
                    "managed_dir not configured; cannot load artifact `{contract_name}`"
                ))
            })?
            .join(contract_name);
        Artifact::from_dir(contract_name, &dir).map_err(|e| {
            SdkError::Config(format!(
                "loading Compact artifact `{contract_name}` from {}: {e}",
                dir.display()
            ))
        })
    }

    /// Deploy a contract artifact on the simulator and return a unified
    /// [`ContractHandle`].
    pub async fn deploy_artifact(
        &self,
        artifact: &Artifact,
        args: RuntimeValue,
        witnesses: Arc<dyn Witnesses>,
    ) -> SdkResult<ContractHandle> {
        match &self.inner.backend {
            Backend::Simulator(sim) => {
                let _guard = sim.call_lock.lock().await;
                let id = sim
                    .chain
                    .deploy(
                        artifact,
                        args,
                        witnesses.clone(),
                        RuntimeValue::Null,
                        &sim.owner,
                    )
                    .await?;
                let address = sim.chain.address(id).await?;
                Ok(ContractHandle {
                    client: self.clone(),
                    contract_name: artifact.name().to_owned(),
                    address,
                    target: HandleTarget::Simulator { id },
                })
            }
            Backend::Network(_) => Err(SdkError::Unsupported {
                backend: "network",
                operation: "deploy_artifact (use `moonproof deploy` and `Client::attach`)",
            }),
        }
    }

    /// Deploy a contract from embedded `runtime-ir.cbor` bytes on the simulator
    /// and return a unified [`ContractHandle`].
    ///
    /// If `managed_dir` is configured and contains `<managed_dir>/<contract_name>`,
    /// loads the full artifact (including verifier keys) from disk; otherwise
    /// constructs the [`Artifact`] purely in memory from `runtime_ir_cbor` with
    /// zero disk files required.
    pub async fn deploy_from_ir(
        &self,
        contract_name: &str,
        runtime_ir_cbor: &[u8],
        args: RuntimeValue,
        witnesses: Arc<dyn Witnesses>,
    ) -> SdkResult<ContractHandle> {
        let artifact = match &self.inner.managed_dir {
            Some(dir) if dir.join(contract_name).is_dir() => self.load_artifact(contract_name)?,
            _ => Artifact::from_bytes(contract_name, runtime_ir_cbor, HashMap::new())?,
        };
        self.deploy_artifact(&artifact, args, witnesses).await
    }

    /// Deploy a contract by name from `managed_dir` on the simulator.
    pub async fn deploy(
        &self,
        contract_name: &str,
        args: RuntimeValue,
        witnesses: Arc<dyn Witnesses>,
    ) -> SdkResult<ContractHandle> {
        let artifact = self.load_artifact(contract_name)?;
        self.deploy_artifact(&artifact, args, witnesses).await
    }

    /// Deploy a contract without witnesses by name from `managed_dir` on the simulator.
    pub async fn deploy_stateless(
        &self,
        contract_name: &str,
        args: RuntimeValue,
    ) -> SdkResult<ContractHandle> {
        self.deploy(contract_name, args, Arc::new(NoWitnesses))
            .await
    }

    /// Attach to an already-deployed contract on a live network, returning the
    /// same [`ContractHandle`] type as [`Self::deploy`].
    ///
    /// Also registers the contract's IR under its address so any other contract
    /// attached to this [`Client`] can invoke it via Compact cross-contract
    /// calls without extra wiring.
    pub fn attach(
        &self,
        contract_name: impl Into<String>,
        address_hex: impl Into<String>,
        runtime_ir_cbor: &[u8],
        witnesses: Arc<dyn Witnesses>,
    ) -> SdkResult<ContractHandle> {
        let name = contract_name.into();
        let addr = address_hex.into();
        let addr_bytes = decode_hex32(&name, &addr)?;
        let executable = Arc::new(
            IrExecutable::from_cbor_slice(runtime_ir_cbor, Arc::new(DynWitnesses::new(witnesses)))
                .map_err(|e| SdkError::Chain(format!("load IR for `{name}`: {e}")))?,
        );
        if let Backend::Network(net) = &self.inner.backend {
            let mut guard = net
                .callees
                .write()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            guard.insert(
                ContractAddress(HashOutput(addr_bytes)),
                (name.clone(), Arc::new(executable.ir().clone())),
            );
        }
        Ok(ContractHandle {
            client: self.clone(),
            contract_name: name,
            address: addr,
            target: HandleTarget::Network { executable },
        })
    }

    /// Explicitly register a cross-contract callee address and its compiled IR
    /// on a live network [`Client`] without creating a full [`ContractHandle`].
    pub fn register_callee(
        &self,
        contract_name: impl Into<String>,
        address_hex: impl Into<String>,
        runtime_ir_cbor: &[u8],
    ) -> SdkResult<()> {
        let name = contract_name.into();
        let addr = address_hex.into();
        let addr_bytes = decode_hex32(&name, &addr)?;
        let executable = IrExecutable::from_cbor_slice(runtime_ir_cbor, Arc::new(NoWitnesses))
            .map_err(|e| SdkError::Chain(format!("load IR for callee `{name}`: {e}")))?;
        if let Backend::Network(net) = &self.inner.backend {
            let mut guard = net
                .callees
                .write()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            guard.insert(
                ContractAddress(HashOutput(addr_bytes)),
                (name, Arc::new(executable.ir().clone())),
            );
        }
        Ok(())
    }

    /// Current chain clock in seconds since Unix epoch.
    pub async fn now(&self) -> SdkResult<u64> {
        match &self.inner.backend {
            Backend::Simulator(sim) => Ok(sim.chain.now().await),
            Backend::Network(net) => {
                if let Some(connected) = &net.connected_wallet {
                    Ok(connected.facade().await.chain_tip_ts().to_secs())
                } else {
                    Ok(std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map_or(0, |d| d.as_secs()))
                }
            }
        }
    }

    /// Advance the simulator block clock by `seconds` (useful for testing
    /// `blockTimeGte` / `blockTimeLte` predicates).
    pub async fn advance_time(&self, seconds: u64) -> SdkResult<()> {
        match &self.inner.backend {
            Backend::Simulator(sim) => {
                let _guard = sim.call_lock.lock().await;
                sim.chain.advance(seconds).await;
                Ok(())
            }
            Backend::Network(_) => Err(SdkError::Unsupported {
                backend: "network",
                operation: "advance_time",
            }),
        }
    }

    /// Query the latest on-chain [`ContractState`] by address on a live network.
    pub async fn query_contract_state(
        &self,
        address_hex: &str,
    ) -> SdkResult<Option<ContractState<InMemoryDB>>> {
        match &self.inner.backend {
            Backend::Simulator(_) => Err(SdkError::Unsupported {
                backend: "simulator",
                operation: "query_contract_state by address (use ContractHandle::state)",
            }),
            Backend::Network(net) => {
                let bytes = decode_hex32("contract address", address_hex)?;
                let addr = ContractAddress(HashOutput(bytes));
                net.public_data
                    .query_contract_state(&addr, None)
                    .await
                    .map_err(|e| {
                        SdkError::Chain(format!("query_contract_state({address_hex}): {e}"))
                    })
            }
        }
    }

    /// Subscribe to live [`ContractState`] updates from the indexer (network mode).
    pub async fn watch_contract_state(
        &self,
        address_hex: &str,
        start: ContractStateStreamStart,
    ) -> SdkResult<ContractStateStream> {
        match &self.inner.backend {
            Backend::Simulator(_) => Err(SdkError::Unsupported {
                backend: "simulator",
                operation: "watch_contract_state",
            }),
            Backend::Network(net) => {
                let bytes = decode_hex32("contract address", address_hex)?;
                let addr = ContractAddress(HashOutput(bytes));
                let raw = net
                    .public_data
                    .contract_state_stream(&addr, start)
                    .await
                    .map_err(|e| SdkError::Chain(format!("contract_state_stream: {e}")))?;
                let mapped = raw.map(|item| item.map_err(|e| SdkError::Chain(e.to_string())));
                Ok(Box::pin(mapped))
            }
        }
    }

    /// Balance and seal a holder-proven [`ProvenTx`] using the client's signing
    /// wallet (network mode).
    pub async fn balance_proven_tx(&self, proven_tx: ProvenTx) -> SdkResult<BalancedTx> {
        let net = self.require_network("balance_proven_tx")?;
        let connected = net.require_wallet()?;
        let wire_bytes = connected
            .balance_unsealed(proven_tx.into_inner(), true)
            .await
            .map_err(|e| SdkError::Tx(format!("balance proven tx: {e}")))?;
        let tx_hash = sealed_tx_hash_hex(&wire_bytes)?;
        Ok(BalancedTx {
            wire_bytes,
            tx_hash,
        })
    }

    /// Submit a balanced, sealed transaction to the Midnight node and return
    /// its lowercase hex transaction hash.
    pub async fn submit_balanced_tx(&self, tx: BalancedTx) -> SdkResult<String> {
        let net = self.require_network("submit_balanced_tx")?;
        let connected = net.require_wallet()?;
        let hash = tx.tx_hash;
        connected
            .submit_transaction(tx.wire_bytes)
            .await
            .map_err(|e| SdkError::Tx(format!("submit transaction: {e}")))?;
        Ok(hash)
    }

    /// Wait for the indexer to observe finalization of `tx_hash` and return its
    /// final [`TxStatus`].
    pub async fn watch_tx_status(&self, tx_hash: &str) -> SdkResult<TxStatus> {
        let net = self.require_network("watch_tx_status")?;
        let finalized = net
            .public_data
            .watch_for_tx_data(&TransactionId::new(tx_hash.to_owned()))
            .await
            .map_err(|e| SdkError::Chain(format!("watch finalized tx {tx_hash}: {e}")))?;
        Ok(finalized.status)
    }

    fn require_network(&self, operation: &'static str) -> SdkResult<&NetworkState> {
        match &self.inner.backend {
            Backend::Network(net) => Ok(net),
            Backend::Simulator(_) => Err(SdkError::Unsupported {
                backend: "simulator",
                operation,
            }),
        }
    }
}

/// Handle to a deployed or attached contract that executes circuits, reads
/// ledger state, fetches Merkle paths, and produces snapshots identically on
/// Simulator and Network backends.
#[derive(Clone)]
pub struct ContractHandle {
    client: Client,
    contract_name: String,
    address: String,
    target: HandleTarget,
}

#[derive(Clone)]
enum HandleTarget {
    Simulator {
        id: ContractId,
    },
    Network {
        executable: Arc<IrExecutable<DynWitnesses>>,
    },
}

impl std::fmt::Debug for ContractHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ContractHandle")
            .field("contract", &self.contract_name)
            .field("address", &self.address)
            .finish_non_exhaustive()
    }
}

impl ContractHandle {
    /// Underlying [`Client`] backing this contract handle.
    #[must_use]
    pub fn client(&self) -> &Client {
        &self.client
    }

    /// Contract name.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.contract_name
    }

    /// Lowercase 64-char hex contract address.
    #[must_use]
    pub fn address(&self) -> &str {
        &self.address
    }

    /// Decoded 32-byte contract address.
    pub fn address_bytes(&self) -> SdkResult<[u8; 32]> {
        decode_hex32(&self.contract_name, &self.address)
    }

    /// Invoke `circuit` with `args` and return its result value.
    ///
    /// On simulator, runs in-process immediately. On network, proves the
    /// circuit, balances DUST fees with the configured wallet, submits, and
    /// awaits finalization.
    pub async fn call(&self, circuit: &str, args: RuntimeValue) -> SdkResult<RuntimeValue> {
        match (&self.client.inner.backend, &self.target) {
            (Backend::Simulator(sim), HandleTarget::Simulator { id }) => {
                let _guard = sim.call_lock.lock().await;
                let out = sim.chain.call(*id, circuit, args, &sim.owner).await?;
                Ok(out.result)
            }
            (Backend::Network(net), HandleTarget::Network { executable }) => {
                let _guard = net.write_lock.lock().await;
                let managed_dir = self.client.inner.managed_dir.as_deref().ok_or_else(|| {
                    SdkError::Config(format!(
                        "managed_dir required to prove `{}.{circuit}` on network",
                        self.contract_name
                    ))
                })?;
                Box::pin(net.submit_contract_call_unlocked(
                    managed_dir,
                    &self.contract_name,
                    &self.address,
                    Arc::clone(executable),
                    circuit,
                    args,
                ))
                .await
            }
            _ => Err(SdkError::Config(
                "contract handle does not match client backend".to_owned(),
            )),
        }
    }

    /// Generate an unbalanced, ZK-proven [`ProvenTx`] for `circuit` without
    /// balancing fees or submitting to the node.
    ///
    /// Useful for holder-side proving flows where an untrusted relayer or
    /// server later balances DUST fees and submits the transaction. Works in
    /// read-only network mode (no signing wallet required).
    pub async fn prove(&self, circuit: &str, args: RuntimeValue) -> SdkResult<ProvenTx> {
        match (&self.client.inner.backend, &self.target) {
            (Backend::Simulator(_), _) => Err(SdkError::Unsupported {
                backend: "simulator",
                operation: "prove (simulator executes directly without ZK proofs)",
            }),
            (Backend::Network(net), HandleTarget::Network { executable }) => {
                let managed_dir = self.client.inner.managed_dir.as_deref().ok_or_else(|| {
                    SdkError::Config(format!(
                        "managed_dir required to prove `{}.{circuit}` on network",
                        self.contract_name
                    ))
                })?;
                Box::pin(net.prove_contract_call(
                    managed_dir,
                    &self.contract_name,
                    &self.address,
                    Arc::clone(executable),
                    circuit,
                    args,
                ))
                .await
            }
            _ => Err(SdkError::Config(
                "contract handle does not match client backend".to_owned(),
            )),
        }
    }

    /// Convenience wrapper over [`Self::call`] asserting a boolean return value.
    pub async fn call_bool(&self, circuit: &str, args: RuntimeValue) -> SdkResult<bool> {
        let val = self.call(circuit, args).await?;
        val.as_bool().ok_or_else(|| {
            SdkError::Chain(format!(
                "{}.{circuit} returned non-bool: {}",
                self.contract_name,
                val.type_label()
            ))
        })
    }

    /// Invoke `circuit` and discard its unit return value.
    pub async fn call_unit(&self, circuit: &str, args: RuntimeValue) -> SdkResult<()> {
        let _ = self.call(circuit, args).await?;
        Ok(())
    }

    /// Invoke `circuit` and project its return value into `R`.
    pub async fn call_typed<R>(&self, circuit: &str, args: RuntimeValue) -> SdkResult<R>
    where
        R: TryFrom<RuntimeValue, Error = moonproof_runtime_ir::value::ValueProjectionError>,
    {
        self.call_typed_with(circuit, args, R::try_from).await
    }

    /// Invoke `circuit` and decode its return value with a custom projector.
    pub async fn call_typed_with<R, F>(
        &self,
        circuit: &str,
        args: RuntimeValue,
        decode: F,
    ) -> SdkResult<R>
    where
        F: FnOnce(RuntimeValue) -> Result<R, moonproof_runtime_ir::value::ValueProjectionError>,
    {
        let raw = self.call(circuit, args).await?;
        decode(raw).map_err(|e| {
            SdkError::Chain(format!(
                "decoding return value of `{}.{circuit}`: {e}",
                self.contract_name,
            ))
        })
    }

    /// Read the contract's current on-chain [`ContractState`] (works on both
    /// simulator and live network, feeding directly into codegen-emitted
    /// `<contract>::ledger(&state, ...)` views).
    pub async fn state(&self) -> SdkResult<Option<ContractState<InMemoryDB>>> {
        match (&self.client.inner.backend, &self.target) {
            (Backend::Simulator(sim), HandleTarget::Simulator { id }) => {
                Ok(Some(sim.chain.contract_state(*id).await?))
            }
            (Backend::Network(_), HandleTarget::Network { .. }) => {
                self.client.query_contract_state(&self.address).await
            }
            _ => Err(SdkError::Config(
                "contract handle does not match client backend".to_owned(),
            )),
        }
    }

    /// Read a single ledger field by name (simulator) or extract from raw state.
    pub async fn read_field(&self, field: &str) -> SdkResult<RuntimeValue> {
        match (&self.client.inner.backend, &self.target) {
            (Backend::Simulator(sim), HandleTarget::Simulator { id }) => {
                Ok(sim.chain.read(*id, field).await?)
            }
            _ => Err(SdkError::Unsupported {
                backend: "network",
                operation: "read_field by name (use ContractHandle::state with typed ledger view)",
            }),
        }
    }

    /// Extract a live Merkle inclusion proof for `leaf` from a
    /// `HistoricMerkleTree` field (`field_name` on simulator, `field_index` on
    /// network).
    pub async fn historic_merkle_path(
        &self,
        field_name: &str,
        field_index: usize,
        leaf: &[u8; 32],
    ) -> SdkResult<Option<RuntimeValue>> {
        match (&self.client.inner.backend, &self.target) {
            (Backend::Simulator(sim), HandleTarget::Simulator { id }) => Ok(sim
                .chain
                .merkle_path(*id, field_name, &RuntimeValue::Bytes(leaf.to_vec()), None)
                .await?),
            (Backend::Network(_), HandleTarget::Network { .. }) => {
                let Some(state) = self.client.query_contract_state(&self.address).await? else {
                    return Ok(None);
                };
                historic_merkle_path_from_state(&state, field_index, leaf)
            }
            _ => Err(SdkError::Config(
                "contract handle does not match client backend".to_owned(),
            )),
        }
    }

    /// Fetch the tagged-serialized `(ZswapChainState, ContractState, LedgerParameters)`
    /// snapshot needed for holder-device / browser proving.
    pub async fn snapshot(&self) -> SdkResult<ContractSnapshot> {
        match (&self.client.inner.backend, &self.target) {
            (Backend::Simulator(sim), HandleTarget::Simulator { id }) => {
                let contract_state = sim.chain.contract_state(*id).await?;
                let mut contract_state_bytes = Vec::new();
                tagged_serialize(&contract_state, &mut contract_state_bytes)
                    .map_err(|e| SdkError::Chain(format!("serialize contract state: {e}")))?;
                let mut zswap_chain_state_bytes = Vec::new();
                tagged_serialize(
                    &ZswapChainState::<InMemoryDB>::new(),
                    &mut zswap_chain_state_bytes,
                )
                .map_err(|e| SdkError::Chain(format!("serialize zswap state: {e}")))?;
                let mut ledger_parameters_bytes = Vec::new();
                tagged_serialize(&INITIAL_PARAMETERS, &mut ledger_parameters_bytes)
                    .map_err(|e| SdkError::Chain(format!("serialize ledger params: {e}")))?;
                Ok(ContractSnapshot {
                    address: self.address.clone(),
                    zswap_chain_state_bytes,
                    contract_state_bytes,
                    ledger_parameters_bytes,
                })
            }
            (Backend::Network(net), HandleTarget::Network { .. }) => {
                let addr_bytes = self.address_bytes()?;
                let addr = ContractAddress(HashOutput(addr_bytes));
                let bundle = net
                    .public_data
                    .query_zswap_and_contract_state(&addr, None)
                    .await
                    .map_err(|e| SdkError::Chain(format!("query snapshot: {e}")))?
                    .ok_or_else(|| {
                        SdkError::Chain(format!("no public state at {}", self.address))
                    })?;
                let mut contract_state_bytes = Vec::new();
                tagged_serialize(&bundle.contract_state, &mut contract_state_bytes)
                    .map_err(|e| SdkError::Chain(format!("serialize contract state: {e}")))?;
                Ok(ContractSnapshot {
                    address: self.address.clone(),
                    zswap_chain_state_bytes: bundle.zswap_chain_state_bytes,
                    contract_state_bytes,
                    ledger_parameters_bytes: bundle.ledger_parameters_bytes,
                })
            }
            _ => Err(SdkError::Config(
                "contract handle does not match client backend".to_owned(),
            )),
        }
    }
}

impl NetworkState {
    fn require_wallet(&self) -> SdkResult<&Arc<ConnectedWallet>> {
        self.connected_wallet.as_ref().ok_or_else(|| {
            SdkError::Config(
                "signing wallet required for chain writes (configure wallet_mnemonic or wallet_seed)"
                    .to_owned(),
            )
        })
    }

    fn build_callee_registry_and_configs(
        &self,
        managed_dir: &Path,
        primary_contract: &str,
        primary_zk: &Arc<dyn ZkConfigProvider>,
    ) -> CalleeResolution {
        let mut zk_configs: Vec<Arc<dyn ZkConfigProvider>> = vec![Arc::clone(primary_zk)];
        let snapshot: Vec<(
            ContractAddress,
            String,
            Arc<moonproof_runtime_ir::ir::RuntimeIr>,
        )> = {
            let guard = self
                .callees
                .read()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            guard
                .iter()
                .map(|(addr, (name, ir))| (*addr, name.clone(), Arc::clone(ir)))
                .collect()
        };
        if snapshot.is_empty() {
            return (None, zk_configs);
        }
        let mut registry = ContractModuleRegistry::new();
        let mut seen_names = std::collections::HashSet::new();
        seen_names.insert(primary_contract.to_owned());
        for (addr, name, ir) in snapshot {
            let callee_zk: Arc<dyn ZkConfigProvider> = if name == primary_contract {
                Arc::clone(primary_zk)
            } else {
                let zk: Arc<dyn ZkConfigProvider> =
                    Arc::new(FileSystemZkConfigProvider::new(managed_dir.join(&name)));
                if seen_names.insert(name) {
                    zk_configs.push(Arc::clone(&zk));
                }
                zk
            };
            registry.insert(
                addr,
                ContractModule {
                    ir,
                    zk_config: callee_zk,
                },
            );
        }
        (Some(Arc::new(registry)), zk_configs)
    }

    fn build_proof_provider(
        &self,
        zk_configs: &[Arc<dyn ZkConfigProvider>],
    ) -> SdkResult<Arc<dyn ProofProvider>> {
        match &self.proving_backend {
            ProvingBackend::HttpServer { base_url } => {
                let mut provider = HttpProofProvider::new(base_url.clone());
                for zk in zk_configs {
                    provider = provider.with_zk_config(Arc::clone(zk));
                }
                Ok(Arc::new(provider))
            }
            ProvingBackend::InProcess => {
                let engine = Arc::new(
                    ProverEngine::from_env()
                        .map_err(|e| SdkError::Chain(format!("init ProverEngine: {e}")))?,
                );
                let mut provider = InProcessProofProvider::new(EngineProvingProvider::new(engine));
                for zk in zk_configs {
                    provider = provider.with_zk_config(Arc::clone(zk));
                }
                Ok(Arc::new(provider))
            }
        }
    }

    async fn submit_contract_call_unlocked(
        &self,
        managed_dir: &Path,
        contract_name: &str,
        address_hex: &str,
        executable: Arc<IrExecutable<DynWitnesses>>,
        circuit: &str,
        args: RuntimeValue,
    ) -> SdkResult<RuntimeValue> {
        let connected = self.require_wallet()?;
        let session = connected.session();
        let addr_bytes = decode_hex32(contract_name, address_hex)?;
        let contract_dir = managed_dir.join(contract_name);
        let zk_config: Arc<dyn ZkConfigProvider> =
            Arc::new(FileSystemZkConfigProvider::new(contract_dir));
        let (contract_modules, all_zk_configs) =
            self.build_callee_registry_and_configs(managed_dir, contract_name, &zk_config);
        let proof = self.build_proof_provider(&all_zk_configs)?;

        let zswap = session.wallet.zswap_secret_keys();
        let mut enc_bytes = Vec::new();
        zswap
            .enc_public_key()
            .serialize(&mut enc_bytes)
            .map_err(|e| SdkError::Chain(format!("serialize enc public key: {e}")))?;
        let enc: [u8; 32] = enc_bytes
            .try_into()
            .map_err(|_| SdkError::Chain("unexpected enc public key length".to_owned()))?;
        let wallet_provider = Arc::new(FacadeWalletProvider::new(
            CoinPublicKey(zswap.coin_public_key().0 .0),
            EncPublicKey(enc),
        ));

        let public_data: Arc<dyn PublicDataProvider> =
            Arc::clone(&self.public_data) as Arc<dyn PublicDataProvider>;
        let mut providers = ErasedProviders::builder()
            .private_state(Arc::new(InMemoryPrivateStateProvider::new()))
            .public_data(public_data)
            .zk_config(zk_config)
            .proof(proof)
            .wallet(wallet_provider)
            .midnight(Arc::new(NodeClientMidnightProvider::new(Arc::clone(
                &session.node,
            ))))
            .build();
        if let Some(modules) = contract_modules {
            providers = providers.with_contract_modules(modules);
        }
        let providers = Arc::new(providers);

        connected
            .sync()
            .await
            .map_err(|e| SdkError::Chain(format!("sync wallet: {e}")))?;
        let synced = connected.facade().await;
        let block_ts = synced.chain_tip_ts();
        let ttl = ttl_from(block_ts);
        let fee_balancing =
            FeeBalancingConfig::from_synced(&synced, session.wallet.dust_secret_key(), ttl);

        let mut rng = OsRng;
        let deployed = find_deployed_contract(
            &mut rng,
            executable,
            providers,
            FindDeployedContractOptions {
                contract_address: ContractAddress(HashOutput(addr_bytes)),
                signing_key: None,
                private_state_id: None,
                initial_private_state_bytes: None,
            },
        )
        .await
        .map_err(|e| SdkError::Chain(format!("join {contract_name}: {e}")))?;

        let options = CallOptions {
            current_time: block_ts,
            network_id: session.network.network_id.to_string(),
            fee_balancing: Some(fee_balancing),
            initial_private_state: Some(RuntimeValue::Null),
            ..CallOptions::default()
        };
        let finalized = deployed
            .calls()
            .call(&mut rng, CircuitId::new(circuit.to_owned()), args, options)
            .await?;
        Ok(finalized.result.private.result)
    }

    async fn prove_contract_call(
        &self,
        managed_dir: &Path,
        contract_name: &str,
        address_hex: &str,
        executable: Arc<IrExecutable<DynWitnesses>>,
        circuit: &str,
        args: RuntimeValue,
    ) -> SdkResult<ProvenTx> {
        let addr_bytes = decode_hex32(contract_name, address_hex)?;
        let contract_dir = managed_dir.join(contract_name);
        let zk_config: Arc<dyn ZkConfigProvider> =
            Arc::new(FileSystemZkConfigProvider::new(contract_dir));
        let (contract_modules, all_zk_configs) =
            self.build_callee_registry_and_configs(managed_dir, contract_name, &zk_config);
        let proof = self.build_proof_provider(&all_zk_configs)?;

        let (coin_pk, enc_pk, current_time) = if let Some(connected) = &self.connected_wallet {
            let zswap = connected.session().wallet.zswap_secret_keys();
            let mut enc_bytes = Vec::new();
            zswap
                .enc_public_key()
                .serialize(&mut enc_bytes)
                .map_err(|e| SdkError::Chain(format!("serialize enc public key: {e}")))?;
            let enc: [u8; 32] = enc_bytes
                .try_into()
                .map_err(|_| SdkError::Chain("unexpected enc public key length".to_owned()))?;
            let ts = connected.facade().await.chain_tip_ts();
            (
                CoinPublicKey(zswap.coin_public_key().0 .0),
                EncPublicKey(enc),
                ts,
            )
        } else {
            let now_secs = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_secs());
            (
                CoinPublicKey([0u8; 32]),
                EncPublicKey([0u8; 32]),
                Timestamp::from_secs(now_secs),
            )
        };

        let providers = ProveOnlyProviders {
            public_data: Arc::clone(&self.public_data) as Arc<dyn PublicDataProvider>,
            private_state: Arc::new(InMemoryPrivateStateProvider::new()),
            wallet: Arc::new(FacadeWalletProvider::new(coin_pk, enc_pk)),
            contract_modules,
        };

        let mut rng = OsRng;
        let unproven = Box::pin(create_unproven_call_tx(
            &mut rng,
            executable.as_ref(),
            &providers,
            BuildCallOptions {
                contract_address: ContractAddress(HashOutput(addr_bytes)),
                circuit_id: CircuitId::new(circuit.to_owned()),
                args,
                initial_private_state: Some(RuntimeValue::Null),
                network_id: self.network_id.clone(),
                current_time,
                ..BuildCallOptions::default()
            },
        ))
        .await?;

        let proven = proof
            .prove_tx(unproven.tx.unproven_tx, &ProveTxConfig::default())
            .await?;
        Ok(proven)
    }
}

struct ProveOnlyProviders {
    public_data: Arc<dyn PublicDataProvider>,
    private_state: Arc<dyn PrivateStateProvider>,
    wallet: Arc<dyn WalletProvider>,
    contract_modules: Option<Arc<dyn ContractModuleProvider>>,
}

impl HasPublicData for ProveOnlyProviders {
    type PublicData = dyn PublicDataProvider;
    fn public_data(&self) -> &Self::PublicData {
        self.public_data.as_ref()
    }
}

impl HasPrivateState for ProveOnlyProviders {
    type PrivateState = dyn PrivateStateProvider;
    fn private_state(&self) -> &Self::PrivateState {
        self.private_state.as_ref()
    }
}

impl HasWallet for ProveOnlyProviders {
    type Wallet = dyn WalletProvider;
    fn wallet(&self) -> &Self::Wallet {
        self.wallet.as_ref()
    }
}

impl HasContractModules for ProveOnlyProviders {
    type ContractModules = dyn ContractModuleProvider;
    fn contract_modules(&self) -> Option<&Self::ContractModules> {
        self.contract_modules.as_deref()
    }
}

/// Decode a 32-byte lowercase or `0x`-prefixed hex string.
pub fn decode_hex32(label: &str, value: &str) -> SdkResult<[u8; 32]> {
    let trimmed = value.trim().trim_start_matches("0x");
    let raw = hex::decode(trimmed)
        .map_err(|e| SdkError::InvalidInput(format!("invalid {label} hex: {e}")))?;
    raw.try_into().map_err(|v: Vec<u8>| {
        SdkError::InvalidInput(format!("{label} must be 32 bytes, got {}", v.len()))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keystore::{generate_mnemonic, seed_from_mnemonic, validate_mnemonic};

    #[tokio::test]
    async fn simulator_client_health_and_owner_either_work() {
        let client = Client::simulator().account("alice").build().unwrap();
        assert!(client.is_simulator());
        assert!(!client.is_network());
        assert_eq!(client.endpoint_label(), "moonproof:simulator");
        assert!(client.health_check().await.unwrap());
        let owner = client.owner_either_arg().unwrap();
        assert!(matches!(owner, RuntimeValue::Object(_)));
    }

    #[test]
    fn keystore_mnemonic_round_trip() {
        let phrase = generate_mnemonic(12).unwrap();
        assert!(validate_mnemonic(&phrase));
        assert!(!validate_mnemonic("not a valid mnemonic phrase"));
        let seed = seed_from_mnemonic(&phrase).unwrap();
        assert_eq!(seed.len(), 64);
    }
}
