//! A configured network as a [`ContractChain`]: deploys and calls are
//! proven, submitted and waited on, signed by one wallet; reads come from
//! the indexer. The clock, snapshots and funding belong to the simulator.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use moonproof_contracts::providers::{
    ContractModule, ContractModuleProvider, ErasedProviders, FacadeWalletProvider,
    FileSystemZkConfigProvider, HttpProofProvider, InMemoryPrivateStateProvider,
    InProcessProofProvider, IndexerPublicDataProvider, NodeClientMidnightProvider, ProofProvider,
    ProveTxConfig, SubmissionStage, ZkConfigProvider,
};
use moonproof_contracts::transaction::{ScopedTransactionOptions, TransactionContextImpl};
use moonproof_contracts::tx_interfaces::{
    CallOptions, CircuitMaintenanceTx, ContractMaintenanceTx, MaintenanceOptions,
};
use moonproof_contracts::types::{CircuitId, CoinPublicKey, ContractAddress, EncPublicKey};
use moonproof_contracts::{
    deploy_contract, find_deployed_contract, query_full, Contract, ContractRuntimeError,
    DeployOptions, FindDeployedContractOptions,
};
use moonproof_ledger::base_crypto::hash::HashOutput;
use moonproof_ledger::onchain_runtime::state::ContractState;
use moonproof_ledger::Db;
use moonproof_macros::async_trait;
use moonproof_prover::{EngineProvingProvider, ProverEngine};
use moonproof_runtime::IrExecutable;
use moonproof_session::signer::Signer;
use rand::SeedableRng as _;
use tokio::sync::Mutex;

use crate::account::Account;
use crate::artifact::Artifact;
use crate::chain::{
    Batch, CallOutcome, ContractId, LayeredWitnesses, Snapshot, Submitted, Witnesses,
};
use crate::contract_chain::ContractChain;
use crate::effects::{CallEffects, Holder, Token};
use crate::error::{Error, Result};
use crate::events::Event;
use crate::RuntimeValue;

struct Deployed {
    artifact: Artifact,
    contract: Contract<LayeredWitnesses>,
    providers: Arc<ErasedProviders>,
    private_state: RuntimeValue,
}

/// An open batch: the signer's turn, held until it lands; the scope its
/// calls merge into, opened by the first; and the private state each
/// contract's calls leave, kept until the transaction succeeds.
struct Batching {
    _turn: moonproof_session::signer::Turn,
    scope: Option<Arc<TransactionContextImpl>>,
    private: HashMap<usize, RuntimeValue>,
}

/// Shared dynamic callee registry updated whenever `NetworkChain` deploys or
/// joins a contract, enabling live cross-contract calls automatically.
#[derive(Debug, Default)]
struct SharedContractModules {
    modules: std::sync::RwLock<HashMap<ContractAddress, ContractModule>>,
}

impl SharedContractModules {
    fn insert(&self, address: ContractAddress, module: ContractModule) {
        let mut guard = self
            .modules
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.insert(address, module);
    }
}

#[async_trait]
impl ContractModuleProvider for SharedContractModules {
    async fn resolve(
        &self,
        address: &ContractAddress,
    ) -> moonproof_contracts::Result<Option<ContractModule>> {
        let guard = self
            .modules
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        Ok(guard.get(address).cloned())
    }
}

type SharedZkConfigs = Arc<std::sync::RwLock<Vec<(PathBuf, Arc<dyn ZkConfigProvider>)>>>;

/// Proof provider that pulls the live list of all registered contract
/// `ZkConfigProvider`s on every `prove_tx` call so multi-contract call trees
/// always find every callee's proving keys and ZKIR.
struct DynamicProofProvider {
    proof_server_url: Option<String>,
    engine: Option<Arc<ProverEngine>>,
    zk_configs: SharedZkConfigs,
}

impl std::fmt::Debug for DynamicProofProvider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DynamicProofProvider")
            .field("proof_server_url", &self.proof_server_url)
            .finish_non_exhaustive()
    }
}

