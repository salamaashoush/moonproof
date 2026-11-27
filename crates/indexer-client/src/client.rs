//! HTTP implementation of `PublicDataProvider` against a Midnight indexer.
//!
//! Defaults target the v4 GraphQL endpoint at `<base>/api/v4/graphql`.

use graphql_client::{GraphQLQuery, Response};
use moonproof_macros::async_trait;
use url::Url;

use crate::queries::{
    block::{self, BlockQuery},
    contract_action::{self, ContractActionQuery},
    dust::{
        self, DustCommitmentMerkleTreeUpdateQuery, DustGenerationMerkleTreeUpdateQuery,
        DustGenerationStatusQuery, DustGenerationsQuery,
    },
    epoch::{
        self, CommitteeQuery, CurrentEpochInfoQuery, EpochPerformanceQuery, EpochUtilizationQuery,
    },
    governance::{self, DParameterHistoryQuery, TermsAndConditionsHistoryQuery},
    registration::{
        self, RegisteredFirstValidEpochsQuery, RegisteredPresenceQuery, RegisteredSpoSeriesQuery,
        RegisteredTotalsSeriesQuery,
    },
    session::{self, ConnectMutation, DisconnectMutation},
    spo::{
        self, PoolMetadataListQuery, PoolMetadataQuery, SpoByPoolIdQuery,
        SpoCompositeByPoolIdQuery, SpoCountQuery, SpoIdentitiesQuery, SpoIdentityByPoolIdQuery,
        SpoListQuery, SpoPerformanceBySpoSkQuery, SpoPerformanceLatestQuery,
        StakePoolOperatorsQuery,
    },
    stake::{self, StakeDistributionQuery},
    transactions::{self, TransactionsQuery},
    zswap_merkle_tree_update::{self, ZswapMerkleTreeCollapsedUpdateQuery},
};
use crate::{
    Block, BlockOffset, BlockRef, BridgeClaimTransactionData, CommitteeMember, ConnectOptions,
    ContractAction, ContractActionKind, ContractActionOffset, ContractBalance, DParameterChange,
    DustGenerationStatus, DustGenerations, DustRegistration, EpochInfo, EpochPerf, FirstValidEpoch,
    IndexerError, MerkleTreeCollapsedUpdate, PoolMetadata, PresenceEvent, PublicDataProvider,
    RegisteredStat, RegisteredTotals, RegularTransactionData, Spo, SpoComposite, SpoIdentity,
    StakeShare, TermsAndConditionsChange, Transaction, TransactionKind, TransactionOffset,
    TransactionResult, TransactionResultStatus, TransactionSegment,
};

#[derive(Debug, Clone)]
pub struct HttpIndexerClient {
    http: reqwest::Client,
    endpoint: Url,
}

impl HttpIndexerClient {
    /// Build a client from an endpoint URL. A bare host
    /// (`http://localhost:8088`) gets the v4 GraphQL path; a Blockfrost
    /// `project_id` in the query authenticates every request.
    pub fn new(base_url: &str) -> Result<Self, IndexerError> {
        let endpoint = crate::IndexerEndpoint::parse(base_url)?;
        Ok(Self {
            http: endpoint.http_client()?,
            endpoint: endpoint.url,
        })
    }

    /// Build a client pointing at an exact GraphQL endpoint URL.
    pub fn with_endpoint(endpoint: Url) -> Self {
        #[cfg(not(target_arch = "wasm32"))]
        let http = reqwest::Client::builder()
            .tcp_nodelay(true)
            .pool_max_idle_per_host(8)
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        #[cfg(target_arch = "wasm32")]
        let http = reqwest::Client::new();
        Self { http, endpoint }
    }

    async fn execute<Q>(&self, variables: Q::Variables) -> Result<Q::ResponseData, IndexerError>
    where
        Q: GraphQLQuery,
    {
        let body = Q::build_query(variables);
        let response: Response<Q::ResponseData> = self
            .http
            .post(self.endpoint.clone())
            .json(&body)
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;

        if let Some(errors) = response.errors {
            if !errors.is_empty() {
                let joined = errors
                    .iter()
                    .map(|e| e.message.clone())
                    .collect::<Vec<_>>()
                    .join("; ");
                return Err(IndexerError::GraphQl(joined));
            }
        }

        response.data.ok_or(IndexerError::EmptyResponse)
    }
}

// --- Offset mappers --------------------------------------------------------

