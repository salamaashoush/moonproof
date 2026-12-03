//! A network [`ContractChain`] driven by caller-supplied contract providers
//! (for example, a browser dApp connector wallet + HTTP proof server + HTTP
//! ZK-config provider + indexer). Works on both native hosts and `wasm32`.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use moonproof_contracts::providers::ErasedProviders;
use moonproof_contracts::transaction::{ScopedTransactionOptions, TransactionContextImpl};
use moonproof_contracts::tx_interfaces::{
    CallOptions, CircuitMaintenanceTx, ContractMaintenanceTx, MaintenanceOptions,
};
use moonproof_contracts::types::{CircuitId, ContractAddress};
use moonproof_contracts::{
    deploy_contract, find_deployed_contract, query_full, Contract, ContractRuntimeError,
    DeployOptions, FindDeployedContractOptions,
};
use moonproof_ledger::base_crypto::hash::HashOutput;
use moonproof_ledger::base_crypto::time::Timestamp;
use moonproof_ledger::onchain_runtime::state::ContractState;
use moonproof_ledger::Db;
use moonproof_macros::async_trait;
use moonproof_runtime::IrExecutable;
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

/// Supplies contract providers, chain time, and optional user balance
/// lookup for a [`ProviderChain`].
#[async_trait]
pub trait ProviderFactory: Send + Sync {
    /// Providers for deploying / calling `artifact` (typically cached per
    /// artifact name or URL).
    async fn providers_for(&self, artifact: &Artifact) -> Result<Arc<ErasedProviders>>;

    /// Current chain block time in seconds since the Unix epoch.
    async fn current_time_secs(&self) -> Result<u64>;

    /// Optional lookup for the connected wallet's own balance of `token`.
    /// Returning `Ok(None)` reports the balance query as unsupported.
    async fn user_balance(&self, _user: [u8; 32], _token: Token) -> Result<Option<u128>> {
        Ok(None)
    }
}

/// Optional persistence hook for contract private state, keyed by
/// `(network_id, contract_address_hex)`.
pub trait PrivateStatePersistence: Send + Sync {
    fn load(&self, network_id: &str, address: &str) -> Result<Option<RuntimeValue>>;
    fn save(&self, network_id: &str, address: &str, value: &RuntimeValue) -> Result<()>;
}

struct Deployed {
    artifact: Artifact,
    contract: Contract<LayeredWitnesses>,
    providers: Arc<ErasedProviders>,
    private_state: RuntimeValue,
}

struct Batching {
    scope: Option<Arc<TransactionContextImpl>>,
    private: HashMap<usize, RuntimeValue>,
}

/// A network [`ContractChain`] backed by an external wallet and
/// [`ProviderFactory`] (e.g., a browser dApp connector + HTTP proof server).
pub struct ProviderChain {
    kind: String,
    network_id: String,
    account: Account,
    factory: Arc<dyn ProviderFactory>,
    persistence: Option<Arc<dyn PrivateStatePersistence>>,
    contracts: Mutex<Vec<Deployed>>,
    batches: Mutex<HashMap<u64, Batching>>,
    next_batch: AtomicU64,
}

impl std::fmt::Debug for ProviderChain {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProviderChain")
            .field("kind", &self.kind)
            .field("network_id", &self.network_id)
            .field("account", &self.account)
            .finish_non_exhaustive()
    }
}

impl ProviderChain {
    #[must_use]
    pub fn new(
        kind: impl Into<String>,
        network_id: impl Into<String>,
        account: Account,
        factory: Arc<dyn ProviderFactory>,
    ) -> Self {
        Self {
            kind: kind.into(),
            network_id: network_id.into(),
            account,
            factory,
            persistence: None,
            contracts: Mutex::new(Vec::new()),
            batches: Mutex::new(HashMap::new()),
            next_batch: AtomicU64::new(1),
        }
    }

    #[must_use]
    pub fn with_persistence(mut self, persistence: Arc<dyn PrivateStatePersistence>) -> Self {
        self.persistence = Some(persistence);
        self
    }

    fn unsupported(&self, operation: &'static str) -> Error {
        Error::Unsupported {
            operation,
            chain: self.kind.clone(),
        }
    }

