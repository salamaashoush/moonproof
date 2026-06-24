//! Throwaway bench: time the stock-output → runtime-ir lift.
//! `cargo run --release -p moonproof-compact-lift --example bench_lift`

use std::path::PathBuf;
use std::time::Instant;

fn main() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../test-fixtures/contracts/predicate_registry");
    let out = std::env::temp_dir().join("bench_lift_out.cbor");

    // Warm up (file cache, allocator).
    moonproof_compact_lift::lift_to_cbor(&dir, &out).expect("lift");

    let n = 300u32;
    let t = Instant::now();
    for _ in 0..n {
        moonproof_compact_lift::lift_to_cbor(&dir, &out).expect("lift");
    }
    let el = t.elapsed();
    let cbor = std::fs::metadata(&out).map(|m| m.len()).unwrap_or(0);
    println!(
        "lift predicate_registry (13 circuits, parse index.js -> runtime-ir.cbor [{cbor} B], incl write): \
         {:.3} ms/iter over {n} iters (total {el:.2?})",
        el.as_secs_f64() * 1000.0 / f64::from(n),
    );
}