fn map_block_offset(offset: BlockOffset) -> block::block_query::BlockOffset {
    match offset {
        BlockOffset::Hash(h) => block::block_query::BlockOffset::Hash(h),
        BlockOffset::Height(n) => block::block_query::BlockOffset::Height(n),
    }
}

fn map_contract_action_block_offset(
    offset: BlockOffset,
) -> contract_action::contract_action_query::BlockOffset {
    match offset {
        BlockOffset::Hash(h) => contract_action::contract_action_query::BlockOffset::Hash(h),
        BlockOffset::Height(n) => contract_action::contract_action_query::BlockOffset::Height(n),
    }
}

fn map_contract_action_transaction_offset(
    offset: TransactionOffset,
) -> contract_action::contract_action_query::TransactionOffset {
    match offset {
        TransactionOffset::Hash(h) => {
            contract_action::contract_action_query::TransactionOffset::Hash(h)
        }
        TransactionOffset::Identifier(i) => {
            contract_action::contract_action_query::TransactionOffset::Identifier(i)
        }
    }
}

fn map_contract_action_offset(
    offset: ContractActionOffset,
) -> contract_action::contract_action_query::ContractActionOffset {
    match offset {
        ContractActionOffset::Block(b) => {
            contract_action::contract_action_query::ContractActionOffset::BlockOffset(
                map_contract_action_block_offset(b),
            )
        }
        ContractActionOffset::Transaction(t) => {
            contract_action::contract_action_query::ContractActionOffset::TransactionOffset(
                map_contract_action_transaction_offset(t),
            )
        }
    }
}

fn map_transactions_offset(
    offset: TransactionOffset,
) -> transactions::transactions_query::TransactionOffset {
    match offset {
        TransactionOffset::Hash(h) => transactions::transactions_query::TransactionOffset::Hash(h),
        TransactionOffset::Identifier(i) => {
            transactions::transactions_query::TransactionOffset::Identifier(i)
        }
    }
}

fn map_transactions(
    data: transactions::transactions_query::ResponseData,
) -> Result<Vec<Transaction>, IndexerError> {
    use transactions::transactions_query::TransactionsQueryTransactionsOn as Inline;

    data
        .transactions
        .into_iter()
        .map(|t| {
            let (kind, regular, bridge_claim) = match t.on {
                Inline::RegularTransaction(r) => (
                    TransactionKind::Regular,
                    Some(RegularTransactionData {
                        fee: r.fee,
                        zswap_merkle_tree_root: r.zswap_merkle_tree_root,
                        zswap_start_index: r.zswap_start_index,
                        zswap_end_index: r.zswap_end_index,
                        identifiers: r.identifiers,
                        transaction_result: map_transaction_result(r.transaction_result)?,
                    }),
                    None,
                ),
                Inline::BridgeClaimTransaction(b) => (
                    TransactionKind::BridgeClaim,
                    None,
                    Some(BridgeClaimTransactionData {
                        recipient: b.recipient,
                        amount: b.amount,
                    }),
                ),
                Inline::SystemTransaction => (TransactionKind::System, None, None),
            };
            let dust_ledger_events = t
                .dust_ledger_events
                .into_iter()
                .map(|e| {
                    use transactions::transactions_query::TransactionsQueryTransactionsDustLedgerEventsOn as DustOn;
                    // The graphql_client codegen surfaces the `__typename`
                    // discriminator as the `on` enum variant, since the
                    // GraphQL `DustLedgerEvent` is an interface. We map
                    // it back to a stable string for downstream
                    // diagnostics; the deserialized `Event<D>` carries
                    // the same info more authoritatively.
                    let kind = match e.on {
                        DustOn::DustInitialUtxo => "DustInitialUtxo",
                        DustOn::DustSpendProcessed => "DustSpendProcessed",
                        DustOn::DustGenerationDtimeUpdate => {
                            "DustGenerationDtimeUpdate"
                        }
                        DustOn::ParamChange => "ParamChange",
                    };
                    crate::types::DustLedgerEventRaw {
                        kind: kind.to_owned(),
                        id: e.id,
                        raw: e.raw,
                        max_id: e.max_id,
                    }
                })
                .collect();
            Ok(Transaction {
                kind,
                id: t.id,
                hash: t.hash,
                protocol_version: t.protocol_version,
                raw: t.raw,
                block: BlockRef {
                    hash: t.block.hash,
                    height: t.block.height,
                },
                regular,
                bridge_claim,
                dust_ledger_events,
            })
        })
        .collect()
}

