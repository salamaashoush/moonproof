//! A contract call that takes shielded and unshielded tokens leaves
//! both unpaid; the wallet balancing it (`balanceUnsealedTransaction`)
//! supplies them from its own coins, as midnight-wallet does.
//!
//! The `token_deposit` fixture's `deposit(coin, night)` receives a
//! shielded coin and `night` NIGHT. The offline test checks the call
//! leaves exactly those two deficits and that the facade closes them;
//! the live test deploys the contract and lands the call through a
//! [`ConnectedWallet`] standing in as the dApp's wallet.

#[path = "../../wallet/tests/support/funding.rs"]
mod funding;

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration as StdDuration;

use moonproof_contracts::contract::{deploy_contract, DeployOptions};
use moonproof_contracts::providers::{
    ErasedProviders, FileSystemZkConfigProvider, InMemoryPrivateStateProvider,
    InProcessProofProvider, IndexerPublicDataProvider, NodeClientMidnightProvider, WalletProvider,
    ZkConfigProvider,
};
use moonproof_contracts::tx_interfaces::CallOptions;
use moonproof_contracts::tx_phase::{FinalizedTx, ProvenTx};
use moonproof_contracts::unproven_call_tx::{
    create_unproven_call_tx_from_initial_states, BuildCallOptions, InitialStates,
};
use moonproof_contracts::utils::ledger_utils::build_contract_deploy;
use moonproof_contracts::utils::zswap_utils::CompactZswapLocalState;
use moonproof_contracts::TxStatus;
use moonproof_ledger::base_crypto::time::Timestamp;
use moonproof_ledger::coin_structure::coin::{
    Info as CoinInfo, Nonce, ShieldedTokenType, TokenType as LedgerTokenType, NIGHT,
};
use moonproof_ledger::ledger::structure::{ProofPreimageMarker, Transaction, INITIAL_PARAMETERS};
use moonproof_ledger::signatures::Signature;
use moonproof_ledger::storage::db::InMemoryDB;
use moonproof_ledger::transient_crypto::commitment::PedersenRandomness;
use moonproof_ledger::transient_crypto::hash::HashOutput;
use moonproof_macros::async_trait;
use moonproof_node_client::{Config as NodeClientConfig, PolkadotNodeClient};
use moonproof_prover::{EngineProvingProvider, ProverEngine};
use moonproof_runtime::executable::ConstructorContext;
use moonproof_runtime::types::{CircuitId, CoinPublicKey, EncPublicKey};
use moonproof_runtime::{IrDriverError, IrExecutable, Witnesses};
use moonproof_runtime_ir::RuntimeValue as Value;
use moonproof_test_fixtures::require_local_dev;
use moonproof_wallet::abstractions::NetworkId;
use moonproof_wallet::session::{ConnectedWallet, ProvingBackend};
use moonproof_wallet::shielded::ShieldedState;
use moonproof_wallet::unshielded::{UnshieldedUpdate, UnshieldedUtxo, UtxoId, UtxoMeta};
use moonproof_wallet::{
    balance_unproven_transaction, imbalances_of, DustState, FacadeState, FinalizedTransaction,
    TokenType, TransferOptions, TransferSigningKeys, UnshieldedState, UtxoWithMeta, Wallet,
};
use rand::rngs::{OsRng, StdRng};
use rand::{RngCore, SeedableRng};
use url::Url;

use funding::{fresh_session, fund, genesis_session, genesis_shielded_token, Grant, SYNC_INTERVAL};

const NIGHT_HEX: &str = "0000000000000000000000000000000000000000000000000000000000000000";
const DEPOSIT_SHIELDED: u128 = 500;
const DEPOSIT_NIGHT: u128 = 1_000_000;

#[derive(Debug, Default)]
struct DepositWitnesses;

impl Witnesses for DepositWitnesses {
    fn invoke(
        &self,
        witness_name: &str,
        _args: &Value,
        private_state: &Value,
    ) -> Result<moonproof_runtime::witnesses::WitnessResult, IrDriverError> {
        match witness_name {
            "createZswapInput" | "createZswapOutput" => {
                Ok(moonproof_runtime::witnesses::WitnessResult {
                    observed: Value::Array(Vec::new()),
                    next_private_state: private_state.clone(),
                })
            }
            other => Err(IrDriverError::Witness(format!(
                "unexpected witness '{other}' for token_deposit"
            ))),
        }
    }
}

