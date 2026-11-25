//! The in-process chain: deployed contracts, one clock, and snapshots.

use std::collections::BTreeMap;
use std::sync::Arc;

use moonproof_ledger::base_crypto::hash::HashOutput;
use moonproof_ledger::base_crypto::time::Timestamp;
use moonproof_runtime::IrExecutable;
use moonproof_runtime::witnesses::WitnessResult;
use moonproof_runtime_ir::RuntimeValue;
use moonproof_simulator::CircuitSimulator;
use sha2::{Digest, Sha256};
use tokio::sync::Mutex;

use crate::account::Account;
use crate::artifact::Artifact;
use crate::effects::{self, BalanceChange, CallEffects, Holder, Token};
use crate::error::{Error, Result};
use crate::events::Event;

/// The witnesses a contract's circuits call into, supplied by the host
/// (a JavaScript object of functions, a Rust implementation).
pub type Witnesses = Arc<dyn moonproof_runtime::witnesses::Witnesses>;

/// The block time a chain starts at: fixed, so a test that reads the
/// clock sees the same value on every run.
const GENESIS_TIME_SECS: u64 = 1_767_225_600;

#[derive(Clone)]
struct HostWitnesses(Witnesses);

impl std::fmt::Debug for HostWitnesses {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

impl moonproof_runtime::witnesses::Witnesses for HostWitnesses {
    fn invoke(
        &self,
        witness_name: &str,
        args: &RuntimeValue,
        private_state: &RuntimeValue,
    ) -> moonproof_runtime::ir::error::Result<WitnessResult> {
        self.0.invoke(witness_name, args, private_state)
    }
}

/// A contract deployed on a [`Chain`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ContractId(usize);

impl ContractId {
    /// The contract's position on its chain, for a host that hands ids
    /// across a language boundary.
    #[must_use]
    pub fn index(self) -> usize {
        self.0
    }

    /// The id a host handed back by its position.
    #[must_use]
    pub fn from_index(index: usize) -> Self {
        Self(index)
    }
}

impl std::fmt::Display for ContractId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "#{}", self.0)
    }
}

/// A saved chain state that [`Chain::revert`] returns to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Snapshot(u64);

impl Snapshot {
    /// The number identifying the snapshot on its chain.
    #[must_use]
    pub fn id(self) -> u64 {
        self.0
    }

    /// The snapshot a host handed back by its number.
    #[must_use]
    pub fn from_id(id: u64) -> Self {
        Self(id)
    }
}

/// What a circuit call returned and did.
#[derive(Debug, Clone)]
pub struct CallOutcome {
    /// The circuit's return value; `Null` for a circuit returning `[]`.
    pub result: RuntimeValue,
    /// What it claimed and moved, as the ledger would check it.
    pub effects: CallEffects,
    /// What it emitted, in order.
    pub events: Vec<Event>,
    /// The balances it changed.
    pub balance_changes: Vec<BalanceChange>,
}

struct Deployed {
    artifact: Artifact,
    sim: CircuitSimulator<HostWitnesses>,
}

struct Saved {
    now: Timestamp,
    contracts: Vec<moonproof_simulator::Snapshot>,
    accounts: Balances,
}

/// Users' unshielded balances, by user address.
type Balances = BTreeMap<[u8; 32], BTreeMap<Token, u128>>;

struct State {
    now: Timestamp,
    contracts: Vec<Deployed>,
    accounts: Balances,
    snapshots: BTreeMap<u64, Saved>,
    next_snapshot: u64,
}

/// An in-process chain: contracts execute their circuits directly
/// against their ledger state, without proofs, fees or a node.
///
/// Calls are atomic: a circuit that fails leaves its contract's state as
/// it was. One clock governs every contract; [`Self::advance`] moves it.
pub struct Chain {
    state: Mutex<State>,
}

impl Default for Chain {
    fn default() -> Self {
        Self::simulator()
    }
}

impl std::fmt::Debug for Chain {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Chain").finish_non_exhaustive()
    }
}