fn map_transaction_result(
    result: transactions::transactions_query::TransactionsQueryTransactionsOnRegularTransactionTransactionResult,
) -> Result<TransactionResult, IndexerError> {
    use transactions::transactions_query::TransactionResultStatus as Status;

    let status = match result.status {
        Status::SUCCESS => TransactionResultStatus::Success,
        Status::PARTIAL_SUCCESS => TransactionResultStatus::PartialSuccess,
        Status::FAILURE => TransactionResultStatus::Failure,
        Status::Other(other) => {
            return Err(IndexerError::InvalidResponse(format!(
                "unknown transaction result status `{other}`"
            )))
        }
    };
    let segments = result
        .segments
        .unwrap_or_default()
        .into_iter()
        .map(|segment| {
            let id = u16::try_from(segment.id).map_err(|_| {
                IndexerError::InvalidResponse(format!(
                    "segment id {} is not a ledger segment id",
                    segment.id
                ))
            })?;
            Ok(TransactionSegment {
                id,
                success: segment.success,
            })
        })
        .collect::<Result<_, IndexerError>>()?;
    Ok(TransactionResult { status, segments })
}

// --- PublicDataProvider impl ----------------------------------------------

#[async_trait]
impl PublicDataProvider for HttpIndexerClient {
    async fn block(&self, offset: Option<BlockOffset>) -> Result<Option<Block>, IndexerError> {
        let variables = block::block_query::Variables {
            offset: offset.map(map_block_offset),
        };

        let data = self.execute::<BlockQuery>(variables).await?;
        Ok(data.block.map(|b| Block {
            hash: b.hash,
            height: b.height,
            protocol_version: b.protocol_version,
            timestamp: b.timestamp,
            author: b.author,
            ledger_parameters: b.ledger_parameters,
            dust_commitment_merkle_tree_root: b.dust_commitment_merkle_tree_root,
            dust_generation_merkle_tree_root: b.dust_generation_merkle_tree_root,
            parent: b.parent.map(|p| BlockRef {
                hash: p.hash,
                height: p.height,
            }),
        }))
    }

    async fn contract_action(
        &self,
        address: &str,
        offset: Option<ContractActionOffset>,
    ) -> Result<Option<ContractAction>, IndexerError> {
        use contract_action::contract_action_query::ContractActionQueryContractActionOn as Inline;

        let variables = contract_action::contract_action_query::Variables {
            address: address.to_owned(),
            offset: offset.map(map_contract_action_offset),
        };

        let data = self.execute::<ContractActionQuery>(variables).await?;
        let Some(a) = data.contract_action else {
            return Ok(None);
        };

        let (kind, entry_point) = match a.on {
            Inline::ContractCall(c) => (ContractActionKind::Call, Some(c.entry_point)),
            Inline::ContractDeploy => (ContractActionKind::Deploy, None),
            Inline::ContractUpdate => (ContractActionKind::Update, None),
        };

        Ok(Some(ContractAction {
            kind,
            address: a.address,
            state: a.state,
            zswap_state: a.zswap_state,
            transaction_hash: a.transaction.hash,
            unshielded_balances: a
                .unshielded_balances
                .into_iter()
                .map(|b| ContractBalance {
                    token_type: b.token_type,
                    amount: b.amount,
                })
                .collect(),
            entry_point,
        }))
    }

    async fn transactions(
        &self,
        offset: TransactionOffset,
    ) -> Result<Vec<Transaction>, IndexerError> {
        let variables = transactions::transactions_query::Variables {
            offset: map_transactions_offset(offset),
        };

        map_transactions(self.execute::<TransactionsQuery>(variables).await?)
    }

    async fn zswap_merkle_tree_collapsed_update(
        &self,
        start_index: i64,
        end_index: i64,
    ) -> Result<MerkleTreeCollapsedUpdate, IndexerError> {
        let variables =
            zswap_merkle_tree_update::zswap_merkle_tree_collapsed_update_query::Variables {
                start_index,
                end_index,
            };

        let data = self
            .execute::<ZswapMerkleTreeCollapsedUpdateQuery>(variables)
            .await?;
        let u = data.zswap_merkle_tree_collapsed_update;
        Ok(MerkleTreeCollapsedUpdate {
            start_index: u.start_index,
            end_index: u.end_index,
            update: u.update,
            protocol_version: u.protocol_version,
        })
    }

    // --- Dust ---------------------------------------------------------