#[async_trait]
impl ProofProvider for DynamicProofProvider {
    async fn prove_tx(
        &self,
        tx: moonproof_contracts::UnprovenTx,
        config: &ProveTxConfig,
    ) -> moonproof_contracts::Result<moonproof_contracts::ProvenTx> {
        let sources: Vec<Arc<dyn ZkConfigProvider>> = {
            let guard = self
                .zk_configs
                .read()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            guard.iter().map(|(_, zk)| Arc::clone(zk)).collect()
        };
        if let Some(url) = self
            .proof_server_url
            .as_deref()
            .filter(|u| !u.trim().is_empty())
        {
            let mut provider = HttpProofProvider::new(url.to_owned());
            for zk in sources {
                provider = provider.with_zk_config(zk);
            }
            provider.prove_tx(tx, config).await
        } else {
            let engine = match &self.engine {
                Some(e) => Arc::clone(e),
                None => Arc::new(ProverEngine::from_env().map_err(|e| {
                    ContractRuntimeError::Proving(format!("init ProverEngine: {e}"))
                })?),
            };
            let mut provider = InProcessProofProvider::new(EngineProvingProvider::new(engine));
            for zk in sources {
                provider = provider.with_zk_config(zk);
            }
            provider.prove_tx(tx, config).await
        }
    }
}

/// A network, signing with one unlocked wallet.
pub struct NetworkChain {
    signer: Arc<Signer>,
    account: Account,
    providers: Mutex<HashMap<PathBuf, Arc<ErasedProviders>>>,
    modules: Arc<SharedContractModules>,
    zk_configs: SharedZkConfigs,
    contracts: Mutex<Vec<Deployed>>,
    batches: Mutex<HashMap<u64, Batching>>,
    next_batch: AtomicU64,
    /// The project whose deployment cache records each deploy.
    records_in: Option<PathBuf>,
    rng: Option<RngSource>,
}

/// Where each transaction's randomness comes from: a host seeds it to
/// make a run's transactions reproducible.
pub type RngSource = Arc<dyn Fn() -> rand::rngs::StdRng + Send + Sync>;

impl std::fmt::Debug for NetworkChain {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NetworkChain")
            .field("signer", &self.signer)
            .finish_non_exhaustive()
    }
}

impl NetworkChain {
    /// The network `signer` is connected to, signing with its wallet, which
    /// acts as the account named after it.
    #[must_use]
    pub fn new(signer: Arc<Signer>) -> Self {
        let account = Account::from_wallet(signer.wallet_name(), signer.session().wallet.clone());
        Self {
            signer,
            account,
            providers: Mutex::new(HashMap::new()),
            modules: Arc::new(SharedContractModules::default()),
            zk_configs: Arc::new(std::sync::RwLock::new(Vec::new())),
            contracts: Mutex::new(Vec::new()),
            batches: Mutex::new(HashMap::new()),
            next_batch: AtomicU64::new(1),
            records_in: None,
            rng: None,
        }
    }

    /// The chain, drawing each transaction's randomness from `source`
    /// rather than the operating system.
    #[must_use]
    pub fn with_rng(mut self, source: RngSource) -> Self {
        self.rng = Some(source);
        self
    }

    fn rng(&self) -> rand::rngs::StdRng {
        self.rng
            .as_ref()
            .map_or_else(rand::rngs::StdRng::from_entropy, |source| source())
    }

    /// The chain, recording each deploy in `project_root`'s deployment
    /// cache, where `moonproof contract list`, `verify` and
    /// `deploy --resume` find it.
    #[must_use]
    pub fn recording_deployments(mut self, project_root: PathBuf) -> Self {
        self.records_in = Some(project_root);
        self
    }

    fn unsupported(&self, operation: &'static str) -> Error {
        Error::Unsupported {
            operation,
            chain: self.signer.network().name.clone(),
        }
    }

    fn check_signer(&self, account: &Account) -> Result<()> {
        if account.coin_public_key() == self.account.coin_public_key() {
            return Ok(());
        }
        Err(Error::Account {
            name: account.name().to_owned(),
            message: format!(
                "on {}, only wallet `{}` can sign, and this account has other keys",
                self.signer.network().name,
                self.signer.wallet_name()
            ),
        })
    }