impl Chain {
    #[must_use]
    pub fn simulator() -> Self {
        Self {
            state: Mutex::new(State {
                now: Timestamp::from_secs(GENESIS_TIME_SECS),
                contracts: Vec::new(),
                accounts: BTreeMap::new(),
                snapshots: BTreeMap::new(),
                next_snapshot: 1,
            }),
        }
    }

    /// Deploy `artifact`, running its constructor with `args` as
    /// `deployer`, with `witnesses` serving its circuits and
    /// `private_state` as its starting private state.
    ///
    /// # Errors
    ///
    /// When the IR does not load or the constructor fails.
    pub async fn deploy(
        &self,
        artifact: &Artifact,
        args: RuntimeValue,
        witnesses: Witnesses,
        private_state: RuntimeValue,
        deployer: &Account,
    ) -> Result<ContractId> {
        let fail = |message: String| Error::Deploy {
            contract: artifact.name().to_owned(),
            message,
        };
        let executable = IrExecutable::from_path(artifact.ir_path(), Arc::new(HostWitnesses(witnesses)))
            .map_err(|e| fail(e.to_string()))?;
        let mut state = self.state.lock().await;
        let id = ContractId(state.contracts.len());
        let sim = CircuitSimulator::deploy_as(
            Arc::new(executable),
            args,
            deployer.coin_public_key(),
            private_state,
            state.now,
        )
        .await
        .map_err(|e| fail(e.to_string()))?
        .with_address(address_for(artifact.name(), id));
        state.contracts.push(Deployed {
            artifact: artifact.clone(),
            sim,
        });
        Ok(id)
    }

    /// Call `circuit` of contract `id` with `args` as `caller`. `args` is
    /// `Null` for a circuit taking none, the value itself for one taking
    /// one, and an array for several.
    ///
    /// # Errors
    ///
    /// When the contract has no such circuit, or the circuit's execution
    /// fails (an `assert` that does not hold); the contract's state is
    /// then unchanged.
    pub async fn call(&self, id: ContractId, circuit: &str, args: RuntimeValue, caller: &Account) -> Result<CallOutcome> {
        let mut state = self.state.lock().await;
        let State {
            now, contracts, accounts, ..
        } = &mut *state;
        let deployed = contracts
            .get_mut(id.0)
            .ok_or_else(|| Error::UnknownContractId(id.to_string()))?;
        deployed.artifact.circuit(circuit)?;
        let fail = |message: String| Error::Call {
            contract: deployed.artifact.name().to_owned(),
            circuit: circuit.to_owned(),
            message,
        };
        let before = deployed.sim.snapshot();
        deployed.sim.prank(caller.coin_public_key());
        deployed.sim.warp(*now);
        let result = deployed.sim.call(circuit, args).await.map_err(|e| fail(e.to_string()))?;
        let effects = CallEffects::from_ledger(&result.effects);
        let address = *deployed.sim.contract_address();
        let contract = address.0.0;
        let settled = effects::settle(
            &effects,
            contract,
            caller.user_address(),
            |domain_sep| Token::Unshielded(address.custom_unshielded_token_type(HashOutput(domain_sep)).0.0),
            |holder, token| match holder {
                Holder::Contract(c) if c == contract => deployed.sim.balance(token.to_ledger()),
                Holder::Contract(_) => 0,
                Holder::User(user) => user_balance(accounts, user, token),
            },
        );
        let balance_changes = match settled {
            Ok(changes) => changes,
            Err(message) => {
                deployed.sim.revert_to(before);
                return Err(fail(message));
            },
        };
        for change in &balance_changes {
            match change.holder {
                Holder::Contract(_) => {
                    let token = change.token.to_ledger();
                    let next = apply(deployed.sim.balance(token), change.delta);
                    deployed.sim.set_balance(token, next);
                },
                Holder::User(user) => {
                    let next = apply(user_balance(accounts, user, change.token), change.delta);
                    set_user_balance(accounts, user, change.token, next);
                },
            }
        }
        Ok(CallOutcome {
            result: result.result,
            events: result.emitted_events.iter().map(Event::from_runtime).collect(),
            effects,
            balance_changes,
        })
    }