fn fixture_root() -> PathBuf {
    let mut p = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    p.pop();
    p.pop();
    p.push("crates/test-fixtures/contracts/token_deposit");
    p
}

async fn executable() -> Arc<IrExecutable<DepositWitnesses>> {
    let vk = FileSystemZkConfigProvider::new(fixture_root())
        .get_verifier_key(&CircuitId::new("deposit"))
        .await
        .expect("token_deposit deposit.verifier loads");
    Arc::new(
        IrExecutable::from_path(
            fixture_root().join("runtime-ir.cbor"),
            Arc::new(DepositWitnesses),
        )
        .expect("token_deposit runtime-ir.cbor loads")
        .with_verifier_key("deposit", vk),
    )
}

fn deposit_args(token: ShieldedTokenType) -> Value {
    let mut nonce = [0u8; 32];
    OsRng.fill_bytes(&mut nonce);
    let mut coin = BTreeMap::new();
    coin.insert("nonce".to_owned(), Value::Bytes(nonce.to_vec()));
    coin.insert("color".to_owned(), Value::Bytes(token.0 .0.to_vec()));
    coin.insert(
        "value".to_owned(),
        Value::Int(i128::try_from(DEPOSIT_SHIELDED).unwrap()),
    );
    let mut args = BTreeMap::new();
    args.insert("coin".to_owned(), Value::Object(coin));
    args.insert(
        "night".to_owned(),
        Value::Int(i128::try_from(DEPOSIT_NIGHT).unwrap()),
    );
    Value::Object(args)
}

fn coin_public_key(state: &ShieldedState) -> CoinPublicKey {
    CoinPublicKey(state.coin_public_key().0 .0)
}

fn encryption_public_key(state: &ShieldedState) -> EncPublicKey {
    use moonproof_ledger::serialize::Serializable;
    let mut bytes = Vec::with_capacity(32);
    state.encryption_public_key().serialize(&mut bytes).unwrap();
    EncPublicKey(bytes.try_into().expect("a 32-byte encryption key"))
}

/// A facade for `wallet` holding 2000 of the shielded `token` and
/// 5 NIGHT, more than one deposit takes.
fn facade_holding(wallet: &Wallet, token: ShieldedTokenType) -> FacadeState {
    let zswap = wallet.zswap_secret_keys();
    let mut local = moonproof_ledger::zswap::local::State::<InMemoryDB>::new();
    local = local
        .insert_coin(
            &zswap,
            CoinInfo {
                nonce: Nonce(HashOutput([0x01; 32])),
                type_: token,
                value: 2_000,
            },
        )
        .unwrap();
    let unshielded = UnshieldedState::empty()
        .apply_update(&UnshieldedUpdate::success(
            vec![UtxoWithMeta::new(
                UnshieldedUtxo::new(
                    UtxoId::new([0x02; 32], 0),
                    5_000_000,
                    TokenType::new("native"),
                    wallet.owner_bytes(),
                ),
                UtxoMeta::new(0, false),
            )],
            vec![],
        ))
        .unwrap();
    FacadeState::new(
        ShieldedState::init(local, &zswap, NetworkId::Undeployed),
        unshielded,
        DustState::init_empty(
            INITIAL_PARAMETERS.dust,
            &wallet.dust_secret_key(),
            NetworkId::Undeployed,
        ),
        NetworkId::Undeployed,
    )
}

