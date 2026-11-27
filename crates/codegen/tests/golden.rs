//! Snapshot tests via `insta`.  Committed expected output per
//! fixture so any change to emitted source surfaces as a reviewable
//! diff in the PR.

use std::path::PathBuf;

use moonproof_codegen::{emit, Lang};
use moonproof_codegen_core::load_typed_contract_ir;

fn fixture_dir(name: &str) -> PathBuf {
    let mut p = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    p.pop();
    p.push("test-fixtures/contracts");
    p.push(name);
    p
}

fn snapshot(name: &str) {
    let typed = load_typed_contract_ir(name, &fixture_dir(name)).unwrap();
    let out = emit(&typed, Lang::Rust).unwrap();
    insta::with_settings!({
        snapshot_path => "snapshots",
        prepend_module_to_snapshot => false,
        omit_expression => true,
    }, {
        insta::assert_snapshot!(format!("{name}_rs"), out.source);
    });
}

fn ts_snapshot(name: &str) {
    let typed = load_typed_contract_ir(name, &fixture_dir(name)).unwrap();
    let out = emit(&typed, Lang::Ts).unwrap();
    // The base64-encoded CBOR varies depending on serializer ordering;
    // strip the line so the snapshot remains stable across runs but
    // still asserts the surrounding shape.
    let scrubbed: String = out
        .source
        .lines()
        .map(|line| {
            if line.starts_with("export const RUNTIME_IR_CBOR_BASE64 = ") {
                "export const RUNTIME_IR_CBOR_BASE64 = \"<scrubbed>\";".to_owned()
            } else {
                line.to_owned()
            }
        })
        .collect::<Vec<_>>()
        .join("\n");
    insta::with_settings!({
        snapshot_path => "snapshots",
        prepend_module_to_snapshot => false,
        omit_expression => true,
    }, {
        insta::assert_snapshot!(format!("{name}_ts"), scrubbed);
    });
}

fn host_snapshot(name: &str, lang: Lang, suffix: &str, cbor_marker: &str) {
    let typed = load_typed_contract_ir(name, &fixture_dir(name)).unwrap();
    let out = emit(&typed, lang).unwrap();
    let scrubbed: String = out
        .source
        .lines()
        .map(|line| {
            if line.contains(cbor_marker) {
                format!("{cbor_marker}<scrubbed>")
            } else {
                line.to_owned()
            }
        })
        .collect::<Vec<_>>()
        .join("\n");
    insta::with_settings!({
        snapshot_path => "snapshots",
        prepend_module_to_snapshot => false,
        omit_expression => true,
    }, {
        insta::assert_snapshot!(format!("{name}_{suffix}"), scrubbed);
    });
}

#[test]
fn counter_snapshot() {
    snapshot("counter");
}

#[test]
fn registry_snapshot() {
    snapshot("registry");
}

#[test]
fn mint_snapshot() {
    snapshot("mint");
}

#[test]
fn vault_snapshot() {
    snapshot("vault");
}

#[test]
fn curve_points_snapshot() {
    snapshot("curve_points");
}

#[test]
fn counter_ts_snapshot() {
    ts_snapshot("counter");
}

#[test]
fn registry_ts_snapshot() {
    ts_snapshot("registry");
}

#[test]
fn mint_ts_snapshot() {
    ts_snapshot("mint");
}

#[test]
fn vault_ts_snapshot() {
    ts_snapshot("vault");
}

#[test]
fn curve_points_ts_snapshot() {
    ts_snapshot("curve_points");
}

// ============================================================================
// Per-language host snapshots, one per fixture
// ============================================================================

const PY_CBOR: &str = "RUNTIME_IR_CBOR_BASE64 = \"";
const KT_CBOR: &str = "RUNTIME_IR_CBOR_BASE64: String = \"";
const SWIFT_CBOR: &str = "RUNTIME_IR_CBOR_BASE64: String = \"";
const CS_CBOR: &str = "RuntimeIrCborBase64 = \"";
const GO_CBOR: &str = "RuntimeIrCborBase64 = \"";
const RB_CBOR: &str = "RUNTIME_IR_CBOR_BASE64 = '";
const DART_CBOR: &str = "runtimeIrCborBase64 = '";

#[test]
fn counter_py_snapshot() {
    host_snapshot("counter", Lang::Python, "py", PY_CBOR);
}
#[test]
fn mint_py_snapshot() {
    host_snapshot("mint", Lang::Python, "py", PY_CBOR);
}
#[test]
fn vault_py_snapshot() {
    host_snapshot("vault", Lang::Python, "py", PY_CBOR);
}
#[test]
fn registry_py_snapshot() {
    host_snapshot("registry", Lang::Python, "py", PY_CBOR);
}

