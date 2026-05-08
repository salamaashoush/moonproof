//! Diagnostic dump test — writes the emitted source for `counter`
//! into a tempfile and prints the path so a human can inspect it
//! locally with `cargo test --test dump -- --nocapture`.

use std::path::PathBuf;

use moonproof_codegen_core::load_typed_contract_ir;
use moonproof_codegen::{emit, Lang};

fn fixture_dir(name: &str) -> PathBuf {
    let mut p = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    p.pop();
    p.push("test-fixtures/contracts");
    p.push(name);
    p
}

#[test]
fn counter_emit_round_trips_through_syn() {
    let typed = load_typed_contract_ir("counter", &fixture_dir("counter")).unwrap();
    let out = emit(&typed, Lang::Rust).unwrap();
    // Re-parse the formatted output through syn — proves nothing is
    // lexically broken.  The compile-time correctness gate runs in
    // the snapshot+real-compile crate (separate test).
    let _: syn::File = syn::parse_str(&out.source).unwrap_or_else(|e| {
        panic!(
            "emitted counter source does not re-parse: {e}\n{}",
            out.source
        )
    });
}

#[test]
fn every_fixture_emits_and_reparses() {
    for name in ["counter", "mint", "vault", "registry"] {
        let typed = load_typed_contract_ir(name, &fixture_dir(name)).unwrap();
        let out = emit(&typed, Lang::Rust).unwrap();
        let _: syn::File = syn::parse_str(&out.source)
            .unwrap_or_else(|e| panic!("{name} source did not re-parse: {e}"));
        assert!(
            out.source.lines().count() > 50,
            "{name}: emitted source looks suspiciously small ({} lines)",
            out.source.lines().count()
        );
    }
}

#[test]
fn dump_typescript_for_local_inspection() {
    for name in ["counter", "mint", "vault", "registry"] {
        let typed = load_typed_contract_ir(name, &fixture_dir(name)).unwrap();
        let out = emit(&typed, Lang::Ts).unwrap();
        let dst = std::env::temp_dir().join(format!("moonproof-emit-{name}.ts"));
        std::fs::write(&dst, &out.source)
            .unwrap_or_else(|e| panic!("write {}: {e}", dst.display()));
        eprintln!(
            "{name} → {} ({} bytes, {} lines)",
            dst.display(),
            out.source.len(),
            out.source.lines().count()
        );
        // Sanity: every fixture must emit at least the per-contract
        // class shape — class is named after the contract (PascalCase),
        // metadata lives as static readonly fields on it.
        for marker in [
            "export class ",
            "<PS, W extends Witnesses<PS>",
            "ledger(state: Uint8Array | ContractStateHandle)",
            "export const pureCircuits",
            "static readonly RUNTIME_IR_CBOR_BASE64",
            "from \"@moonproof/runtime\"",
        ] {
            assert!(
                out.source.contains(marker),
                "{name}: missing `{marker}` in emit"
            );
        }
    }
}
