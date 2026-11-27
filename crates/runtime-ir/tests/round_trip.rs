//! Round-trip tests: load every fixture's runtime-ir.cbor and assert
//! the schema parses cleanly into typed structures.  This is the first
//! validation gate — if the schema-deserialiser refuses any fixture,
//! the IR has a shape we don't yet model.

use moonproof_runtime_ir as ir;
use std::path::PathBuf;

fn fixture(name: &str) -> PathBuf {
    let mut p = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    p.push("tests/fixtures");
    p.push(format!("{name}.cbor"));
    p
}

fn load(name: &str) -> ir::RuntimeIr {
    ir::from_path(fixture(name)).unwrap_or_else(|e| panic!("loading {name}.cbor: {e}"))
}

#[test]
fn counter_loads() {
    let ir = load("counter");
    assert_eq!(ir.schema_version, 1);
    assert!(ir.circuits.iter().any(|c| c.name == "increment"));
    assert_ne!(ir.constructor.register_operations, Vec::<String>::new());
}

#[test]
fn registry_loads() {
    let ir = load("registry");
    assert!(ir.circuits.iter().any(|c| c.name == "incrementBy"));
    assert_eq!(ir.witnesses.len(), 1);
    assert_eq!(ir.witnesses[0].name, "localCount");
    assert!(ir.ledger.iter().any(|f| f.name == "round"));
}

#[test]
fn mint_loads() {
    let ir = load("mint");
    // mint contract exports `mint` plus has stdlib helpers
    // (mintShieldedToken, tokenType, coinCommitment, left).
    assert!(ir.circuits.len() >= 5);
    assert!(ir.circuits.iter().any(|c| c.name == "mint" && c.exported));
    assert!(
        ir.circuits
            .iter()
            .any(|c| c.name == "mintShieldedToken" && !c.exported)
    );
}

#[test]
fn vault_loads() {
    let ir = load("vault");
    assert!(ir.circuits.iter().any(|c| c.name == "deposit"));
    assert!(ir.circuits.iter().any(|c| c.name == "withdraw"));
    assert!(ir.circuits.iter().any(|c| c.name == "receiveShielded"));
    assert!(ir.circuits.iter().any(|c| c.name == "sendShielded"));
}

// ---------------------------------------------------------------------------
// OwlID contracts — the load-bearing validation that the IR shape covers
// the actual production contracts we want to migrate off the JS sidecar.
// ---------------------------------------------------------------------------

#[test]
fn issuer_registry_loads() {
    let ir = load("issuer_registry");
    let exported_names: Vec<&str> = ir
        .circuits
        .iter()
        .filter(|c| c.exported)
        .map(|c| c.name.as_str())
        .collect();
    for expected in [
        "registerIssuer",
        "deactivateIssuer",
        "isTrusted",
        "isTrustedByHash",
        "pause",
        "unpause",
        "transferOwnership",
    ] {
        assert!(
            exported_names.contains(&expected),
            "missing exported circuit '{expected}' in issuer_registry; got {exported_names:?}"
        );
    }
    // Ledger fields: owner, paused, issuerCount, issuerStatuses,
    // issuerKeys, issuerNames, registeredIssuers.
    assert!(ir.ledger.iter().any(|f| f.name == "owner"));
    assert!(ir.ledger.iter().any(|f| f.name == "issuerStatuses"));
    // No witnesses for this contract.
    assert!(ir.witnesses.is_empty());
}

#[test]
fn revocation_registry_loads() {
    let ir = load("revocation_registry");
    let exported_names: Vec<&str> = ir
        .circuits
        .iter()
        .filter(|c| c.exported)
        .map(|c| c.name.as_str())
        .collect();
    for expected in [
        "revoke",
        "suspend",
        "reactivate",
        "isRevoked",
        "getStatus",
        "getIssuer",
    ] {
        assert!(
            exported_names.contains(&expected),
            "missing exported circuit '{expected}' in revocation_registry; got {exported_names:?}"
        );
    }
    assert!(ir.ledger.iter().any(|f| f.name == "credentialStatuses"));
    assert!(ir.witnesses.is_empty());
}

#[test]
fn identity_registry_loads() {
    let ir = load("identity_registry");
    let exported_names: Vec<&str> = ir
        .circuits
        .iter()
        .filter(|c| c.exported)
        .map(|c| c.name.as_str())
        .collect();
    for expected in [
        "registerIdentity",
        "updateCommitment",
        "getCommitment",
        "getCommitmentStatus",
    ] {
        assert!(
            exported_names.contains(&expected),
            "missing exported circuit '{expected}' in identity_registry; got {exported_names:?}"
        );
    }
    // identity_registry is the witness-bearing one.
    assert_eq!(ir.witnesses.len(), 1);
    assert_eq!(ir.witnesses[0].name, "ownerSecretKey");
    // Membership of registered commitments is tracked via a Set,
    // not an on-chain MerkleTree (off-chain Merkle proofs are
    // produced by OwlID's Rust core).
    assert!(
        ir.ledger.iter().any(|f| f.name == "registeredCommitments"),
        "expected registeredCommitments Set field"
    );
}