#[test]
fn counter_kt_snapshot() {
    host_snapshot("counter", Lang::Kotlin, "kt", KT_CBOR);
}
#[test]
fn mint_kt_snapshot() {
    host_snapshot("mint", Lang::Kotlin, "kt", KT_CBOR);
}
#[test]
fn vault_kt_snapshot() {
    host_snapshot("vault", Lang::Kotlin, "kt", KT_CBOR);
}
#[test]
fn registry_kt_snapshot() {
    host_snapshot("registry", Lang::Kotlin, "kt", KT_CBOR);
}

#[test]
fn counter_swift_snapshot() {
    host_snapshot("counter", Lang::Swift, "swift", SWIFT_CBOR);
}
#[test]
fn mint_swift_snapshot() {
    host_snapshot("mint", Lang::Swift, "swift", SWIFT_CBOR);
}
#[test]
fn vault_swift_snapshot() {
    host_snapshot("vault", Lang::Swift, "swift", SWIFT_CBOR);
}
#[test]
fn registry_swift_snapshot() {
    host_snapshot("registry", Lang::Swift, "swift", SWIFT_CBOR);
}

#[test]
fn counter_cs_snapshot() {
    host_snapshot("counter", Lang::Csharp, "cs", CS_CBOR);
}
#[test]
fn mint_cs_snapshot() {
    host_snapshot("mint", Lang::Csharp, "cs", CS_CBOR);
}
#[test]
fn vault_cs_snapshot() {
    host_snapshot("vault", Lang::Csharp, "cs", CS_CBOR);
}
#[test]
fn registry_cs_snapshot() {
    host_snapshot("registry", Lang::Csharp, "cs", CS_CBOR);
}

#[test]
fn counter_go_snapshot() {
    host_snapshot("counter", Lang::Go, "go", GO_CBOR);
}
#[test]
fn mint_go_snapshot() {
    host_snapshot("mint", Lang::Go, "go", GO_CBOR);
}
#[test]
fn vault_go_snapshot() {
    host_snapshot("vault", Lang::Go, "go", GO_CBOR);
}
#[test]
fn registry_go_snapshot() {
    host_snapshot("registry", Lang::Go, "go", GO_CBOR);
}

#[test]
fn counter_rb_snapshot() {
    host_snapshot("counter", Lang::Ruby, "rb", RB_CBOR);
}
#[test]
fn mint_rb_snapshot() {
    host_snapshot("mint", Lang::Ruby, "rb", RB_CBOR);
}
#[test]
fn vault_rb_snapshot() {
    host_snapshot("vault", Lang::Ruby, "rb", RB_CBOR);
}
#[test]
fn registry_rb_snapshot() {
    host_snapshot("registry", Lang::Ruby, "rb", RB_CBOR);
}

#[test]
fn curve_points_py_snapshot() {
    host_snapshot("curve_points", Lang::Python, "py", PY_CBOR);
}
#[test]
fn curve_points_kt_snapshot() {
    host_snapshot("curve_points", Lang::Kotlin, "kt", KT_CBOR);
}
#[test]
fn curve_points_swift_snapshot() {
    host_snapshot("curve_points", Lang::Swift, "swift", SWIFT_CBOR);
}
#[test]
fn curve_points_cs_snapshot() {
    host_snapshot("curve_points", Lang::Csharp, "cs", CS_CBOR);
}
#[test]
fn curve_points_go_snapshot() {
    host_snapshot("curve_points", Lang::Go, "go", GO_CBOR);
}
#[test]
fn curve_points_rb_snapshot() {
    host_snapshot("curve_points", Lang::Ruby, "rb", RB_CBOR);
}

#[test]
fn counter_dart_snapshot() {
    host_snapshot("counter", Lang::Dart, "dart", DART_CBOR);
}
#[test]
fn mint_dart_snapshot() {
    host_snapshot("mint", Lang::Dart, "dart", DART_CBOR);
}
#[test]
fn vault_dart_snapshot() {
    host_snapshot("vault", Lang::Dart, "dart", DART_CBOR);
}
#[test]
fn registry_dart_snapshot() {
    host_snapshot("registry", Lang::Dart, "dart", DART_CBOR);
}
#[test]
fn curve_points_dart_snapshot() {
    host_snapshot("curve_points", Lang::Dart, "dart", DART_CBOR);
}
