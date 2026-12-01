//! End-to-end ZKIR v3 proving + `FileSystemZkConfigProvider` A/B benchmark.
//!
//! Interleaves A (uncached `prove_versioned` + raw `MidnightDataProvider` +
//! fresh `FileSystemZkConfigProvider`) and B (warm `ProverEngine` with SRS +
//! 32-slot initialized-key cache + mtime-validated `FileSystemZkConfigProvider`)
//! in the same process so host CPU variance cancels out cleanly.
//!
//! `cargo run --profile bench -p moonproof-contracts --example bench_v3_prove`

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use moonproof_contracts::providers::{FileSystemZkConfigProvider, ZkConfigProvider};
use moonproof_contracts::unproven_call_tx::{
    create_unproven_call_tx_from_initial_states, BuildCallOptions, InitialStates,
};
use moonproof_contracts::utils::ledger_utils::build_contract_deploy;
use moonproof_contracts::utils::zswap_utils::{CompactZswapLocalState, BURN_ENCRYPTION_PUBLIC_KEY};
use moonproof_ledger::ledger::structure::{
    ContractAction, ProofPreimageVersioned, Transaction, INITIAL_PARAMETERS,
};
use moonproof_ledger::transient_crypto::proofs::{
    KeyLocation, ProofPreimage, ProvingKeyMaterial, Resolver,
};
use moonproof_prover::{prove_versioned, MidnightDataProvider, ProverEngine};
use moonproof_runtime::executable::ConstructorContext;
use moonproof_runtime::types::{CircuitId, CoinPublicKey, VerifierKey};
use moonproof_runtime::{IrExecutable, NoWitnesses};
use moonproof_runtime_ir::RuntimeValue as Value;
use rand::rngs::StdRng;
use rand::SeedableRng;

struct StaticResolver(ProvingKeyMaterial);

impl Resolver for StaticResolver {
    fn resolve_key(
        &self,
        _key: KeyLocation,
    ) -> impl std::future::Future<Output = std::io::Result<Option<ProvingKeyMaterial>>> {
        std::future::ready(Ok(Some(self.0.clone())))
    }
}

fn counter_root() -> PathBuf {
    let mut p = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    p.pop();
    p.push("test-fixtures/contracts/counter");
    p
}

fn extract_call_preimage(
    tx: &Transaction<
        moonproof_ledger::signatures::Signature,
        moonproof_ledger::ledger::structure::ProofPreimageMarker,
        moonproof_ledger::transient_crypto::commitment::PedersenRandomness,
        moonproof_ledger::storage::db::InMemoryDB,
    >,
) -> ProofPreimage {
    if let Transaction::Standard(stx) = tx {
        for pair in stx.intents.iter() {
            let (_seg, intent) = &*pair;
            for action in intent.actions.iter_deref() {
                if let ContractAction::Call(call) = action {
                    let ProofPreimageVersioned::V2(p) = &call.proof else {
                        continue;
                    };
                    return (**p).clone();
                }
            }
        }
    }
    panic!("no contract call preimage in transaction");
}

fn main() {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("tokio rt");
    rt.block_on(async_main());
}