    async fn dust_generation_status(
        &self,
        cardano_reward_addresses: Vec<String>,
    ) -> Result<Vec<DustGenerationStatus>, IndexerError> {
        let variables = dust::dust_generation_status_query::Variables {
            cardano_reward_addresses,
        };
        let data = self.execute::<DustGenerationStatusQuery>(variables).await?;
        Ok(data
            .dust_generation_status
            .into_iter()
            .map(|s| DustGenerationStatus {
                cardano_reward_address: s.cardano_reward_address,
                dust_address: s.dust_address,
                registered: s.registered,
                night_balance: s.night_balance,
                generation_rate: s.generation_rate,
                max_capacity: s.max_capacity,
                current_capacity: s.current_capacity,
                utxo_tx_hash: s.utxo_tx_hash,
                utxo_output_index: s.utxo_output_index,
            })
            .collect())
    }

    async fn dust_generations(
        &self,
        cardano_reward_addresses: Vec<String>,
    ) -> Result<Vec<DustGenerations>, IndexerError> {
        let variables = dust::dust_generations_query::Variables {
            cardano_reward_addresses,
        };
        let data = self.execute::<DustGenerationsQuery>(variables).await?;
        Ok(data
            .dust_generations
            .into_iter()
            .map(|g| DustGenerations {
                cardano_reward_address: g.cardano_reward_address,
                registrations: g
                    .registrations
                    .into_iter()
                    .map(|r| DustRegistration {
                        dust_address: r.dust_address,
                        valid: r.valid,
                        night_balance: r.night_balance,
                        generation_rate: r.generation_rate,
                        max_capacity: r.max_capacity,
                        current_capacity: r.current_capacity,
                        utxo_tx_hash: r.utxo_tx_hash,
                        utxo_output_index: r.utxo_output_index,
                    })
                    .collect(),
            })
            .collect())
    }

    async fn dust_commitment_merkle_tree_update(
        &self,
        start_index: i64,
        end_index: i64,
    ) -> Result<MerkleTreeCollapsedUpdate, IndexerError> {
        let variables = dust::dust_commitment_merkle_tree_update_query::Variables {
            start_index,
            end_index,
        };
        let data = self
            .execute::<DustCommitmentMerkleTreeUpdateQuery>(variables)
            .await?;
        let u = data.dust_commitment_merkle_tree_update;
        Ok(MerkleTreeCollapsedUpdate {
            start_index: u.start_index,
            end_index: u.end_index,
            update: u.update,
            protocol_version: u.protocol_version,
        })
    }

    async fn dust_generation_merkle_tree_update(
        &self,
        start_index: i64,
        end_index: i64,
    ) -> Result<MerkleTreeCollapsedUpdate, IndexerError> {
        let variables = dust::dust_generation_merkle_tree_update_query::Variables {
            start_index,
            end_index,
        };
        let data = self
            .execute::<DustGenerationMerkleTreeUpdateQuery>(variables)
            .await?;
        let u = data.dust_generation_merkle_tree_update;
        Ok(MerkleTreeCollapsedUpdate {
            start_index: u.start_index,
            end_index: u.end_index,
            update: u.update,
            protocol_version: u.protocol_version,
        })
    }

    // --- Governance history -------------------------------------------

    async fn d_parameter_history(&self) -> Result<Vec<DParameterChange>, IndexerError> {
        let data = self
            .execute::<DParameterHistoryQuery>(governance::d_parameter_history_query::Variables {})
            .await?;
        Ok(data
            .d_parameter_history
            .into_iter()
            .map(|c| DParameterChange {
                block_height: c.block_height,
                block_hash: c.block_hash,
                timestamp: c.timestamp,
                num_permissioned_candidates: c.num_permissioned_candidates,
                num_registered_candidates: c.num_registered_candidates,
            })
            .collect())
    }

    async fn terms_and_conditions_history(
        &self,
    ) -> Result<Vec<TermsAndConditionsChange>, IndexerError> {
        let data = self
            .execute::<TermsAndConditionsHistoryQuery>(
                governance::terms_and_conditions_history_query::Variables {},
            )
            .await?;
        Ok(data
            .terms_and_conditions_history
            .into_iter()
            .map(|c| TermsAndConditionsChange {
                block_height: c.block_height,
                block_hash: c.block_hash,
                timestamp: c.timestamp,
                hash: c.hash,
                url: c.url,
            })
            .collect())
    }

    // --- SPO identity / metadata -------------------------------------