#[tokio::test]
async fn a_deposit_call_leaves_both_tokens_unpaid_and_the_wallet_pays_them() {
    // The fixture is compiled by compactc 0.36, which emits ZKIR v3 only.
    if !moonproof_ledger::HAS_ZKIR_V3 {
        return;
    }
    let mut rng = StdRng::seed_from_u64(0x7D);
    let wallet = Wallet::from_seed(&[0x5D; 32], NetworkId::Undeployed).unwrap();
    let zswap = wallet.zswap_secret_keys();
    let token = ShieldedTokenType(HashOutput([0xAB; 32]));
    let shielded = ShieldedState::init_empty(&zswap, NetworkId::Undeployed);

    let executable = executable().await;
    let init = executable
        .initialize(
            ConstructorContext {
                initial_private_state: Value::Null,
                initial_zswap_local_state: CompactZswapLocalState::empty(CoinPublicKey([0; 32])),
                coin_public_key: CoinPublicKey([0; 32]),
                signing_key: wallet.signing_key.clone(),
                time: None,
            },
            Value::Null,
        )
        .await
        .expect("token_deposit constructor runs");
    let (_, contract_address, contract_state) =
        build_contract_deploy(&mut rng, init.initial_contract_state).unwrap();
    let mut ledger_parameters = Vec::new();
    moonproof_ledger::serialize::tagged_serialize(&INITIAL_PARAMETERS, &mut ledger_parameters)
        .unwrap();
    let call = create_unproven_call_tx_from_initial_states(
        &mut rng,
        executable.as_ref(),
        InitialStates {
            contract_state,
            initial_private_state: Value::Null,
            zswap_chain_state_bytes: Vec::new(),
            ledger_parameters_bytes: ledger_parameters,
        },
        BuildCallOptions {
            contract_address,
            circuit_id: CircuitId::new("deposit"),
            args: deposit_args(token),
            initial_private_state: Some(Value::Null),
            network_id: "undeployed".to_owned(),
            ..BuildCallOptions::default()
        },
        coin_public_key(&shielded),
        encryption_public_key(&shielded),
        None,
    )
    .await
    .expect("the deposit call builds");
    let tx: Transaction<Signature, ProofPreimageMarker, PedersenRandomness, InMemoryDB> =
        moonproof_ledger::serialize::tagged_deserialize(
            &mut call.tx.unproven_tx.to_tagged_bytes().unwrap().as_slice(),
        )
        .unwrap();

    let unpaid: BTreeMap<_, _> = imbalances_of(&tx)
        .unwrap()
        .into_iter()
        .filter(|(_, v)| *v != 0)
        .collect();
    assert_eq!(
        unpaid,
        BTreeMap::from([
            (
                (LedgerTokenType::Shielded(token), 0),
                -i128::try_from(DEPOSIT_SHIELDED).unwrap()
            ),
            (
                (LedgerTokenType::Unshielded(NIGHT), 0),
                -i128::try_from(DEPOSIT_NIGHT).unwrap()
            ),
        ]),
        "the call pays neither token itself"
    );

    let dust_sk = wallet.dust_secret_key();
    let facade = facade_holding(&wallet, token);
    let (balanced, _) = balance_unproven_transaction(
        &mut rng,
        facade,
        tx,
        &TransferSigningKeys {
            shielded_secret_keys: &zswap,
            dust_secret_key: &dust_sk,
            night_signing_key: &wallet.signing_key,
            night_verifying_key: &wallet.verifying_key,
            sender_owner: wallet.owner_bytes(),
        },
        &TransferOptions {
            ttl: Timestamp::from_secs(3_600),
            current_time: Timestamp::from_secs(0),
            pay_fees: false,
        },
    )
    .expect("the wallet pays both tokens");
    let left: Vec<_> = imbalances_of(&balanced.transaction)
        .unwrap()
        .into_iter()
        .filter(|(_, v)| *v != 0)
        .collect();
    assert!(left.is_empty(), "imbalances left: {left:?}");
}

/// The dApp's wallet, reached in-process: `balanceTx` is the
/// connector's `balanceUnsealedTransaction` with fees paid.
struct ConnectedWalletProvider {
    wallet: Arc<ConnectedWallet>,
    coin_public_key: CoinPublicKey,
    encryption_public_key: EncPublicKey,
}

impl std::fmt::Debug for ConnectedWalletProvider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ConnectedWalletProvider")
    }
}

#[async_trait]
impl WalletProvider for ConnectedWalletProvider {
    async fn balance_tx(
        &self,
        tx: ProvenTx,
        _ttl_ms: Option<i64>,
    ) -> moonproof_contracts::error::Result<FinalizedTx> {
        let bytes = self
            .wallet
            .balance_unsealed(tx.into_inner(), true)
            .await
            .map_err(
                |e| moonproof_contracts::error::ContractRuntimeError::Provider {
                    provider: "ConnectedWallet::balance_unsealed",
                    message: format!("{e:#}"),
                },
            )?;
        let sealed: FinalizedTransaction =
            moonproof_ledger::serialize::tagged_deserialize(bytes.as_slice()).unwrap();
        Ok(FinalizedTx::new(sealed))
    }

    fn coin_public_key(&self) -> CoinPublicKey {
        self.coin_public_key
    }

    fn encryption_public_key(&self) -> EncPublicKey {
        self.encryption_public_key
    }
}