#[allow(clippy::too_many_lines)]
async fn async_main() {
    let root = counter_root();
    let zk_cached = FileSystemZkConfigProvider::new(&root);
    let circuit_id = CircuitId::new("increment");

    // 1. Build a real v3 ProofPreimage for counter/increment.
    let vk = zk_cached
        .get_verifier_key(&circuit_id)
        .await
        .expect("load counter increment vk");
    let mut vks = HashMap::<String, VerifierKey>::new();
    vks.insert("increment".to_owned(), vk);

    let executable = IrExecutable::from_path(root.join("runtime-ir.cbor"), Arc::new(NoWitnesses))
        .expect("load counter IR")
        .with_verifier_keys(vks);
    let init = executable
        .initialize(
            ConstructorContext {
                initial_private_state: Value::Null,
                initial_zswap_local_state: CompactZswapLocalState::empty(CoinPublicKey([0u8; 32])),
                coin_public_key: CoinPublicKey([0u8; 32]),
                signing_key: moonproof_ledger::signatures::schnorr_signing_key(&[0x11u8; 32])
                    .expect("signing key"),
                time: None,
            },
            Value::Null,
        )
        .await
        .expect("counter initialize");
    let mut rng = StdRng::seed_from_u64(0xBEEF);
    let (_deploy, address, state) =
        build_contract_deploy(&mut rng, init.initial_contract_state).expect("deploy");

    let mut params_bytes = Vec::new();
    moonproof_ledger::serialize::tagged_serialize(&INITIAL_PARAMETERS, &mut params_bytes)
        .expect("serialize params");

    let call = create_unproven_call_tx_from_initial_states(
        &mut rng,
        &executable,
        InitialStates {
            contract_state: state,
            initial_private_state: Value::Null,
            zswap_chain_state_bytes: Vec::new(),
            ledger_parameters_bytes: params_bytes,
        },
        BuildCallOptions {
            contract_address: address,
            circuit_id: circuit_id.clone(),
            args: Value::Null,
            initial_private_state: Some(Value::Null),
            network_id: "local-test".to_owned(),
            ..BuildCallOptions::default()
        },
        CoinPublicKey([0u8; 32]),
        BURN_ENCRYPTION_PUBLIC_KEY,
        None,
    )
    .await
    .expect("create call tx");
    let preimage = extract_call_preimage(call.tx.unproven_tx.as_inner());

    // 2. Benchmark FileSystemZkConfigProvider cold vs cached.
    let bundle = zk_cached.get(&circuit_id).await.expect("warm zk_cached");
    let material = ProvingKeyMaterial {
        prover_key: bundle.prover_key.0,
        verifier_key: bundle.verifier_key.0,
        ir_source: bundle.zkir.0,
    };

    let n_fs = 50u32;
    let t_fs_cold = Instant::now();
    for _ in 0..n_fs {
        let fresh = FileSystemZkConfigProvider::new(&root);
        let _ = fresh.get(&circuit_id).await.expect("fresh get");
    }
    let fs_cold_us = t_fs_cold.elapsed().as_secs_f64() * 1e6 / f64::from(n_fs);

    let t_fs_warm = Instant::now();
    for _ in 0..n_fs {
        let _ = zk_cached.get(&circuit_id).await.expect("cached get");
    }
    let fs_warm_us = t_fs_warm.elapsed().as_secs_f64() * 1e6 / f64::from(n_fs);
    println!(
        "FileSystemZkConfigProvider::get(counter/increment): uncached={fs_cold_us:.1} µs  cached={fs_warm_us:.1} µs  speedup={:.2}x",
        fs_cold_us / fs_warm_us
    );

    // 3. Optional large-key (~22 MiB) FileSystemZkConfigProvider check when
    //    `MOONPROOF_BENCH_LARGE_CONTRACT_DIR` points to a compiled managed directory.
    if let Ok(large_dir) = std::env::var("MOONPROOF_BENCH_LARGE_CONTRACT_DIR") {
        let large_pred = PathBuf::from(large_dir);
        let circuit_name = std::env::var("MOONPROOF_BENCH_LARGE_CIRCUIT")
            .unwrap_or_else(|_| "attestAgeGte".to_string());
        if large_pred
            .join(format!("keys/{circuit_name}.prover"))
            .exists()
        {
            let large_cached = FileSystemZkConfigProvider::new(&large_pred);
            let age_id = CircuitId::new(circuit_name.as_str());
            let t_cold = Instant::now();
            let _ = large_cached.get(&age_id).await.expect("large key cold");
            let cold_ms = t_cold.elapsed().as_secs_f64() * 1000.0;
            let t_warm = Instant::now();
            let n = 10u32;
            for _ in 0..n {
                let _ = large_cached.get(&age_id).await.expect("large key warm");
            }
            let warm_ms = t_warm.elapsed().as_secs_f64() * 1000.0 / f64::from(n);
            println!(
                "FileSystemZkConfigProvider::get({circuit_name}): uncached={cold_ms:.2} ms  cached={warm_ms:.2} ms  speedup={:.2}x",
                cold_ms / warm_ms
            );
        }
    }

    // 4. Interleaved A/B v3 proving benchmark (counter/increment).
    let engine = Arc::new(ProverEngine::from_env().expect("ProverEngine::from_env"));
    let uncached_params = MidnightDataProvider::new(
        moonproof_ledger::base_crypto::data_provider::FetchMode::OnDemand,
        moonproof_ledger::base_crypto::data_provider::OutputMode::Log,
        Vec::new(),
    )
    .expect("MidnightDataProvider");

    let t0 = Instant::now();
    let _ = engine
        .prove_preimage(&preimage, Some(material.clone()), None)
        .await
        .expect("warm v3 prove");
    println!(
        "counter/increment (v3) cached cold (first ever): {:.2} ms",
        t0.elapsed().as_secs_f64() * 1000.0
    );

    let pairs = 5usize;
    let mut uncached_ms = Vec::with_capacity(pairs);
    let mut cached_ms = Vec::with_capacity(pairs);
    for i in 0..pairs {
        let ta = Instant::now();
        let resolver = StaticResolver(material.clone());
        let (proof_a, _) = prove_versioned(
            &preimage,
            &material.ir_source,
            None,
            &uncached_params,
            &resolver,
        )
        .await
        .expect("uncached v3 prove");
        let ms_a = ta.elapsed().as_secs_f64() * 1000.0;
        assert_ne!(proof_a.0.len(), 0);
        uncached_ms.push(ms_a);

        let tb = Instant::now();
        let res_b = engine
            .prove_preimage(&preimage, Some(material.clone()), None)
            .await
            .expect("cached v3 prove");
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
        "\n=== counter/increment (v3) A/B SUMMARY ===\n  uncached: avg={avg_a:.2} ms  min={min_a:.2} ms\n  cached:   avg={avg_b:.2} ms  min={min_b:.2} ms\n  speedup:  {:.2}x avg ({:.2}x min)",
        avg_a / avg_b,
        min_a / min_b,
    );
}