    async fn spo_identities(
        &self,
        limit: Option<i64>,
        offset: Option<i64>,
    ) -> Result<Vec<SpoIdentity>, IndexerError> {
        let variables = spo::spo_identities_query::Variables { limit, offset };
        let data = self.execute::<SpoIdentitiesQuery>(variables).await?;
        Ok(data
            .spo_identities
            .into_iter()
            .map(|i| SpoIdentity {
                pool_id_hex: i.pool_id_hex,
                mainchain_pubkey_hex: i.mainchain_pubkey_hex,
                sidechain_pubkey_hex: i.sidechain_pubkey_hex,
                aura_pubkey_hex: i.aura_pubkey_hex,
                validator_class: i.validator_class,
            })
            .collect())
    }

    async fn spo_identity_by_pool_id(
        &self,
        pool_id_hex: &str,
    ) -> Result<Option<SpoIdentity>, IndexerError> {
        let variables = spo::spo_identity_by_pool_id_query::Variables {
            pool_id_hex: pool_id_hex.to_owned(),
        };
        let data = self.execute::<SpoIdentityByPoolIdQuery>(variables).await?;
        Ok(data.spo_identity_by_pool_id.map(|i| SpoIdentity {
            pool_id_hex: i.pool_id_hex,
            mainchain_pubkey_hex: i.mainchain_pubkey_hex,
            sidechain_pubkey_hex: i.sidechain_pubkey_hex,
            aura_pubkey_hex: i.aura_pubkey_hex,
            validator_class: i.validator_class,
        }))
    }

    async fn spo_count(&self) -> Result<Option<i64>, IndexerError> {
        let data = self
            .execute::<SpoCountQuery>(spo::spo_count_query::Variables {})
            .await?;
        Ok(data.spo_count)
    }

    async fn pool_metadata(&self, pool_id_hex: &str) -> Result<Option<PoolMetadata>, IndexerError> {
        let variables = spo::pool_metadata_query::Variables {
            pool_id_hex: pool_id_hex.to_owned(),
        };
        let data = self.execute::<PoolMetadataQuery>(variables).await?;
        Ok(data.pool_metadata.map(|m| PoolMetadata {
            pool_id_hex: m.pool_id_hex,
            hex_id: m.hex_id,
            name: m.name,
            ticker: m.ticker,
            homepage_url: m.homepage_url,
            logo_url: m.logo_url,
        }))
    }

    async fn pool_metadata_list(
        &self,
        limit: Option<i64>,
        offset: Option<i64>,
        with_name_only: Option<bool>,
    ) -> Result<Vec<PoolMetadata>, IndexerError> {
        let variables = spo::pool_metadata_list_query::Variables {
            limit,
            offset,
            with_name_only,
        };
        let data = self.execute::<PoolMetadataListQuery>(variables).await?;
        Ok(data
            .pool_metadata_list
            .into_iter()
            .map(|m| PoolMetadata {
                pool_id_hex: m.pool_id_hex,
                hex_id: m.hex_id,
                name: m.name,
                ticker: m.ticker,
                homepage_url: m.homepage_url,
                logo_url: m.logo_url,
            })
            .collect())
    }

    async fn spo_by_pool_id(&self, pool_id_hex: &str) -> Result<Option<Spo>, IndexerError> {
        let variables = spo::spo_by_pool_id_query::Variables {
            pool_id_hex: pool_id_hex.to_owned(),
        };
        let data = self.execute::<SpoByPoolIdQuery>(variables).await?;
        Ok(data.spo_by_pool_id.map(|s| Spo {
            pool_id_hex: s.pool_id_hex,
            validator_class: s.validator_class,
            sidechain_pubkey_hex: s.sidechain_pubkey_hex,
            aura_pubkey_hex: s.aura_pubkey_hex,
            name: s.name,
            ticker: s.ticker,
            homepage_url: s.homepage_url,
            logo_url: s.logo_url,
        }))
    }

    async fn spo_list(
        &self,
        limit: Option<i64>,
        offset: Option<i64>,
        search: Option<String>,
    ) -> Result<Vec<Spo>, IndexerError> {
        let variables = spo::spo_list_query::Variables {
            limit,
            offset,
            search,
        };
        let data = self.execute::<SpoListQuery>(variables).await?;
        Ok(data
            .spo_list
            .into_iter()
            .map(|s| Spo {
                pool_id_hex: s.pool_id_hex,
                validator_class: s.validator_class,
                sidechain_pubkey_hex: s.sidechain_pubkey_hex,
                aura_pubkey_hex: s.aura_pubkey_hex,
                name: s.name,
                ticker: s.ticker,
                homepage_url: s.homepage_url,
                logo_url: s.logo_url,
            })
            .collect())
    }