#[tokio::test]
#[ignore = "requires local midnight network + proof-server (see moonproof dev start)"]
#[serial_test::serial(harness)]
async fn the_wallet_supplies_both_tokens_a_deposit_call_takes() {
    if !moonproof_ledger::HAS_ZKIR_V3 {
        return;
    }
    let Some(endpoints) = require_local_dev().await else {
        return;
    };
    let genesis = genesis_session().await.expect("genesis session");
    let (token, held) = genesis_shielded_token(&genesis)
        .await
        .expect("a shielded token");
    assert!(
        held >= 2 * DEPOSIT_SHIELDED,
        "genesis holds too little of its shielded token"
    );
    let depositor = fresh_session(&genesis).unwrap();
    fund(
        &genesis,
        &[(
            &depositor,
            Grant {
                night: 50_000_000_000,
                shielded: Some((token, 2 * DEPOSIT_SHIELDED)),
                dust: true,
            },
        )],
    )
    .await
    .expect("fund the depositor");
    let wallet = ConnectedWallet::open(depositor, ProvingBackend::InProcess)
        .await
        .expect("open the depositor");
    let facade = wallet.facade().await;
    let token_hex = hex::encode(token.0 .0);
    let night_before = wallet.unshielded_balances().await.unwrap()[NIGHT_HEX];
    let token_before = wallet.shielded_balances().await[&token_hex];

    let indexer_http = endpoints.indexer_graphql_url();
    let zk_config = Arc::new(FileSystemZkConfigProvider::new(fixture_root()));
    let proof = Arc::new(
        InProcessProofProvider::new(EngineProvingProvider::new(Arc::new(
            ProverEngine::from_env().expect("ProverEngine"),
        )))
        .with_zk_config(zk_config.clone()),
    );
    let node = Arc::new(
        PolkadotNodeClient::connect(NodeClientConfig::new(
            Url::parse(&endpoints.node_ws_url()).unwrap(),
        ))
        .await
        .expect("connect to the node"),
    );
    let providers = Arc::new(
        ErasedProviders::builder()
            .private_state(Arc::new(InMemoryPrivateStateProvider::new()))
            .public_data(Arc::new(
                IndexerPublicDataProvider::new(&indexer_http).unwrap(),
            ))
            .zk_config(zk_config)
            .proof(proof)
            .wallet(Arc::new(ConnectedWalletProvider {
                wallet: wallet.clone(),
                coin_public_key: coin_public_key(&facade.shielded),
                encryption_public_key: encryption_public_key(&facade.shielded),
            }))
            .midnight(Arc::new(NodeClientMidnightProvider::new(node)))
            .build(),
    );

    let mut rng = StdRng::seed_from_u64(OsRng.next_u64());
    let deployed = Box::pin(deploy_contract(
        &mut rng,
        executable().await,
        providers,
        DeployOptions {
            constructor_args: Value::Null,
            initial_private_state: Value::Null,
            signing_key: None,
            additional_coin_enc_public_key_mappings: None,
            current_time: facade.chain_tip_ts(),
            network_id: "undeployed".to_owned(),
            persistent_state: None,
            fee_balancing: None,
            register_circuits: None,
        },
    ))
    .await
    .expect("deploy token_deposit, its fee paid by the wallet");
    assert_eq!(
        deployed.finalized_deploy_tx().status,
        TxStatus::SucceedEntirely
    );

    wallet.sync().await.unwrap();
    let call_options = CallOptions {
        current_time: wallet.facade().await.chain_tip_ts(),
        network_id: "undeployed".to_owned(),
        fee_balancing: None,
        initial_private_state: Some(Value::Null),
        ..CallOptions::default()
    };
    let calls = deployed.calls();
    let call = Box::pin(calls.call(
        &mut rng,
        &CircuitId::new("deposit"),
        deposit_args(token),
        call_options,
    ))
    .await
    .expect("deposit, its tokens supplied by the wallet");
    assert_eq!(
        call.finalized.status,
        TxStatus::SucceedEntirely,
        "{:?}",
        call.finalized
    );

    let deadline = tokio::time::Instant::now() + StdDuration::from_secs(180);
    loop {
        wallet.sync().await.unwrap();
        let token_now = wallet
            .shielded_balances()
            .await
            .get(&token_hex)
            .copied()
            .unwrap_or(0);
        let night_now = wallet.unshielded_balances().await.unwrap()[NIGHT_HEX];
        if token_now == token_before - DEPOSIT_SHIELDED && night_now == night_before - DEPOSIT_NIGHT
        {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "the wallet holds {token_now} of the token and {night_now} NIGHT"
        );
        tokio::time::sleep(SYNC_INTERVAL).await;
    }
}
