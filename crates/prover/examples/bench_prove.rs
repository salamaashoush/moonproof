//! Prover A/B latency benchmark: legacy uncached path vs cached `ProverEngine`.
//!
//! Interleaves A (uncached `prove_versioned` + fresh `BuiltinResolver` + uncached
//! `MidnightDataProvider`) and B (warm `ProverEngine` with SRS + built-in key +
//! initialized ProverKey/VerifierKey/IR caches) in the same process so system
//! load cancels out cleanly.
//!
//! `cargo run --profile bench -p moonproof-prover --example bench_prove`

use std::sync::Arc;
use std::time::Instant;

use moonproof_ledger::coin_structure::coin::{
    Info as CoinInfo, PublicKey as CoinPublicKey, ShieldedTokenType,
};
use moonproof_ledger::transient_crypto::hash::HashOutput;
use moonproof_ledger::transient_crypto::proofs::{ProofPreimage, Resolver};
use moonproof_ledger::zswap::Output;
use moonproof_ledger::Db;
use moonproof_prover::{prove_versioned, BuiltinResolver, MidnightDataProvider, ProverEngine};
use rand::rngs::StdRng;
use rand::SeedableRng;

fn make_zswap_output_preimage(seed: u64) -> ProofPreimage {
    let mut rng = StdRng::seed_from_u64(seed);
    let coin = CoinInfo::new(&mut rng, 1_000, ShieldedTokenType(HashOutput([0; 32])));
    let output: Output<ProofPreimage, Db> = Output::new(
        &mut rng,
        &coin,
        Some(0),
        &CoinPublicKey(HashOutput([1; 32])),
        None,
    )
    .expect("construct zswap output");
    (*output.proof).clone()
}

fn main() {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("tokio rt");
    rt.block_on(async_main());
}

async fn async_main() {
    let engine = Arc::new(ProverEngine::from_env().expect("ProverEngine::from_env"));
    let uncached_params = MidnightDataProvider::new(
        moonproof_ledger::base_crypto::data_provider::FetchMode::OnDemand,
        moonproof_ledger::base_crypto::data_provider::OutputMode::Log,
        Vec::new(),
    )
    .expect("MidnightDataProvider");

    // Warm the cached engine once
    let warm_p = make_zswap_output_preimage(1);
    let t0 = Instant::now();
    let _ = engine
        .prove_preimage(&warm_p, None, None)
        .await
        .expect("warm cached");
    println!(
        "zswap/output cached cold (first ever): {:.2} ms",
        t0.elapsed().as_secs_f64() * 1000.0
    );

    // Interleaved A/B comparison across 5 pairs
    let pairs = 5usize;
    let mut uncached_ms = Vec::with_capacity(pairs);
    let mut cached_ms = Vec::with_capacity(pairs);
    for i in 0..pairs {
        let p = make_zswap_output_preimage(100 + i as u64);

        // A: Uncached legacy path (fresh BuiltinResolver + raw MidnightDataProvider + prove_versioned)
        let ta = Instant::now();
        let fresh_builtin = BuiltinResolver::new().expect("fresh builtin");
        let probe = fresh_builtin
            .resolve_key(p.key_location.clone())
            .await
            .expect("resolve")
            .expect("some");
        let (proof_a, _) =
            prove_versioned(&p, &probe.ir_source, None, &uncached_params, &fresh_builtin)
                .await
                .expect("uncached prove");
        let ms_a = ta.elapsed().as_secs_f64() * 1000.0;
        assert_ne!(proof_a.0.len(), 0);
        uncached_ms.push(ms_a);

        // B: Optimized cached ProverEngine path
        let tb = Instant::now();
        let res_b = engine
            .prove_preimage(&p, None, None)
            .await
            .expect("cached prove");
        let ms_b = tb.elapsed().as_secs_f64() * 1000.0;
        assert_ne!(res_b.proof.len(), 0);
        cached_ms.push(ms_b);

        println!(
            "pair {}: uncached={ms_a:>7.2} ms  cached={ms_b:>7.2} ms  speedup={:.2}x",
            i + 1,
            ms_a / ms_b
        );
    }

    let pairs_f = f64::from(u32::try_from(pairs).expect("pairs fits u32"));
    let avg_a: f64 = uncached_ms.iter().sum::<f64>() / pairs_f;
    let avg_b: f64 = cached_ms.iter().sum::<f64>() / pairs_f;
    let min_a = uncached_ms.iter().copied().fold(f64::INFINITY, f64::min);
    let min_b = cached_ms.iter().copied().fold(f64::INFINITY, f64::min);
    println!(
        "\n=== zswap/output (v1/v2) A/B SUMMARY ===\n  uncached: avg={avg_a:.2} ms  min={min_a:.2} ms\n  cached:   avg={avg_b:.2} ms  min={min_b:.2} ms\n  speedup:  {:.2}x avg ({:.2}x min)",
        avg_a / avg_b,
        min_a / min_b,
    );

    // Interleaved A/B for /check
    let mut check_body = Vec::new();
    let payload = (
        moonproof_prover::ProofPreimageVersioned::V2(Arc::new(warm_p.clone())),
        None::<moonproof_prover::WrappedIr>,
    );
    moonproof_prover::tagged_serialize(&payload, &mut check_body).expect("serialize check");
    let _ = engine.check_payload(&check_body).await.expect("warm check");
    let t = Instant::now();
    let n = 20u32;
    for _ in 0..n {
        let _ = engine.check_payload(&check_body).await.expect("check");
    }
    println!(
        "zswap/output cached check_payload: {:.2} ms/iter ({n} iters)",
        t.elapsed().as_secs_f64() * 1000.0 / f64::from(n)
    );
}