    /// The providers a contract compiled into `artifact`'s directory is
    /// deployed and called through: its keys from that directory, proofs
    /// made in process, state from the network's indexer.
    async fn providers_for(&self, artifact: &Artifact) -> Result<Arc<ErasedProviders>> {
        use moonproof_ledger::serialize::Serializable as _;
        let mut cache = self.providers.lock().await;
        if let Some(found) = cache.get(artifact.dir()) {
            return Ok(Arc::clone(found));
        }
        let fail = |message: String| Error::Deploy {
            contract: artifact.name().to_owned(),
            message,
        };
        let session = self.signer.session();
        let public_data = Arc::new(
            IndexerPublicDataProvider::new(&session.network.indexer_http)
                .map_err(|e| fail(format!("indexer: {e}")))?,
        );
        let zk_config: Arc<dyn ZkConfigProvider> = Arc::new(FileSystemZkConfigProvider::new(
            artifact.dir().to_path_buf(),
        ));
        {
            let mut zks = self
                .zk_configs
                .write()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if !zks.iter().any(|(p, _)| p == artifact.dir()) {
                zks.push((artifact.dir().to_path_buf(), Arc::clone(&zk_config)));
            }
        }
        // Built-in network presets populate `proof_server_url` with
        // `DEFAULT_LOCAL_PROOF_SERVER` ("http://127.0.0.1:6300") for
        // browser/remote-prover callers, while native CLI/SDK execution
        // proves in-process by default (no Docker proof server required).
        // Honor an explicit remote/custom URL or `MOONPROOF_PROOF_SERVER`,
        // and fall back to the native in-process Halo2 prover otherwise.
        let env_proof_server = std::env::var("MOONPROOF_PROOF_SERVER")
            .ok()
            .map(|u| u.trim().to_owned())
            .filter(|u| !u.is_empty());
        let configured_proof_server = session
            .network
            .proof_server_url
            .clone()
            .map(|u| u.trim().to_owned())
            .filter(|u| !u.is_empty())
            .filter(|u| u != moonproof_wallet::session::DEFAULT_LOCAL_PROOF_SERVER);
        let proof_server_url = env_proof_server.or(configured_proof_server);
        let engine = if proof_server_url.is_none() {
            Some(Arc::new(
                ProverEngine::from_env().map_err(|e| fail(format!("prover: {e}")))?,
            ))
        } else {
            None
        };
        let proof: Arc<dyn ProofProvider> = Arc::new(DynamicProofProvider {
            proof_server_url,
            engine,
            zk_configs: Arc::clone(&self.zk_configs),
        });
        let zswap = session.wallet.zswap_secret_keys();
        let mut enc = Vec::new();
        zswap
            .enc_public_key()
            .serialize(&mut enc)
            .map_err(|e| fail(format!("encryption key: {e}")))?;
        let enc: [u8; 32] = enc
            .as_slice()
            .try_into()
            .map_err(|_| fail(format!("the encryption key is {} bytes, not 32", enc.len())))?;
        let wallet = Arc::new(FacadeWalletProvider::new(
            CoinPublicKey(zswap.coin_public_key().0 .0),
            EncPublicKey(enc),
        ));
        let wait_stage = if session.network.is_fund_class() {
            SubmissionStage::Finalized
        } else {
            SubmissionStage::InBlock
        };
        let providers =
            Arc::new(
                ErasedProviders::builder()
                    .private_state(Arc::new(InMemoryPrivateStateProvider::new()))
                    .public_data(public_data)
                    .zk_config(zk_config)
                    .proof(proof)
                    .wallet(wallet)
                    .midnight(Arc::new(
                        NodeClientMidnightProvider::new(session.node.clone())
                            .with_wait_stage(wait_stage),
                    ))
                    .build()
                    .with_contract_modules(
                        Arc::clone(&self.modules) as Arc<dyn ContractModuleProvider>
                    ),
            );
        cache.insert(artifact.dir().to_path_buf(), Arc::clone(&providers));
        Ok(providers)
    }

    async fn state_of(&self, id: ContractId) -> Result<(Artifact, ContractState<Db>)> {
        let contracts = self.contracts.lock().await;
        let deployed = contracts
            .get(id.index())
            .ok_or_else(|| Error::UnknownContractId(id.to_string()))?;
        let state = query_full(&*deployed.providers, deployed.contract.contract_address())
            .await
            .map_err(|e| Error::Ledger {
                contract: deployed.artifact.name().to_owned(),
                field: "<state>".to_owned(),
                message: e.to_string(),
            })?;
        Ok((deployed.artifact.clone(), state))
    }

    async fn contract_address(&self, id: ContractId) -> Result<ContractAddress> {
        let contracts = self.contracts.lock().await;
        contracts
            .get(id.index())
            .map(|d| *d.contract.contract_address())
            .ok_or_else(|| Error::UnknownContractId(id.to_string()))
    }
}