    /// Add `amount` of `token` to `holder`'s balance: an account's, or a
    /// deployed contract's.
    ///
    /// # Errors
    ///
    /// When `holder` is a contract not deployed on this chain.
    pub async fn fund(&self, holder: Holder, token: Token, amount: u128) -> Result<()> {
        let mut state = self.state.lock().await;
        match holder {
            Holder::User(user) => {
                let next = user_balance(&state.accounts, user, token).saturating_add(amount);
                set_user_balance(&mut state.accounts, user, token, next);
            },
            Holder::Contract(address) => {
                let deployed = state
                    .contracts
                    .iter_mut()
                    .find(|d| d.sim.contract_address().0.0 == address)
                    .ok_or_else(|| Error::UnknownContractId(effects::hex(&address)))?;
                let token = token.to_ledger();
                let next = deployed.sim.balance(token).saturating_add(amount);
                deployed.sim.set_balance(token, next);
            },
        }
        Ok(())
    }

    /// `holder`'s balance of `token`.
    pub async fn balance(&self, holder: Holder, token: Token) -> u128 {
        let state = self.state.lock().await;
        match holder {
            Holder::User(user) => user_balance(&state.accounts, user, token),
            Holder::Contract(address) => state
                .contracts
                .iter()
                .find(|d| d.sim.contract_address().0.0 == address)
                .map_or(0, |d| d.sim.balance(token.to_ledger())),
        }
    }

    /// Contract `id` as a balance holder.
    ///
    /// # Errors
    ///
    /// When there is no contract `id`.
    pub async fn holder(&self, id: ContractId) -> Result<Holder> {
        let state = self.state.lock().await;
        let deployed = state
            .contracts
            .get(id.0)
            .ok_or_else(|| Error::UnknownContractId(id.to_string()))?;
        Ok(Holder::Contract(deployed.sim.contract_address().0.0))
    }

    /// The unshielded token contract `id` mints under `domain_sep`.
    ///
    /// # Errors
    ///
    /// When there is no contract `id`.
    pub async fn minted_token(&self, id: ContractId, domain_sep: [u8; 32]) -> Result<Token> {
        let state = self.state.lock().await;
        let deployed = state
            .contracts
            .get(id.0)
            .ok_or_else(|| Error::UnknownContractId(id.to_string()))?;
        let address = *deployed.sim.contract_address();
        Ok(Token::Unshielded(address.custom_unshielded_token_type(HashOutput(domain_sep)).0.0))
    }

    /// Contract `id`'s ledger field `field`, decoded by its declared type.
    ///
    /// # Errors
    ///
    /// When the contract has no such field or its cell does not decode.
    pub async fn read(&self, id: ContractId, field: &str) -> Result<RuntimeValue> {
        let state = self.state.lock().await;
        let deployed = state
            .contracts
            .get(id.0)
            .ok_or_else(|| Error::UnknownContractId(id.to_string()))?;
        let descriptor = deployed.artifact.ledger_field(field)?;
        crate::ledger::read(deployed.sim.contract_state(), descriptor).map_err(|message| Error::Ledger {
            contract: deployed.artifact.name().to_owned(),
            field: field.to_owned(),
            message,
        })
    }

    /// Every ledger field of contract `id`, keyed by name.
    ///
    /// # Errors
    ///
    /// As [`Self::read`], for the first field that does not decode.
    pub async fn ledger(&self, id: ContractId) -> Result<RuntimeValue> {
        let state = self.state.lock().await;
        let deployed = state
            .contracts
            .get(id.0)
            .ok_or_else(|| Error::UnknownContractId(id.to_string()))?;
        let mut fields = BTreeMap::new();
        for descriptor in deployed.artifact.ledger_fields() {
            let value = crate::ledger::read(deployed.sim.contract_state(), descriptor).map_err(|message| Error::Ledger {
                contract: deployed.artifact.name().to_owned(),
                field: descriptor.name.clone(),
                message,
            })?;
            fields.insert(descriptor.name.clone(), value);
        }
        Ok(RuntimeValue::Object(fields))
    }