/// Empty vector literals (`default<[]>`, `slice<0>([], 0)`) carry the
/// degenerate `Unknown` element type. The compact fork emits it as
/// `{"type-name": "Unknown"}`, mirroring the TypeScript emitter's
/// `format-type`. Asserts the `TypeDescriptor::Unknown` deserialiser
/// arm round-trips.
#[test]
fn empty_vector_carries_unknown_type() {
    let ir = load("extracted_empty_vector");
    let json = serde_json::to_string(&ir).expect("re-serialize empty_vector IR");
    assert!(
        json.contains(r#""type-name":"Unknown""#),
        "extracted_empty_vector must carry at least one Unknown type",
    );
}

// ---------------------------------------------------------------------------
// Cross-fixture invariants — checks that hold for every contract.
// ---------------------------------------------------------------------------

const ALL_FIXTURES: &[&str] = &[
    "counter",
    "registry",
    "mint",
    "vault",
    "issuer_registry",
    "revocation_registry",
    "identity_registry",
    "synthetic_enum_casts",
    "synthetic_max_sizeof",
    "extracted_tiny",
    "extracted_election",
    "extracted_zerocash",
    "extracted_advanced_casts",
    "extracted_basic_bytes",
    "extracted_calculator",
    "extracted_empty_vector",
];

#[test]
fn all_fixtures_have_well_formed_descriptors() {
    for name in ALL_FIXTURES {
        let ir = load(name);
        // Descriptor keys are stringified integers starting at "0".
        // Verify every key parses and they're contiguous.
        let mut keys: Vec<u32> = ir
            .descriptors
            .keys()
            .map(|k| {
                k.parse::<u32>()
                    .unwrap_or_else(|_| panic!("descriptor key '{k}' is not a u32 in {name}"))
            })
            .collect();
        keys.sort_unstable();
        for (i, k) in keys.iter().enumerate() {
            assert_eq!(
                u32::try_from(i).unwrap(),
                *k,
                "descriptor table in {name} has gap at index {i}",
            );
        }
    }
}

#[test]
fn all_fixtures_have_constructor_init_state() {
    for name in ALL_FIXTURES {
        let ir = load(name);
        // Every contract has at least the schematic auto-init: an
        // initial-state tree (possibly an empty array) and a list of
        // register-operations matching its provable circuits.
        let provable: Vec<&str> = ir
            .circuits
            .iter()
            .filter(|c| c.proof)
            .map(|c| c.internal_name.as_str())
            .collect();
        // register_operations may have duplicates (one per external
        // export name); use a set for comparison.
        let registered: std::collections::HashSet<_> =
            ir.constructor.register_operations.iter().collect();
        for p in &provable {
            assert!(
                registered.iter().any(|r| r.as_str() == *p),
                "{name}: provable circuit '{p}' missing from register_operations",
            );
        }
    }
}

#[test]
fn all_fixtures_emit_pre_expanded_vm_ops() {
    // Every adt-op invocation in every circuit body must carry a
    // non-empty `vm-ops` array (otherwise the consumer has nothing to
    // execute).  The `noop` Statement is the only legitimate empty
    // body shape, used for missing user constructors.
    for name in ALL_FIXTURES {
        let ir = load(name);
        for circuit in &ir.circuits {
            walk_statement(&circuit.body, &|expr| {
                if let ir::Expression::AdtOp(op) = expr {
                    assert!(
                        !op.vm_ops.is_empty(),
                        "{name}::{}: ADT-Op '{}.{}' has empty vm-ops",
                        circuit.name,
                        op.adt,
                        op.operation,
                    );
                }
            });
        }
    }
}

fn walk_statement(s: &ir::Statement, on_expr: &impl Fn(&ir::Expression)) {
    match s {
        ir::Statement::Seq { items } => {
            for item in items {
                walk_statement(item, on_expr);
            }
        }
        ir::Statement::If { cond, then, r#else } => {
            walk_expression(cond, on_expr);
            walk_statement(then, on_expr);
            if let Some(e) = r#else {
                walk_statement(e, on_expr);
            }
        }
        ir::Statement::Const { value, .. } | ir::Statement::Expr { value } => {
            walk_expression(value, on_expr);
        }
        ir::Statement::ConstDestructure { .. }
        | ir::Statement::Unimplemented
        | ir::Statement::Noop => {}
    }
}

