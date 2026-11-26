//! Criterion bench for the stock-`index.js` → `RuntimeIr` lift. One-
//! time per contract (cacheable) but on the cold path of every
//! stock-toolchain deploy.
//!
//! `cargo bench -p moonproof-compact-lift --bench lift`
//!
//! Splits the work into `parse_and_lift` (read + oxc parse + lift to
//! `RuntimeIr`) and `lift_and_serialize` (the former + CBOR encode),
//! so the report can attribute time to parsing vs. serialization.

use criterion::{Criterion, criterion_group, criterion_main};
use std::hint::black_box;

fn contract_dir() -> std::path::PathBuf {
    std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../test-fixtures/contracts/predicate_registry")
}

fn bench_lift(c: &mut Criterion) {
    let dir = contract_dir();

    c.bench_function("parse_and_lift", |b| {
        b.iter(|| {
            let ir = moonproof_compact_lift::lift_index_js(black_box(&dir)).expect("lift");
            black_box(ir.circuits.len());
        });
    });

    c.bench_function("lift_and_serialize", |b| {
        b.iter(|| {
            let ir = moonproof_compact_lift::lift_index_js(black_box(&dir)).expect("lift");
            let mut buf = Vec::new();
            ciborium::ser::into_writer(&ir, &mut buf).expect("cbor");
            black_box(buf.len());
        });
    });
}

criterion_group!(benches, bench_lift);
criterion_main!(benches);
