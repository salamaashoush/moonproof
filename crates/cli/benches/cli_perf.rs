//! Performance benches for the moonproof CLI hot paths.
//!
//! Targets per RFC 0002 §"Performance budget":
//!   - cold start (clap parse, no I/O) < 100 ms
//!   - keystore new (Argon2id derive + AES + write) < 350 ms
//!   - keystore unlock with cached AAD < 50 ms
//!   - read-only address derivation (`wallet address`) < 500 ms
//!
//! Harness-dependent benches (`wallet balance`, `dev status`,
//! `doctor`) are exercised as integration tests because criterion
//! against a live container daemon adds too much variance.

use std::hint::black_box;
use std::time::Duration;

use chrono::Utc;
use clap::Parser;
use criterion::{criterion_group, criterion_main, Criterion};
use moonproof_cli::cli::Cli;
use moonproof_keystore::format::{build_encrypted_seed, unlock_encrypted_seed};
use moonproof_keystore::seed;
use moonproof_wallet::abstractions::NetworkId;
use moonproof_wallet::testing::FundedTestWallet;
use rand::rngs::StdRng;
use rand::SeedableRng;

/// Benchmark `cargo dist`-class CLI parsing — no I/O, just argv to
/// AST. The cold-start budget covers this plus argv collection +
/// logging init; we measure the dominating step here.
fn bench_cli_parse_help(c: &mut Criterion) {
    let argv = [
        "moonproof",
        "wallet",
        "balance",
        "--keystore",
        "dev",
        "--network",
        "localdev",
    ];
    c.bench_function("cli_parse_wallet_balance", |b| {
        b.iter(|| {
            let parsed = Cli::try_parse_from(black_box(argv)).expect("clap parse");
            black_box(parsed);
        });
    });
}

/// Address derivation from a seed — the read-only `wallet address`
/// surface skips disk I/O once the keystore envelope's embedded
/// addresses are available, but here we benchmark the full BIP44
/// derivation path that `wallet new` runs at create time.
fn bench_address_derivation(c: &mut Criterion) {
    let mut rng = StdRng::seed_from_u64(7);
    let (_phrase, seed) = seed::generate(&mut rng, 24).expect("generate");
    c.bench_function("address_derivation_from_seed", |b| {
        b.iter(|| {
            seed.expose(|s| {
                let w = FundedTestWallet::from_seed(black_box(&s.0), NetworkId::Undeployed)
                    .expect("derive");
                black_box(w);
            });
        });
    });
}

/// Argon2id KDF + AES-256-GCM seal — the dominant cost of `keystore
/// new`. Run with the production parameters; the budget is a floor,
/// not a ceiling, so we aim for "matches production" not "as fast as
/// possible".
fn bench_keystore_new(c: &mut Criterion) {
    let mut rng = StdRng::seed_from_u64(11);
    let (_phrase, seed_secret) = seed::generate(&mut rng, 24).expect("generate");
    let password = b"benchmarks-do-not-mind-secrets";
    let mut group = c.benchmark_group("keystore_new");
    // Argon2id at production parameters takes ~250-300ms per
    // iteration; cap criterion's sample size so the bench finishes in
    // reasonable wall time without losing statistical fidelity.
    group
        .sample_size(20)
        .measurement_time(Duration::from_secs(15));
    group.bench_function("argon2id_seal", |b| {
        b.iter(|| {
            let file = build_encrypted_seed(
                &mut rand::rngs::OsRng,
                black_box(password),
                "bench",
                Utc::now(),
                black_box(&seed_secret),
                None,
            )
            .expect("seal");
            black_box(file);
        });
    });
    group.finish();
}

/// `keystore unlock` decryption. Same Argon2id parameters as `new`,
/// so production-floor times match.
fn bench_keystore_unlock(c: &mut Criterion) {
    let mut rng = StdRng::seed_from_u64(13);
    let (_phrase, seed_secret) = seed::generate(&mut rng, 24).expect("generate");
    let password = b"benchmarks-do-not-mind-secrets";
    let file = build_encrypted_seed(
        &mut rand::rngs::OsRng,
        password,
        "bench",
        Utc::now(),
        &seed_secret,
        None,
    )
    .expect("seal");
    let mut group = c.benchmark_group("keystore_unlock");
    group
        .sample_size(20)
        .measurement_time(Duration::from_secs(15));
    group.bench_function("argon2id_decrypt", |b| {
        b.iter(|| {
            let recovered =
                unlock_encrypted_seed(black_box(&file), black_box(password)).expect("unlock");
            black_box(recovered);
        });
    });
    group.finish();
}

criterion_group!(
    benches,
    bench_cli_parse_help,
    bench_address_derivation,
    bench_keystore_new,
    bench_keystore_unlock,
);
criterion_main!(benches);