/// What a call's transcripts claimed and moved, guaranteed and fallible
/// parts together.
fn transcript_effects(
    transcripts: &moonproof_contracts::types::PartitionedTranscript,
) -> CallEffects {
    let mut out = CallEffects::default();
    for transcript in [&transcripts.0, &transcripts.1].into_iter().flatten() {
        let part = CallEffects::from_ledger(&transcript.effects);
        out.claimed_nullifiers.extend(part.claimed_nullifiers);
        out.claimed_shielded_receives
            .extend(part.claimed_shielded_receives);
        out.claimed_shielded_spends
            .extend(part.claimed_shielded_spends);
        out.claimed_contract_calls
            .extend(part.claimed_contract_calls);
        out.shielded_mints.extend(part.shielded_mints);
        out.unshielded_mints.extend(part.unshielded_mints);
        out.unshielded_inputs.extend(part.unshielded_inputs);
        out.unshielded_outputs.extend(part.unshielded_outputs);
        out.claimed_unshielded_spends
            .extend(part.claimed_unshielded_spends);
    }
    out
}

fn transcript_bytes(
    transcripts: &moonproof_contracts::types::PartitionedTranscript,
) -> std::io::Result<Vec<u8>> {
    let mut out = Vec::new();
    for transcript in [&transcripts.0, &transcripts.1].into_iter().flatten() {
        moonproof_ledger::serialize::tagged_serialize(transcript, &mut out)?;
    }
    Ok(out)
}

#[async_trait]
impl ContractChain for NetworkChain {
    fn kind(&self) -> &str {
        &self.signer.network().name
    }

    fn signer(&self) -> Option<&Account> {
        Some(&self.account)
    }

    async fn deploy(
        &self,
        artifact: &Artifact,
        args: RuntimeValue,
        witnesses: Witnesses,
        private_state: RuntimeValue,
        deployer: &Account,
    ) -> Result<ContractId> {
        self.check_signer(deployer)?;
        let fail = |message: String| Error::Deploy {
            contract: artifact.name().to_owned(),
            message,
        };
        let providers = self.providers_for(artifact).await?;
        let executable = IrExecutable::new(
            Arc::clone(artifact.ir()),
            Arc::new(LayeredWitnesses::new(witnesses)),
        )
        .with_verifier_keys(artifact.verifier_keys().clone());
        let _turn = self.signer.turn().await;
        let context = self
            .signer
            .submit_context()
            .await
            .map_err(|e| fail(format!("{e:#}")))?;
        let options = DeployOptions {
            constructor_args: args,
            initial_private_state: private_state.clone(),
            signing_key: None,
            additional_coin_enc_public_key_mappings: None,
            current_time: context.current_time,
            network_id: context.network_id,
            persistent_state: None,
            fee_balancing: Some(context.fee_balancing),
            register_circuits: None,
        };
        let mut rng = self.rng();
        let deploy_result = Box::pin(deploy_contract(
            &mut rng,
            Arc::new(executable),
            Arc::clone(&providers),
            options,
        ))
        .await;
        self.signer.forget_sync().await;
        let contract = deploy_result.map_err(|e| fail(e.to_string()))?;
        self.modules.insert(
            *contract.contract_address(),
            ContractModule {
                ir: Arc::clone(artifact.ir()),
                zk_config: Arc::clone(&providers.zk_config),
            },
        );
        if let Some(root) = &self.records_in {
            let address = moonproof_runtime::contract_address_to_hex(contract.contract_address());
            let record = moonproof_session::deployments::Deployed {
                network: &self.signer.network().name,
                name: artifact.name(),
                contract_dir: artifact.dir(),
                runtime_ir: &artifact.ir_path(),
                address: &address,
                tx_hash: contract.finalized_deploy_tx().tx_hash.as_str(),
                step: "submit-deploy",
            };
            moonproof_session::deployments::record_deployed(root, record).map_err(|e| {
                fail(format!(
                    "deployed at {address}, but recording it failed: {e:#}"
                ))
            })?;
        }
        let mut contracts = self.contracts.lock().await;
        contracts.push(Deployed {
            artifact: artifact.clone(),
            contract,
            providers,
            private_state,
        });
        Ok(ContractId::from_index(contracts.len() - 1))
    }