    fn check_signer(&self, account: &Account) -> Result<()> {
        if account.coin_public_key() == self.account.coin_public_key() {
            return Ok(());
        }
        Err(Error::Account {
            name: account.name().to_owned(),
            message: format!(
                "on {}, only the connected wallet `{}` can sign, and this account has other keys",
                self.kind,
                self.account.name()
            ),
        })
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

    fn save_private_state(&self, address: &ContractAddress, value: &RuntimeValue) -> Result<()> {
        if let Some(ref store) = self.persistence {
            let hex = moonproof_runtime::contract_address_to_hex(address);
            store.save(&self.network_id, &hex, value)?;
        }
        Ok(())
    }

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
        let now_secs = self
            .factory
            .current_time_secs()
            .await
            .map_err(|e| fail(format!("{e:#}")))?;
        let options = CallOptions {
            current_time: Timestamp::from_secs(now_secs),
            network_id: self.network_id.clone(),
            fee_balancing: None,
            initial_private_state: Some(private_state),
            ..CallOptions::default()
        };
        let mut rng = rand::rngs::StdRng::from_entropy();
        let call_result = Box::pin(deployed.contract.calls().call_with_optional_scope(
            &mut rng,
            CircuitId::new(circuit.to_owned()),
            args,
            options,
            scope.as_ref(),
        ))
        .await;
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
        if let Some(batch) = batch {
            if let Some(batching) = self.batches.lock().await.get_mut(&batch.id()) {
                batching.private.insert(id.index(), next_private);
            }
        } else {
            let addr = *deployed.contract.contract_address();
            deployed.private_state = next_private.clone();
            self.save_private_state(&addr, &next_private)?;
        }
        let public_data = transcript_bytes(&result.public.partitioned_transcript)
            .map_err(|e| fail(format!("serializing the transcript: {e}")))?;
        Ok(CallOutcome {
            result: result.private.result.clone(),
            effects: transcript_effects(&result.public.partitioned_transcript),
            events: result
                .public
                .events
                .iter()
                .map(|e| Event::from_runtime(&e.event))
                .collect(),
            calls: Vec::new(),
            balance_changes: Vec::new(),
            public_data,
            submitted: outcome.finalized.as_ref().map(|f| Submitted {
                tx_hash: f.finalized.tx_hash.as_str().to_owned(),
                block_height: f.finalized.block_height,
            }),
            trace: None,
            exposure_findings: Vec::new(),
            zkir_reports: Vec::new(),
            state_diffs: Vec::new(),
        })
    }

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