fn walk_expression(e: &ir::Expression, on_expr: &impl Fn(&ir::Expression)) {
    on_expr(e);
    match e {
        ir::Expression::If { cond, then, r#else } => {
            walk_expression(cond, on_expr);
            walk_expression(then, on_expr);
            walk_expression(r#else, on_expr);
        }
        ir::Expression::EltRef { value, .. }
        | ir::Expression::TupleRef { value, .. }
        | ir::Expression::Not { value }
        | ir::Expression::Cast { value, .. }
        | ir::Expression::SafeCast { value, .. }
        | ir::Expression::DowncastUnsigned { value, .. }
        | ir::Expression::FieldToBytes { value, .. }
        | ir::Expression::CastFromBytes { value, .. }
        | ir::Expression::VectorToBytes { value, .. }
        | ir::Expression::BytesToVector { value, .. }
        | ir::Expression::CastFromEnum { value, .. }
        | ir::Expression::CastToEnum { value, .. }
        | ir::Expression::Assign { value, .. }
        | ir::Expression::TupleSlice { value, .. }
        | ir::Expression::VectorRef { value, .. }
        | ir::Expression::VectorSlice { value, .. }
        | ir::Expression::BytesRef { value, .. }
        | ir::Expression::BytesSlice { value, .. } => walk_expression(value, on_expr),
        ir::Expression::Tuple { items } | ir::Expression::Vector { items } => {
            for item in items {
                walk_expression(&item.value, on_expr);
            }
        }
        ir::Expression::Binop { left, right, .. }
        | ir::Expression::Eq { left, right, .. }
        | ir::Expression::Neq { left, right, .. }
        | ir::Expression::And { left, right }
        | ir::Expression::Or { left, right } => {
            walk_expression(left, on_expr);
            walk_expression(right, on_expr);
        }
        ir::Expression::Call { arguments, .. } | ir::Expression::New { arguments, .. } => {
            for a in arguments {
                walk_expression(a, on_expr);
            }
        }
        ir::Expression::Seq { items } => {
            for item in items {
                walk_expression(item, on_expr);
            }
        }
        ir::Expression::Assert { cond, .. } => walk_expression(cond, on_expr),
        ir::Expression::AdtOp(op) => {
            for a in &op.arguments {
                walk_expression(a, on_expr);
            }
        }
        ir::Expression::ContractCall {
            address, arguments, ..
        } => {
            walk_expression(address, on_expr);
            for a in arguments {
                walk_expression(a, on_expr);
            }
        }
        // Leaves and forms whose subtrees we don't recurse into for
        // this validator (Map/Fold use serde_json::Value for the
        // function/initial slots — ignored for the vm-ops invariant).
        _ => {}
    }
}

/// Asserts the typed mirror's `op_class_coin_index` /
/// `op_class_recipient_index` fields round-trip cleanly off the
/// micro-dao fixture. The patched compactc fork emits these on the
/// `update-with-coin-check` ADT-Op invocations (e.g. `cashOut`'s
/// `pot.send` / `buyIn`'s `pot.writeCoin`); consumers that anchor
/// the coin against the on-chain commitment tree need them.
#[test]
fn micro_dao_carries_op_class_coin_recipient_indices() {
    use std::cell::Cell;
    let ir = load("micro_dao");
    let saw_coin_index = Cell::new(false);
    let saw_recipient_index = Cell::new(false);
    for circuit in &ir.circuits {
        walk_statement(&circuit.body, &|e| {
            if let ir::Expression::AdtOp(op) = e {
                if op.op_class_coin_index.is_some() {
                    saw_coin_index.set(true);
                }
                if op.op_class_recipient_index.is_some() {
                    saw_recipient_index.set(true);
                }
            }
        });
    }
    assert!(
        saw_coin_index.get(),
        "micro_dao must carry at least one op-class-coin-index"
    );
    assert!(
        saw_recipient_index.get(),
        "micro_dao must carry at least one op-class-recipient-index"
    );
}

/// Exhaustive round-trip check: every `.cbor` fixture in `tests/fixtures/`
/// decodes via our zero-copy single-pass CBOR decoder, re-encodes via our
/// direct CBOR encoder, decodes back to the exact same `RuntimeIr`, and
/// re-encodes idempotently to identical bytes.
#[test]
fn fast_cbor_round_trips_every_fixture_idempotently() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let mut checked = 0usize;
    for entry in std::fs::read_dir(&dir).expect("read fixtures dir") {
        let path = entry.expect("dir entry").path();
        if path.extension().and_then(|s| s.to_str()) != Some("cbor") {
            continue;
        }
        let bytes = std::fs::read(&path).expect("read fixture cbor");
        let ir1 = ir::from_cbor_slice(&bytes)
            .unwrap_or_else(|e| panic!("fast decode failed for {}: {e}", path.display()));
        let encoded1 = ir::to_cbor_vec(&ir1);
        let ir2 = ir::from_cbor_slice(&encoded1)
            .unwrap_or_else(|e| panic!("round-trip decode failed for {}: {e}", path.display()));
        let encoded2 = ir::to_cbor_vec(&ir2);
        assert_eq!(
            encoded1,
            encoded2,
            "CBOR encode -> decode -> encode was not idempotent on {}",
            path.display()
        );
        assert_eq!(
            serde_json::to_value(&ir1).expect("json 1"),
            serde_json::to_value(&ir2).expect("json 2"),
            "CBOR round-trip changed RuntimeIr semantics on {}",
            path.display()
        );
        checked += 1;
    }
    assert!(
        checked >= 20,
        "expected >= 20 .cbor fixtures, got {checked}"
    );
}