    async fn spo_composite_by_pool_id(
        &self,
        pool_id_hex: &str,
    ) -> Result<Option<SpoComposite>, IndexerError> {
        let variables = spo::spo_composite_by_pool_id_query::Variables {
            pool_id_hex: pool_id_hex.to_owned(),
        };
        let data = self.execute::<SpoCompositeByPoolIdQuery>(variables).await?;
        Ok(data.spo_composite_by_pool_id.map(|c| SpoComposite {
            identity: c.identity.map(|i| SpoIdentity {
                pool_id_hex: i.pool_id_hex,
                mainchain_pubkey_hex: i.mainchain_pubkey_hex,
                sidechain_pubkey_hex: i.sidechain_pubkey_hex,
                aura_pubkey_hex: i.aura_pubkey_hex,
                validator_class: i.validator_class,
            }),
            metadata: c.metadata.map(|m| PoolMetadata {
                pool_id_hex: m.pool_id_hex,
                hex_id: m.hex_id,
                name: m.name,
                ticker: m.ticker,
                homepage_url: m.homepage_url,
                logo_url: m.logo_url,
            }),
            performance: c
                .performance
                .into_iter()
                .map(|p| EpochPerf {
                    epoch_no: p.epoch_no,
                    spo_sk_hex: p.spo_sk_hex,
                    produced: p.produced,
                    expected: p.expected,
                    identity_label: p.identity_label,
                    stake_snapshot: p.stake_snapshot,
                    pool_id_hex: p.pool_id_hex,
                    validator_class: p.validator_class,
                })
                .collect(),
        }))
    }

    async fn stake_pool_operators(&self, limit: Option<i64>) -> Result<Vec<String>, IndexerError> {
        let variables = spo::stake_pool_operators_query::Variables { limit };
        let data = self.execute::<StakePoolOperatorsQuery>(variables).await?;
        Ok(data.stake_pool_operators)
    }

    // --- Performance --------------------------------------------------

    async fn spo_performance_latest(
        &self,
        limit: Option<i64>,
        offset: Option<i64>,
    ) -> Result<Vec<EpochPerf>, IndexerError> {
        let variables = spo::spo_performance_latest_query::Variables { limit, offset };
        let data = self.execute::<SpoPerformanceLatestQuery>(variables).await?;
        Ok(data
            .spo_performance_latest
            .into_iter()
            .map(|p| EpochPerf {
                epoch_no: p.epoch_no,
                spo_sk_hex: p.spo_sk_hex,
                produced: p.produced,
                expected: p.expected,
                identity_label: p.identity_label,
                stake_snapshot: p.stake_snapshot,
                pool_id_hex: p.pool_id_hex,
                validator_class: p.validator_class,
            })
            .collect())
    }

    async fn spo_performance_by_spo_sk(
        &self,
        spo_sk_hex: &str,
        limit: Option<i64>,
        offset: Option<i64>,
    ) -> Result<Vec<EpochPerf>, IndexerError> {
        let variables = spo::spo_performance_by_spo_sk_query::Variables {
            spo_sk_hex: spo_sk_hex.to_owned(),
            limit,
            offset,
        };
        let data = self
            .execute::<SpoPerformanceBySpoSkQuery>(variables)
            .await?;
        Ok(data
            .spo_performance_by_spo_sk
            .into_iter()
            .map(|p| EpochPerf {
                epoch_no: p.epoch_no,
                spo_sk_hex: p.spo_sk_hex,
                produced: p.produced,
                expected: p.expected,
                identity_label: p.identity_label,
                stake_snapshot: p.stake_snapshot,
                pool_id_hex: p.pool_id_hex,
                validator_class: p.validator_class,
            })
            .collect())
    }

    async fn epoch_performance(
        &self,
        epoch: i64,
        limit: Option<i64>,
        offset: Option<i64>,
    ) -> Result<Vec<EpochPerf>, IndexerError> {
        let variables = epoch::epoch_performance_query::Variables {
            epoch,
            limit,
            offset,
        };
        let data = self.execute::<EpochPerformanceQuery>(variables).await?;
        Ok(data
            .epoch_performance
            .into_iter()
            .map(|p| EpochPerf {
                epoch_no: p.epoch_no,
                spo_sk_hex: p.spo_sk_hex,
                produced: p.produced,
                expected: p.expected,
                identity_label: p.identity_label,
                stake_snapshot: p.stake_snapshot,
                pool_id_hex: p.pool_id_hex,
                validator_class: p.validator_class,
            })
            .collect())
    }