    async fn join(
        &self,
        artifact: &Artifact,
        address: [u8; 32],
        witnesses: Witnesses,
        private_state: RuntimeValue,
    ) -> Result<ContractId> {
        let fail = |message: String| Error::Join {
            contract: artifact.name().to_owned(),
            address: crate::effects::hex(&address),
            message,
        };
        let providers = self.providers_for(artifact).await?;
        let executable = IrExecutable::new(
            Arc::clone(artifact.ir()),
            Arc::new(LayeredWitnesses::new(witnesses)),
        )
        .with_verifier_keys(artifact.verifier_keys().clone());
        let mut rng = self.rng();
        let contract = find_deployed_contract(
            &mut rng,
            Arc::new(executable),
            Arc::clone(&providers),
            FindDeployedContractOptions {
                contract_address: ContractAddress(HashOutput(address)),
                signing_key: None,
                private_state_id: None,
                initial_private_state_bytes: None,
            },
        )
        .await
        .map_err(|e| fail(e.to_string()))?;
        self.modules.insert(
            *contract.contract_address(),
            ContractModule {
                ir: Arc::clone(artifact.ir()),
                zk_config: Arc::clone(&providers.zk_config),
            },
        );
        let mut contracts = self.contracts.lock().await;
        contracts.push(Deployed {
            artifact: artifact.clone(),
            contract,
            providers,
            private_state,
        });
        Ok(ContractId::from_index(contracts.len() - 1))
    }

    async fn call(
        &self,
        id: ContractId,
        circuit: &str,
        args: RuntimeValue,
        caller: &Account,
    ) -> Result<CallOutcome> {
        Box::pin(self.call_with(None, id, circuit, args, caller)).await
    }

    async fn prove_unbalanced(
        &self,
        id: ContractId,
        circuit: &str,
        args: RuntimeValue,
        caller: &Account,
    ) -> Result<Vec<u8>> {
        self.check_signer(caller)?;
        let (contract_name, calls, private_state) = {
            let contracts = self.contracts.lock().await;
            let deployed = contracts
                .get(id.index())
                .ok_or_else(|| Error::UnknownContractId(id.to_string()))?;
            let _ = deployed.artifact.circuit(circuit)?;
            (
                deployed.artifact.name().to_owned(),
                deployed.contract.calls().clone(),
                deployed.private_state.clone(),
            )
        };
        let fail = |message: String| Error::Call {
            contract: contract_name.clone(),
            circuit: circuit.to_owned(),
            message,
        };
        let synced = self
            .signer
            .synced()
            .await
            .map_err(|e| fail(format!("sync wallet: {e:#}")))?;
        let mut rng = self.rng();
        let options = CallOptions {
            current_time: synced.chain_tip_ts(),
            network_id: self.signer.network().network_id.to_string(),
            fee_balancing: None,
            initial_private_state: Some(private_state),
            ..CallOptions::default()
        };
        let unproven = Box::pin(calls.build_unproven(&mut rng, circuit, args, options))
            .await
            .map_err(|e| fail(e.to_string()))?;
        let proven = calls
            .prove(unproven.tx.unproven_tx)
            .await
            .map_err(|e| fail(e.to_string()))?;
        let mut bytes = Vec::new();
        moonproof_ledger::serialize::tagged_serialize(proven.as_inner(), &mut bytes)
            .map_err(|e| fail(format!("serialize proven tx: {e}")))?;
        Ok(bytes)
    }

    async fn begin_batch(&self) -> Result<Batch> {
        let turn = self.signer.turn().await;
        let id = self.next_batch.fetch_add(1, Ordering::Relaxed);
        self.batches.lock().await.insert(
            id,
            Batching {
                _turn: turn,
                scope: None,
                private: HashMap::new(),
            },
        );
        Ok(Batch::from_id(id))
    }

    async fn call_in(
        &self,
        batch: &Batch,
        id: ContractId,
        circuit: &str,
        args: RuntimeValue,
        caller: &Account,
    ) -> Result<CallOutcome> {
        Box::pin(self.call_with(Some(batch), id, circuit, args, caller)).await
    }

    async fn commit_batch(&self, batch: Batch) -> Result<Option<Submitted>> {
        let batching = self
            .batches
            .lock()
            .await
            .remove(&batch.id())
            .ok_or(Error::UnknownBatch(batch.id()))?;
        let Some(scope) = &batching.scope else {
            return Ok(None);
        };
        let submitted = scope.submit().await;
        self.signer.forget_sync().await;
        let finalized = submitted.map_err(|e| Error::Batch(e.to_string()))?;
        let mut contracts = self.contracts.lock().await;
        for (i, private_state) in batching.private {
            if let Some(deployed) = contracts.get_mut(i) {
                deployed.private_state = private_state;
            }
        }
        Ok(Some(Submitted {
            tx_hash: finalized.finalized.tx_hash.as_str().to_owned(),
            block_height: finalized.finalized.block_height,
        }))
    }