    /// Contract `id`'s private state, as its witnesses last left it.
    ///
    /// # Errors
    ///
    /// When there is no contract `id`.
    pub async fn private_state(&self, id: ContractId) -> Result<RuntimeValue> {
        let state = self.state.lock().await;
        let deployed = state
            .contracts
            .get(id.0)
            .ok_or_else(|| Error::UnknownContractId(id.to_string()))?;
        Ok(deployed.sim.private_state().clone())
    }

    /// The artifact contract `id` was deployed from.
    ///
    /// # Errors
    ///
    /// When there is no contract `id`.
    pub async fn artifact(&self, id: ContractId) -> Result<Artifact> {
        let state = self.state.lock().await;
        state
            .contracts
            .get(id.0)
            .map(|deployed| deployed.artifact.clone())
            .ok_or_else(|| Error::UnknownContractId(id.to_string()))
    }

    /// Contract `id`'s address, hex-encoded.
    ///
    /// # Errors
    ///
    /// When there is no contract `id`.
    pub async fn address(&self, id: ContractId) -> Result<String> {
        let state = self.state.lock().await;
        let deployed = state
            .contracts
            .get(id.0)
            .ok_or_else(|| Error::UnknownContractId(id.to_string()))?;
        Ok(moonproof_runtime::contract_address_to_hex(deployed.sim.contract_address()))
    }

    /// The chain's block time, in seconds since the Unix epoch.
    pub async fn now(&self) -> u64 {
        self.state.lock().await.now.to_secs()
    }

    /// Move the chain's clock `seconds` forward.
    pub async fn advance(&self, seconds: u64) {
        let mut state = self.state.lock().await;
        state.now = Timestamp::from_secs(state.now.to_secs().saturating_add(seconds));
    }

    /// Save the chain's state: every contract's, and the clock.
    pub async fn snapshot(&self) -> Snapshot {
        let mut state = self.state.lock().await;
        let id = state.next_snapshot;
        state.next_snapshot += 1;
        let saved = Saved {
            now: state.now,
            contracts: state.contracts.iter().map(|d| d.sim.snapshot()).collect(),
            accounts: state.accounts.clone(),
        };
        state.snapshots.insert(id, saved);
        Snapshot(id)
    }

    /// Return the chain to `snapshot`: contracts deployed since are gone,
    /// the others and the clock are as they were. The snapshot stays
    /// usable, so one setup can be returned to before every test.
    ///
    /// # Errors
    ///
    /// When `snapshot` was not taken on this chain.
    pub async fn revert(&self, snapshot: Snapshot) -> Result<()> {
        let mut state = self.state.lock().await;
        let saved = state
            .snapshots
            .get(&snapshot.0)
            .ok_or(Error::UnknownSnapshot(snapshot.0))?;
        let now = saved.now;
        let contracts = saved.contracts.clone();
        let accounts = saved.accounts.clone();
        state.contracts.truncate(contracts.len());
        for (deployed, snap) in state.contracts.iter_mut().zip(contracts) {
            deployed.sim.revert_to(snap);
        }
        state.now = now;
        state.accounts = accounts;
        Ok(())
    }
}

fn user_balance(accounts: &Balances, user: [u8; 32], token: Token) -> u128 {
    accounts.get(&user).and_then(|tokens| tokens.get(&token)).copied().unwrap_or(0)
}

fn set_user_balance(accounts: &mut Balances, user: [u8; 32], token: Token, amount: u128) {
    let tokens = accounts.entry(user).or_default();
    if amount == 0 {
        tokens.remove(&token);
    } else {
        tokens.insert(token, amount);
    }
}

/// `balance` moved by `delta`, which settling has already kept from going
/// negative.
fn apply(balance: u128, delta: i128) -> u128 {
    if delta >= 0 {
        balance.saturating_add(delta.unsigned_abs())
    } else {
        balance.saturating_sub(delta.unsigned_abs())
    }
}

/// A distinct, stable address per contract on a chain.
fn address_for(name: &str, id: ContractId) -> moonproof_contracts::types::ContractAddress {
    let digest: [u8; 32] = Sha256::digest(format!("moonproof testkit contract {name} {}", id.0)).into();
    moonproof_contracts::types::ContractAddress(HashOutput(digest))
}