    // --- Epoch --------------------------------------------------------

    async fn current_epoch_info(&self) -> Result<Option<EpochInfo>, IndexerError> {
        let data = self
            .execute::<CurrentEpochInfoQuery>(epoch::current_epoch_info_query::Variables {})
            .await?;
        Ok(data.current_epoch_info.map(|e| EpochInfo {
            epoch_no: e.epoch_no,
            duration_seconds: e.duration_seconds,
            elapsed_seconds: e.elapsed_seconds,
        }))
    }

    async fn epoch_utilization(&self, epoch: i64) -> Result<Option<f64>, IndexerError> {
        let variables = epoch::epoch_utilization_query::Variables { epoch };
        let data = self.execute::<EpochUtilizationQuery>(variables).await?;
        Ok(data.epoch_utilization)
    }

    async fn committee(&self, epoch: i64) -> Result<Vec<CommitteeMember>, IndexerError> {
        let variables = epoch::committee_query::Variables { epoch };
        let data = self.execute::<CommitteeQuery>(variables).await?;
        Ok(data
            .committee
            .into_iter()
            .map(|m| CommitteeMember {
                epoch_no: m.epoch_no,
                position: m.position,
                sidechain_pubkey_hex: m.sidechain_pubkey_hex,
                expected_slots: m.expected_slots,
                aura_pubkey_hex: m.aura_pubkey_hex,
                pool_id_hex: m.pool_id_hex,
                spo_sk_hex: m.spo_sk_hex,
            })
            .collect())
    }

    // --- Registration stats ------------------------------------------

    async fn registered_totals_series(
        &self,
        from_epoch: i64,
        to_epoch: i64,
    ) -> Result<Vec<RegisteredTotals>, IndexerError> {
        let variables = registration::registered_totals_series_query::Variables {
            from_epoch,
            to_epoch,
        };
        let data = self
            .execute::<RegisteredTotalsSeriesQuery>(variables)
            .await?;
        Ok(data
            .registered_totals_series
            .into_iter()
            .map(|t| RegisteredTotals {
                epoch_no: t.epoch_no,
                total_registered: t.total_registered,
                newly_registered: t.newly_registered,
            })
            .collect())
    }

    async fn registered_spo_series(
        &self,
        from_epoch: i64,
        to_epoch: i64,
    ) -> Result<Vec<RegisteredStat>, IndexerError> {
        let variables = registration::registered_spo_series_query::Variables {
            from_epoch,
            to_epoch,
        };
        let data = self.execute::<RegisteredSpoSeriesQuery>(variables).await?;
        Ok(data
            .registered_spo_series
            .into_iter()
            .map(|s| RegisteredStat {
                epoch_no: s.epoch_no,
                federated_valid_count: s.federated_valid_count,
                federated_invalid_count: s.federated_invalid_count,
                registered_valid_count: s.registered_valid_count,
                registered_invalid_count: s.registered_invalid_count,
                dparam: s.dparam,
            })
            .collect())
    }

    async fn registered_presence(
        &self,
        from_epoch: i64,
        to_epoch: i64,
    ) -> Result<Vec<PresenceEvent>, IndexerError> {
        let variables = registration::registered_presence_query::Variables {
            from_epoch,
            to_epoch,
        };
        let data = self.execute::<RegisteredPresenceQuery>(variables).await?;
        Ok(data
            .registered_presence
            .into_iter()
            .map(|p| PresenceEvent {
                epoch_no: p.epoch_no,
                id_key: p.id_key,
                source: p.source,
                status: p.status,
            })
            .collect())
    }

    async fn registered_first_valid_epochs(
        &self,
        upto_epoch: Option<i64>,
    ) -> Result<Vec<FirstValidEpoch>, IndexerError> {
        let variables = registration::registered_first_valid_epochs_query::Variables { upto_epoch };
        let data = self
            .execute::<RegisteredFirstValidEpochsQuery>(variables)
            .await?;
        Ok(data
            .registered_first_valid_epochs
            .into_iter()
            .map(|e| FirstValidEpoch {
                id_key: e.id_key,
                first_valid_epoch: e.first_valid_epoch,
            })
            .collect())
    }

    // --- Stake distribution ------------------------------------------