    async fn abort_batch(&self, batch: Batch) -> Result<()> {
        self.batches
            .lock()
            .await
            .remove(&batch.id())
            .map(drop)
            .ok_or(Error::UnknownBatch(batch.id()))
    }

    async fn remove_verifier_key(
        &self,
        id: ContractId,
        circuit: &str,
    ) -> Result<Option<Submitted>> {
        let (name, providers, address) = self.maintained(id, Some(circuit)).await?;
        let tx = CircuitMaintenanceTx::new(providers, address, CircuitId::new(circuit.to_owned()));
        Box::pin(self.maintenance(&name, |options, mut rng| async move {
            Box::pin(tx.remove_verifier_key(&mut rng, options)).await
        }))
        .await
    }

    async fn insert_verifier_key(
        &self,
        id: ContractId,
        circuit: &str,
        key: &[u8],
    ) -> Result<Option<Submitted>> {
        let (name, providers, address) = self.maintained(id, Some(circuit)).await?;
        let tx = CircuitMaintenanceTx::new(providers, address, CircuitId::new(circuit.to_owned()));
        let key = moonproof_contracts::types::VerifierKey::new(key.to_vec());
        Box::pin(self.maintenance(&name, |options, mut rng| async move {
            Box::pin(tx.insert_verifier_key(&mut rng, key, options)).await
        }))
        .await
    }

    async fn replace_authority(
        &self,
        id: ContractId,
        signing_key: [u8; 32],
    ) -> Result<Option<Submitted>> {
        let (name, providers, address) = self.maintained(id, None).await?;
        let key = moonproof_ledger::signatures::schnorr_signing_key(&signing_key).map_err(|e| {
            Error::Maintenance {
                contract: name.clone(),
                message: format!("not a signing key: {e}"),
            }
        })?;
        let tx = ContractMaintenanceTx::new(providers, address);
        Box::pin(self.maintenance(&name, |options, mut rng| async move {
            Box::pin(tx.replace_authority(&mut rng, key, options)).await
        }))
        .await
    }

    async fn artifact(&self, id: ContractId) -> Result<Artifact> {
        let contracts = self.contracts.lock().await;
        contracts
            .get(id.index())
            .map(|d| d.artifact.clone())
            .ok_or_else(|| Error::UnknownContractId(id.to_string()))
    }

    async fn read(&self, id: ContractId, field: &str) -> Result<RuntimeValue> {
        let (artifact, state) = self.state_of(id).await?;
        let descriptor = artifact.ledger_field(field)?;
        crate::ledger::read(&state, descriptor).map_err(|message| Error::Ledger {
            contract: artifact.name().to_owned(),
            field: field.to_owned(),
            message,
        })
    }

    async fn ledger(&self, id: ContractId) -> Result<RuntimeValue> {
        let (artifact, state) = self.state_of(id).await?;
        let mut fields = std::collections::BTreeMap::new();
        for descriptor in artifact.ledger_fields() {
            let value =
                crate::ledger::read(&state, descriptor).map_err(|message| Error::Ledger {
                    contract: artifact.name().to_owned(),
                    field: descriptor.name.clone(),
                    message,
                })?;
            fields.insert(descriptor.name.clone(), value);
        }
        Ok(RuntimeValue::Object(fields))
    }

    async fn private_state(&self, id: ContractId) -> Result<RuntimeValue> {
        let contracts = self.contracts.lock().await;
        contracts
            .get(id.index())
            .map(|d| d.private_state.clone())
            .ok_or_else(|| Error::UnknownContractId(id.to_string()))
    }

    async fn address(&self, id: ContractId) -> Result<String> {
        Ok(moonproof_runtime::contract_address_to_hex(
            &self.contract_address(id).await?,
        ))
    }

    async fn holder(&self, id: ContractId) -> Result<Holder> {
        Ok(Holder::Contract(self.contract_address(id).await?.0 .0))
    }

    async fn minted_token(&self, id: ContractId, domain_sep: [u8; 32]) -> Result<Token> {
        let address = self.contract_address(id).await?;
        Ok(Token::Unshielded(
            address
                .custom_unshielded_token_type(HashOutput(domain_sep))
                .0
                 .0,
        ))
    }

    async fn merkle_path(
        &self,
        id: ContractId,
        field: &str,
        leaf: &RuntimeValue,
        index: Option<u64>,
    ) -> Result<Option<RuntimeValue>> {
        let (artifact, state) = self.state_of(id).await?;
        let descriptor = artifact.ledger_field(field)?;
        crate::ledger::merkle_path(&state, descriptor, leaf, index).map_err(|message| {
            Error::Ledger {
                contract: artifact.name().to_owned(),
                field: field.to_owned(),
                message,
            }
        })
    }