    async fn maintenance_options(&self, contract: &str) -> Result<MaintenanceOptions> {
        let now_secs = self
            .factory
            .current_time_secs()
            .await
            .map_err(|e| Error::Maintenance {
                contract: contract.to_owned(),
                message: format!("{e:#}"),
            })?;
        Ok(MaintenanceOptions {
            current_time: Timestamp::from_secs(now_secs),
            network_id: self.network_id.clone(),
            fee_balancing: None,
        })
    }
}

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
impl ContractChain for ProviderChain {
    fn kind(&self) -> &str {
        &self.kind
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
        let providers = self.factory.providers_for(artifact).await?;
        let executable = IrExecutable::new(
            Arc::clone(artifact.ir()),
            Arc::new(LayeredWitnesses::new(witnesses)),
        )
        .with_verifier_keys(artifact.verifier_keys().clone());
        let now_secs = self
            .factory
            .current_time_secs()
            .await
            .map_err(|e| fail(format!("{e:#}")))?;
        let options = DeployOptions {
            constructor_args: args,
            initial_private_state: private_state.clone(),
            signing_key: None,
            additional_coin_enc_public_key_mappings: None,
            current_time: Timestamp::from_secs(now_secs),
            network_id: self.network_id.clone(),
            persistent_state: None,
            fee_balancing: None,
            register_circuits: None,
        };
        let mut rng = rand::rngs::StdRng::from_entropy();
        let contract = Box::pin(deploy_contract(
            &mut rng,
            Arc::new(executable),
            Arc::clone(&providers),
            options,
        ))
        .await
        .map_err(|e| fail(e.to_string()))?;
        let addr = *contract.contract_address();
        self.save_private_state(&addr, &private_state)?;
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
        let addr_hex = crate::effects::hex(&address);
        let fail = |message: String| Error::Join {
            contract: artifact.name().to_owned(),
            address: addr_hex.clone(),
            message,
        };
        let providers = self.factory.providers_for(artifact).await?;
        let executable = IrExecutable::new(
            Arc::clone(artifact.ir()),
            Arc::new(LayeredWitnesses::new(witnesses)),
        )
        .with_verifier_keys(artifact.verifier_keys().clone());
        let mut rng = rand::rngs::StdRng::from_entropy();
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
        let resolved_private = if matches!(private_state, RuntimeValue::Null) {
            match &self.persistence {
                Some(store) => store
                    .load(&self.network_id, &addr_hex)?
                    .unwrap_or(private_state),
                None => private_state,
            }
        } else {
            self.save_private_state(contract.contract_address(), &private_state)?;
            private_state
        };
        let mut contracts = self.contracts.lock().await;
        contracts.push(Deployed {
            artifact: artifact.clone(),
            contract,
            providers,
            private_state: resolved_private,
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

    async fn begin_batch(&self) -> Result<Batch> {
        let id = self.next_batch.fetch_add(1, Ordering::Relaxed);
        self.batches.lock().await.insert(
            id,
            Batching {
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
        let finalized = scope
            .submit()
            .await
            .map_err(|e| Error::Batch(e.to_string()))?;
        let mut contracts = self.contracts.lock().await;
        for (i, private_state) in batching.private {
            if let Some(deployed) = contracts.get_mut(i) {
                let addr = *deployed.contract.contract_address();
                deployed.private_state = private_state.clone();
                self.save_private_state(&addr, &private_state)?;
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
        let options = self.maintenance_options(&name).await?;
        let tx = CircuitMaintenanceTx::new(providers, address, CircuitId::new(circuit.to_owned()));
        let mut rng = rand::rngs::StdRng::from_entropy();
        let finalized = Box::pin(tx.remove_verifier_key(&mut rng, options))
            .await
            .map_err(|e| Error::Maintenance {
                contract: name,
                message: e.to_string(),
            })?;
        Ok(Some(Submitted {
            tx_hash: finalized.tx_hash.as_str().to_owned(),
            block_height: finalized.block_height,
        }))
    }

    async fn insert_verifier_key(
        &self,
        id: ContractId,
        circuit: &str,
        key: &[u8],
    ) -> Result<Option<Submitted>> {
        let (name, providers, address) = self.maintained(id, Some(circuit)).await?;
        let options = self.maintenance_options(&name).await?;
        let tx = CircuitMaintenanceTx::new(providers, address, CircuitId::new(circuit.to_owned()));
        let key = moonproof_contracts::types::VerifierKey::new(key.to_vec());
        let mut rng = rand::rngs::StdRng::from_entropy();
        let finalized = Box::pin(tx.insert_verifier_key(&mut rng, key, options))
            .await
            .map_err(|e| Error::Maintenance {
                contract: name,
                message: e.to_string(),
            })?;
        Ok(Some(Submitted {
            tx_hash: finalized.tx_hash.as_str().to_owned(),
            block_height: finalized.block_height,
        }))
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
        let options = self.maintenance_options(&name).await?;
        let tx = ContractMaintenanceTx::new(providers, address);
        let mut rng = rand::rngs::StdRng::from_entropy();
        let finalized = Box::pin(tx.replace_authority(&mut rng, key, options))
            .await
            .map_err(|e| Error::Maintenance {
                contract: name,
                message: e.to_string(),
            })?;
        Ok(Some(Submitted {
            tx_hash: finalized.tx_hash.as_str().to_owned(),
            block_height: finalized.block_height,
        }))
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
            Holder::User(user) => match self.factory.user_balance(user, token).await? {
                Some(bal) => Ok(bal),
                None => Err(self.unsupported("user balance")),
            },
        }
    }

    async fn fund(&self, _holder: Holder, _token: Token, _amount: u128) -> Result<()> {
        Err(self.unsupported("fund"))
    }

    async fn now(&self) -> Result<u64> {
        self.factory.current_time_secs().await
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
