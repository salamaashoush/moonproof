//! midnight-js sends `POST /check` for a built-in circuit
//! (`midnight/...`) without its IR, as the official proof server
//! resolves that itself; this server must too.

use axum::body::Body;
use axum::http::{Request, StatusCode};
use moonproof_ledger::coin_structure::coin::{
    Info as CoinInfo, PublicKey as CoinPublicKey, ShieldedTokenType,
};
use moonproof_ledger::serialize::{tagged_deserialize, tagged_serialize};
use moonproof_ledger::transient_crypto::hash::HashOutput;
use moonproof_ledger::transient_crypto::proofs::ProofPreimage;
use moonproof_ledger::zswap::Output;
use moonproof_ledger::Db;
use moonproof_prover::{ProofPreimageVersioned, WrappedIr};
use moonproof_server::{router, AppState};
use rand::rngs::StdRng;
use rand::SeedableRng;
use tower::ServiceExt;

#[tokio::test]
#[ignore = "fetches the built-in zswap keys from the Midnight S3 bucket on a cold cache"]
async fn a_builtin_circuit_checks_without_its_ir() {
    let mut rng = StdRng::seed_from_u64(7);
    let coin = CoinInfo::new(&mut rng, 1_000, ShieldedTokenType(HashOutput([0; 32])));
    let output: Output<ProofPreimage, Db> = Output::new(
        &mut rng,
        &coin,
        Some(0),
        &CoinPublicKey(HashOutput([1; 32])),
        None,
    )
    .unwrap();
    let preimage = ProofPreimageVersioned::V2(output.proof.clone());
    assert_eq!(preimage.key_location().0, "midnight/zswap/output");

    let mut body = Vec::new();
    tagged_serialize(&(preimage, None::<WrappedIr>), &mut body).unwrap();
    let engine = moonproof_server::build_engine(None).unwrap();
    let app = router(AppState { engine }, 64 * 1024 * 1024);
    let response = app
        .oneshot(Request::post("/check").body(Body::from(body)).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    assert_eq!(
        status,
        StatusCode::OK,
        "{}",
        String::from_utf8_lossy(&bytes)
    );
    let pi_skips: Vec<Option<u64>> = tagged_deserialize(&bytes[..]).unwrap();
    assert_ne!(pi_skips, Vec::new());
}