    async fn public_state(&self, id: ContractId) -> Result<Vec<u8>> {
        let (artifact, state) = self.state_of(id).await?;
        let mut out = Vec::new();
        moonproof_ledger::serialize::tagged_serialize(&state.data, &mut out).map_err(|e| {
            Error::Ledger {
                contract: artifact.name().to_owned(),
                field: "<state>".to_owned(),
                message: e.to_string(),
            }
        })?;
        Ok(out)
    }

    async fn balance(&self, holder: Holder, token: Token) -> Result<u128> {
        match holder {
            Holder::Contract(address) => {
                let id = {
                    let contracts = self.contracts.lock().await;
                    contracts
                        .iter()
                        .position(|d| d.contract.contract_address().0 .0 == address)
                        .map(ContractId::from_index)
                };
                let Some(id) = id else {
                    return Err(
                        self.unsupported("the balance of a contract this chain did not deploy")
                    );
                };
                let (_, state) = self.state_of(id).await?;
                Ok(state.balance.get(&token.to_ledger()).map_or(0, |b| *b))
            }
            Holder::User(user) if user == self.account.user_address() => {
                let Token::Unshielded(token) = token else {
                    return Err(
                        self.unsupported("a user balance in a token other than an unshielded one")
                    );
                };
                let synced = self
                    .signer
                    .sync()
                    .await
                    .map_err(|e| self.ledger_error(&e))?;
                let balances = moonproof_wallet::connector::unshielded_balances(&synced)
                    .map_err(|e| self.ledger_error(&e))?;
                Ok(balances
                    .get(&crate::effects::hex(&token))
                    .copied()
                    .unwrap_or(0))
            }
            Holder::User(_) => {
                Err(self.unsupported("the balance of a user other than the signing wallet"))
            }
        }
    }

    async fn fund(&self, _holder: Holder, _token: Token, _amount: u128) -> Result<()> {
        Err(self.unsupported("fund"))
    }

    async fn now(&self) -> Result<u64> {
        let synced = self
            .signer
            .synced()
            .await
            .map_err(|e| self.ledger_error(&e))?;
        Ok(synced.chain_tip_ts().to_secs())
    }

    async fn advance(&self, _seconds: u64) -> Result<()> {
        Err(self.unsupported("advance"))
    }

    async fn snapshot(&self) -> Result<Snapshot> {
        Err(self.unsupported("snapshot"))
    }

    async fn revert(&self, _snapshot: Snapshot) -> Result<()> {
        Err(self.unsupported("revert"))
    }
}