    async fn stake_distribution(
        &self,
        limit: Option<i64>,
        offset: Option<i64>,
        search: Option<String>,
        order_by_stake_desc: Option<bool>,
    ) -> Result<Vec<StakeShare>, IndexerError> {
        let variables = stake::stake_distribution_query::Variables {
            limit,
            offset,
            search,
            order_by_stake_desc,
        };
        let data = self.execute::<StakeDistributionQuery>(variables).await?;
        Ok(data
            .stake_distribution
            .into_iter()
            .map(|s| StakeShare {
                pool_id_hex: s.pool_id_hex,
                name: s.name,
                ticker: s.ticker,
                homepage_url: s.homepage_url,
                logo_url: s.logo_url,
                live_stake: s.live_stake,
                active_stake: s.active_stake,
                live_delegators: s.live_delegators,
                live_saturation: s.live_saturation,
                declared_pledge: s.declared_pledge,
                live_pledge: s.live_pledge,
                stake_share: s.stake_share,
            })
            .collect())
    }

    // --- Wallet session mutations ------------------------------------

    async fn connect(
        &self,
        viewing_key: &str,
        options: Option<ConnectOptions>,
    ) -> Result<String, IndexerError> {
        // `options` is accepted for API stability but not sent on the
        // wire: older indexers (local-dev) lack the `ConnectOptions`
        // type/arg and reject any query referencing it, while newer
        // indexers treat it as optional. Omitting it keeps one query
        // valid across every version. It was never populated in
        // practice — shielded resume is driven by the subscription's
        // `index` arg (see `subscribe_shielded_transactions`).
        let _ = options;
        let variables = session::connect_mutation::Variables {
            viewing_key: viewing_key.to_owned(),
        };
        let data = self.execute::<ConnectMutation>(variables).await?;
        Ok(data.connect)
    }

    async fn disconnect(&self, session_id: &str) -> Result<(), IndexerError> {
        let variables = session::disconnect_mutation::Variables {
            session_id: session_id.to_owned(),
        };
        let _ = self.execute::<DisconnectMutation>(variables).await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn regular_transaction(transaction_result: &serde_json::Value) -> serde_json::Value {
        serde_json::json!({
            "transactions": [{
                "__typename": "RegularTransaction",
                "id": 7,
                "hash": "aa",
                "protocolVersion": 9000,
                "raw": "00",
                "block": { "hash": "bb", "height": 3 },
                "dustLedgerEvents": [],
                "fee": "100",
                "zswapMerkleTreeRoot": "cc",
                "zswapStartIndex": 0,
                "zswapEndIndex": 1,
                "identifiers": ["00dd"],
                "transactionResult": transaction_result,
            }]
        })
    }

    fn mapped(transaction_result: &serde_json::Value) -> Result<Vec<Transaction>, IndexerError> {
        let data: transactions::transactions_query::ResponseData =
            serde_json::from_value(regular_transaction(transaction_result))
                .expect("response matches the query's schema-derived shape");
        map_transactions(data)
    }

    #[test]
    fn a_partial_success_carries_each_segment_it_reported() {
        let txs = mapped(&serde_json::json!({
            "status": "PARTIAL_SUCCESS",
            "segments": [
                { "id": 0, "success": true },
                { "id": 1, "success": true },
                { "id": 2, "success": false },
            ],
        }))
        .unwrap();
        let regular = txs[0].regular.as_ref().expect("regular transaction data");
        assert_eq!(
            regular.transaction_result,
            TransactionResult {
                status: TransactionResultStatus::PartialSuccess,
                segments: vec![
                    TransactionSegment {
                        id: 0,
                        success: true
                    },
                    TransactionSegment {
                        id: 1,
                        success: true
                    },
                    TransactionSegment {
                        id: 2,
                        success: false
                    },
                ],
            }
        );
    }

    #[test]
    fn a_success_without_segments_carries_none() {
        let txs = mapped(&serde_json::json!({ "status": "SUCCESS", "segments": null })).unwrap();
        let result = &txs[0].regular.as_ref().unwrap().transaction_result;
        assert_eq!(result.status, TransactionResultStatus::Success);
        assert_eq!(result.segments, Vec::new());
    }

    #[test]
    fn a_status_the_schema_does_not_name_is_refused() {
        let err = mapped(&serde_json::json!({ "status": "SOMETHING_NEW" })).unwrap_err();
        assert!(matches!(err, IndexerError::InvalidResponse(_)), "{err}");
    }

    #[test]
    fn a_segment_id_beyond_the_ledger_range_is_refused() {
        let err = mapped(&serde_json::json!({
            "status": "PARTIAL_SUCCESS",
            "segments": [{ "id": 70000, "success": false }],
        }))
        .unwrap_err();
        assert!(matches!(err, IndexerError::InvalidResponse(_)), "{err}");
    }
}
