//! The block and contract-event surface of [`IndexerPublicDataProvider`]
//! against a live indexer.

use futures::StreamExt;
use moonproof_contracts::providers::{
    ContractEventFilter, ContractEventsPage, IndexerPublicDataProvider, PublicDataProvider,
};
use moonproof_test_fixtures::require_local_dev;

#[tokio::test]
#[ignore = "requires local midnight network (see moonproof dev start)"]
async fn block_info_and_contract_events_against_a_live_indexer() {
    let Some(endpoints) = require_local_dev().await else {
        return;
    };
    let provider = IndexerPublicDataProvider::new(&endpoints.indexer_url).unwrap();

    let latest = provider
        .query_block(None)
        .await
        .unwrap()
        .expect("a latest block");
    assert!(
        latest.protocol_version >= 2_001_100,
        "ledger 9 chain: {latest:?}"
    );
    assert_eq!(
        provider.query_latest_protocol_version().await.unwrap(),
        latest.protocol_version
    );
    let genesis = provider
        .query_block(Some(
            moonproof_contracts::types::ContractStateQueryAt::BlockHeight(0),
        ))
        .await
        .unwrap()
        .expect("genesis");
    assert_eq!(genesis.height, 0);

    let filter = ContractEventFilter {
        contract_address: "00".repeat(32),
        to_block: Some(latest.height),
        ..ContractEventFilter::default()
    };
    let events = provider
        .query_contract_events(&filter, ContractEventsPage::default())
        .await
        .unwrap();
    assert!(events.is_empty(), "no contract lives at the zero address");

    // `toBlock` at a reached height completes the subscription.
    let stream = provider
        .contract_events_stream(&filter, None)
        .await
        .unwrap();
    let drained: Vec<_> =
        tokio::time::timeout(std::time::Duration::from_secs(30), stream.collect())
            .await
            .expect("a subscription bounded by toBlock completes");
    assert!(drained.iter().all(Result::is_ok));
}