impl NetworkChain {
    /// Call `circuit` of contract `id`: submitted on its own, or merged
    /// into `batch`'s transaction.
    async fn call_with(
        &self,
        batch: Option<&Batch>,
        id: ContractId,
        circuit: &str,
        args: RuntimeValue,
        caller: &Account,
    ) -> Result<CallOutcome> {
        self.check_signer(caller)?;
        let mut contracts = self.contracts.lock().await;
        let deployed = contracts
            .get_mut(id.index())
            .ok_or_else(|| Error::UnknownContractId(id.to_string()))?;
        deployed.artifact.circuit(circuit)?;
        let name = deployed.artifact.name().to_owned();
        let fail = |message: String| Error::Call {
            contract: name.clone(),
            circuit: circuit.to_owned(),
            message,
        };
        let (scope, private_state) = match batch {
            Some(batch) => {
                let mut batches = self.batches.lock().await;
                let batching = batches
                    .get_mut(&batch.id())
                    .ok_or(Error::UnknownBatch(batch.id()))?;
                let scope = Arc::clone(batching.scope.get_or_insert_with(|| {
                    Arc::new(TransactionContextImpl::new(
                        Arc::clone(&deployed.providers),
                        ScopedTransactionOptions::default(),
                    ))
                }));
                let private_state = batching
                    .private
                    .get(&id.index())
                    .cloned()
                    .unwrap_or_else(|| deployed.private_state.clone());
                (Some(scope), private_state)
            }
            None => (None, deployed.private_state.clone()),
        };
        // A batch holds the turn until it lands.
        let _turn = match scope {
            Some(_) => None,
            None => Some(self.signer.turn().await),
        };
        let context = self
            .signer
            .submit_context()
            .await
            .map_err(|e| fail(format!("{e:#}")))?;
        let options = CallOptions {
            current_time: context.current_time,
            network_id: context.network_id,
            fee_balancing: Some(context.fee_balancing),
            initial_private_state: Some(private_state),
            ..CallOptions::default()
        };
        let mut rng = self.rng();
        let call_result = Box::pin(deployed.contract.calls().call_with_optional_scope(
            &mut rng,
            CircuitId::new(circuit.to_owned()),
            args,
            options,
            scope.as_ref(),
        ))
        .await;
        if scope.is_none() {
            self.signer.forget_sync().await;
        }
        let outcome = call_result.map_err(|e| match e {
            ContractRuntimeError::AssertionFailed(reason) => Error::Reverted {
                contract: name.clone(),
                circuit: circuit.to_owned(),
                reason,
            },
            other => fail(other.to_string()),
        })?;
        let result = &outcome.unsubmitted.result;
        let next_private = result.private.next_private_state.clone();
        match batch {
            Some(batch) => {
                if let Some(batching) = self.batches.lock().await.get_mut(&batch.id()) {
                    batching.private.insert(id.index(), next_private);
                }
            }
            None => deployed.private_state = next_private,
        }
        let public_data = transcript_bytes(&result.public.partitioned_transcript)
            .map_err(|e| fail(format!("serializing the transcript: {e}")))?;
        Ok(network_call_outcome(
            result.private.result.clone(),
            transcript_effects(&result.public.partitioned_transcript),
            result
                .public
                .events
                .iter()
                .map(|e| Event::from_runtime(&e.event))
                .collect(),
            public_data,
            outcome.finalized.as_ref().map(|f| Submitted {
                tx_hash: f.finalized.tx_hash.as_str().to_owned(),
                block_height: f.finalized.block_height,
            }),
        ))
    }

    /// What maintaining contract `id` needs: its name, providers and
    /// address, with `circuit` checked against its artifact.
    async fn maintained(
        &self,
        id: ContractId,
        circuit: Option<&str>,
    ) -> Result<(String, Arc<ErasedProviders>, ContractAddress)> {
        let contracts = self.contracts.lock().await;
        let deployed = contracts
            .get(id.index())
            .ok_or_else(|| Error::UnknownContractId(id.to_string()))?;
        if let Some(circuit) = circuit {
            deployed.artifact.circuit(circuit)?;
        }
        Ok((
            deployed.artifact.name().to_owned(),
            Arc::clone(&deployed.providers),
            *deployed.contract.contract_address(),
        ))
    }

    /// Submit one maintenance transaction in the signer's turn.
    async fn maintenance<F, Fut>(&self, contract: &str, submit: F) -> Result<Option<Submitted>>
    where
        F: FnOnce(MaintenanceOptions, rand::rngs::StdRng) -> Fut + Send,
        Fut: std::future::Future<
                Output = std::result::Result<
                    moonproof_contracts::types::FinalizedTxData,
                    ContractRuntimeError,
                >,
            > + Send,
    {
        let fail = |message: String| Error::Maintenance {
            contract: contract.to_owned(),
            message,
        };
        let _turn = self.signer.turn().await;
        let context = self
            .signer
            .submit_context()
            .await
            .map_err(|e| fail(format!("{e:#}")))?;
        let options = MaintenanceOptions {
            current_time: context.current_time,
            network_id: context.network_id,
            fee_balancing: Some(context.fee_balancing),
        };
        let submitted = submit(options, self.rng()).await;
        self.signer.forget_sync().await;
        let finalized = submitted.map_err(|e| fail(e.to_string()))?;
        Ok(Some(Submitted {
            tx_hash: finalized.tx_hash.as_str().to_owned(),
            block_height: finalized.block_height,
        }))
    }

    fn ledger_error(&self, error: &dyn std::fmt::Display) -> Error {
        Error::Network {
            network: self.signer.network().name.clone(),
            message: error.to_string(),
        }
    }
}

fn network_call_outcome(
    result: RuntimeValue,
    effects: CallEffects,
    events: Vec<Event>,
    public_data: Vec<u8>,
    submitted: Option<Submitted>,
) -> CallOutcome {
    CallOutcome {
        result,
        effects,
        events,
        calls: Vec::new(),
        balance_changes: Vec::new(),
        public_data,
        submitted,
        trace: None,
        exposure_findings: Vec::new(),
        zkir_reports: Vec::new(),
        state_diffs: Vec::new(),
    }
}
