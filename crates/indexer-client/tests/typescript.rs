//! The TypeScript declarations `@moonproof/node` ships for the indexer
//! types, generated from them so the two cannot drift. A change to a type
//! fails this test until the file is regenerated:
//!
//!     MOONPROOF_UPDATE_TS=1 cargo test -p moonproof-indexer-client --test typescript

use std::path::PathBuf;

use moonproof_indexer_client::*;
use ts_rs::{Config, TS};

fn decl<T: TS>(cfg: &Config) -> String {
    format!("export {}", T::decl(cfg))
}

fn rendered() -> String {
    // Every 64-bit field here is an id, a height, an index, a count or a
    // timestamp, all below 2^53, which the addon shows as a number.
    let cfg = Config::new().with_large_int("number");
    let decls = [
        decl::<BlockOffset>(&cfg),
        decl::<BlockRef>(&cfg),
        decl::<Block>(&cfg),
        decl::<ContractActionKind>(&cfg),
        decl::<ContractBalance>(&cfg),
        decl::<ContractAction>(&cfg),
        decl::<ContractActionOffset>(&cfg),
        decl::<TransactionOffset>(&cfg),
        decl::<TransactionKind>(&cfg),
        decl::<RegularTransactionData>(&cfg),
        decl::<TransactionResult>(&cfg),
        decl::<TransactionResultStatus>(&cfg),
        decl::<TransactionSegment>(&cfg),
        decl::<BridgeClaimTransactionData>(&cfg),
        decl::<DustLedgerEventRaw>(&cfg),
        decl::<Transaction>(&cfg),
        decl::<UnshieldedUtxoRaw>(&cfg),
        decl::<UnshieldedTxRaw>(&cfg),
        decl::<ShieldedTxRaw>(&cfg),
        decl::<ZswapLedgerEventRaw>(&cfg),
        decl::<MerkleTreeCollapsedUpdate>(&cfg),
        decl::<DustGenerationStatus>(&cfg),
        decl::<DustGenerations>(&cfg),
        decl::<DustRegistration>(&cfg),
        decl::<BlockTickRaw>(&cfg),
        decl::<BlockTickTransactionRef>(&cfg),
        decl::<ContractActionTickRaw>(&cfg),
        decl::<DustGenerationsTickRaw>(&cfg),
        decl::<DustGenerationDtimeUpdateRaw>(&cfg),
        decl::<DustGenerationsItemRaw>(&cfg),
        decl::<DustGenerationsProgressRaw>(&cfg),
        decl::<DustNullifierMatchRaw>(&cfg),
        decl::<ShieldedNullifierMatchRaw>(&cfg),
        decl::<DParameterChange>(&cfg),
        decl::<TermsAndConditionsChange>(&cfg),
        decl::<SpoIdentity>(&cfg),
        decl::<PoolMetadata>(&cfg),
        decl::<Spo>(&cfg),
        decl::<SpoComposite>(&cfg),
        decl::<EpochInfo>(&cfg),
        decl::<EpochPerf>(&cfg),
        decl::<CommitteeMember>(&cfg),
        decl::<RegisteredTotals>(&cfg),
        decl::<RegisteredStat>(&cfg),
        decl::<PresenceEvent>(&cfg),
        decl::<FirstValidEpoch>(&cfg),
        decl::<StakeShare>(&cfg),
        decl::<ConnectOptions>(&cfg),
    ];
    format!(
        "// Generated from crates/indexer-client/src/types.rs by\n\
         // `MOONPROOF_UPDATE_TS=1 cargo test -p moonproof-indexer-client --test typescript`.\n\n{}\n",
        decls.join("\n\n")
    )
}

#[test]
fn the_node_declarations_match_the_indexer_types() {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../packages/node/indexer.d.ts");
    let expected = rendered();
    if std::env::var_os("MOONPROOF_UPDATE_TS").is_some() {
        std::fs::write(&path, &expected).unwrap();
        return;
    }
    let actual = std::fs::read_to_string(&path).unwrap_or_default();
    assert!(
        actual == expected,
        "{} is stale: rerun with MOONPROOF_UPDATE_TS=1",
        path.display()
    );
}
