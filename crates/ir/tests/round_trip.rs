//! Round-trip tests: load every fixture's contract.mpir and assert
//! the schema parses cleanly into typed structures.  This is the first
//! validation gate — if the schema-deserialiser refuses any fixture,
//! the IR has a shape we don't yet model.

use moonproof_ir as ir;
use std::path::PathBuf;

fn fixture(name: &str) -> PathBuf {
    let mut p = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    p.push("tests/fixtures");
    p.push(format!("{name}.mpir"));
    p
}

fn load(name: &str) -> ir::MoonIr {
    ir::from_path(fixture(name)).unwrap_or_else(|e| panic!("loading {name}.mpir: {e}"))
}

#[test]
fn counter_loads() {
    let ir = load("counter");
    assert_eq!(ir.schema_version, ir::SCHEMA_VERSION);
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
// Registry contracts — load-bearing validation that the IR shape covers
// multi-circuit production contracts with witnesses, maps, and sets.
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
    // produced by the host application).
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
/// micro-dao fixture, set on its `update-with-coin-check` ADT-Op invocations (e.g. `cashOut`'s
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

/// Exhaustive round-trip check: every `.mpir` fixture in `tests/fixtures/`
/// decodes via our zero-copy single-pass CBOR decoder, re-encodes via our
/// direct CBOR encoder, decodes back to the exact same `MoonIr`, and
/// re-encodes idempotently to identical bytes.
#[test]
fn fast_cbor_round_trips_every_fixture_idempotently() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let mut checked = 0usize;
    for entry in std::fs::read_dir(&dir).expect("read fixtures dir") {
        let path = entry.expect("dir entry").path();
        if path.extension().and_then(|s| s.to_str()) != Some("mpir") {
            continue;
        }
        let bytes = std::fs::read(&path).expect("read fixture");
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
            "CBOR round-trip changed MoonIr semantics on {}",
            path.display()
        );
        checked += 1;
    }
    assert!(
        checked >= 20,
        "expected >= 20 .mpir fixtures, got {checked}"
    );
}

/// A lifted Compact contract carries where its circuits are in the source
/// (read from compactc's source map) and none of the metadata only other
/// frontends produce.
#[test]
fn lifted_fixtures_carry_debug_info_and_nothing_a_lift_does_not_know() {
    for name in ALL_FIXTURES {
        let ir = load(name);
        let debug = ir
            .debug_info
            .as_ref()
            .unwrap_or_else(|| panic!("{name} carries no debug info"));
        assert!(!debug.sources.is_empty(), "{name} names no source file");
        assert!(
            !debug.circuit_spans.is_empty(),
            "{name} places none of its circuits"
        );
        assert_eq!(ir.frontend, None);
        assert_eq!(ir.capabilities, None);
        assert_eq!(ir.workflows, Vec::<ir::WorkflowMeta>::new());
        assert_eq!(ir.privacy, None);
        assert!(ir.type_roles.is_empty());
        for native in &ir.natives {
            assert!(native.intrinsic.is_none());
        }

        let json = serde_json::to_value(&ir).expect("serialize to json");
        let obj = json.as_object().expect("top-level object");
        for key in [
            "frontend",
            "capabilities",
            "workflows",
            "privacy",
            "type-roles",
        ] {
            assert!(
                !obj.contains_key(key),
                "lifted fixture {name} carries '{key}'"
            );
        }
        // Top-level CBOR map header for 14 entries is major-5 + ai-14 = 0xae.
        let encoded = ir::to_cbor_vec(&ir);
        assert_eq!(
            encoded[0], 0xae,
            "lifted fixture {name} must encode a top-level map of 14 entries"
        );
    }
}

#[test]
#[allow(clippy::too_many_lines)]
fn metadata_round_trips_cbor_and_json_identically() {
    use indexmap::IndexMap;
    use ir::{
        Argument, CapabilitiesMeta, CapabilityDef, CapabilityKind, CircuitBody, CircuitBoundsMeta,
        CircuitCapUsage, DebugInfo, FieldRole, FrontendLanguage, FrontendMeta, GovernanceSpec,
        MoonIr, Native, PrivacyClass, PrivacyMeta, SemanticTypeRole, SourceSpan, Statement,
        TypeDescriptor, WorkflowMeta, WorkflowStepMeta,
    };

    let mut frontend_meta = IndexMap::new();
    frontend_meta.insert("dialect".to_owned(), "pact-5.1".to_owned());

    let mut circuit_spans = IndexMap::new();
    circuit_spans.insert(
        "transfer".to_owned(),
        SourceSpan {
            file: Some("coin.pact".to_owned()),
            start_line: 42,
            start_col: 2,
            end_line: 68,
            end_col: 3,
        },
    );
    let mut field_spans = IndexMap::new();
    field_spans.insert(
        "balances".to_owned(),
        SourceSpan {
            file: None,
            start_line: 10,
            start_col: 2,
            end_line: 14,
            end_col: 3,
        },
    );

    let mut circuit_usage = IndexMap::new();
    circuit_usage.insert(
        "transfer".to_owned(),
        CircuitCapUsage {
            acquires: vec!["TRANSFER".to_owned()],
            requires: vec!["DEBIT".to_owned()],
            emits: vec!["TRANSFER_EVENT".to_owned()],
        },
    );

    let mut field_classes = IndexMap::new();
    field_classes.insert("balances".to_owned(), PrivacyClass::Shielded);
    field_classes.insert("supply".to_owned(), PrivacyClass::Public);
    field_classes.insert("secret".to_owned(), PrivacyClass::Private);
    field_classes.insert("auditLog".to_owned(), PrivacyClass::Disclosed);

    let mut field_roles = IndexMap::new();
    field_roles.insert("balances".to_owned(), FieldRole::Balance);
    field_roles.insert("commitments".to_owned(), FieldRole::Commitment);
    field_roles.insert("nullifiers".to_owned(), FieldRole::Nullifier);
    field_roles.insert("notes".to_owned(), FieldRole::Ciphertext);
    field_roles.insert("admin".to_owned(), FieldRole::Authority);
    field_roles.insert("state".to_owned(), FieldRole::State);

    let mut circuit_bounds = IndexMap::new();
    circuit_bounds.insert(
        "transfer".to_owned(),
        CircuitBoundsMeta {
            max_constraints: Some(65_536),
            max_public_inputs: Some(16),
            max_witness_elements: Some(32),
        },
    );

    let mut ir = MoonIr::new("pact5c-0.1.0", "pact-5.0", "0.14.0")
        .with_frontend(FrontendMeta {
            language: FrontendLanguage::Pact5,
            frontend_version: "0.1.0".to_owned(),
            source_module: Some("free.coin".to_owned()),
            source_hash: Some("deadbeef".to_owned()),
            metadata: frontend_meta,
        })
        .with_debug_info(DebugInfo {
            sources: vec!["coin.pact".to_owned()],
            circuit_spans,
            field_spans,
            return_spans: IndexMap::new(),
        })
        .with_capabilities(CapabilitiesMeta {
            governance: Some(GovernanceSpec::Capability {
                name: "GOVERNANCE".to_owned(),
            }),
            capabilities: vec![
                CapabilityDef {
                    name: "GOVERNANCE".to_owned(),
                    kind: CapabilityKind::Basic,
                    arguments: vec![],
                    managed_param: None,
                    manager_circuit: None,
                    composes: vec![],
                },
                CapabilityDef {
                    name: "TRANSFER".to_owned(),
                    kind: CapabilityKind::Managed,
                    arguments: vec![
                        Argument {
                            name: "sender".to_owned(),
                            arg_type: TypeDescriptor::Bytes { length: 32 },
                        },
                        Argument {
                            name: "amount".to_owned(),
                            arg_type: TypeDescriptor::Counter,
                        },
                    ],
                    managed_param: Some("amount".to_owned()),
                    manager_circuit: Some("TRANSFER_mgr".to_owned()),
                    composes: vec!["DEBIT".to_owned()],
                },
                CapabilityDef {
                    name: "TRANSFER_EVENT".to_owned(),
                    kind: CapabilityKind::Event,
                    arguments: vec![],
                    managed_param: None,
                    manager_circuit: None,
                    composes: vec![],
                },
            ],
            circuit_usage,
        })
        .with_workflows(vec![WorkflowMeta {
            name: "transfer-crosschain".to_owned(),
            steps: vec![
                WorkflowStepMeta {
                    index: 0,
                    circuit: "transfer_crosschain_step_0".to_owned(),
                    rollback_circuit: Some("transfer_crosschain_rollback_0".to_owned()),
                    entity: Some("chain-0".to_owned()),
                    yields: vec!["receiver".to_owned(), "amount".to_owned()],
                },
                WorkflowStepMeta {
                    index: 1,
                    circuit: "transfer_crosschain_step_1".to_owned(),
                    rollback_circuit: None,
                    entity: Some("chain-1".to_owned()),
                    yields: vec![],
                },
            ],
        }])
        .with_privacy(PrivacyMeta {
            field_classes,
            field_roles,
            circuit_bounds,
        })
        .with_type_role(
            "0",
            SemanticTypeRole::FixedDecimal {
                scale: 12,
                signed: true,
            },
        )
        .with_type_role("1", SemanticTypeRole::SignedInt { bits: 64 })
        .with_type_role("2", SemanticTypeRole::BoundedList { max_len: 16 })
        .with_type_role("3", SemanticTypeRole::Guard)
        .with_type_role("4", SemanticTypeRole::Timestamp);

    ir.add_native(Native::new_intrinsic(
        "hash_poseidon",
        "transientHash",
        "hash",
        vec![Argument {
            name: "x".to_owned(),
            arg_type: TypeDescriptor::Field,
        }],
        TypeDescriptor::Field,
    ));
    ir.add_circuit(CircuitBody {
        name: "transfer".to_owned(),
        internal_name: "transfer".to_owned(),
        internal_uniq: None,
        exported: true,
        pure: false,
        proof: true,
        arguments: vec![],
        result_type: TypeDescriptor::Tuple { types: vec![] },
        body: Statement::Noop,
    });

    assert_eq!(ir.schema_version, ir::SCHEMA_VERSION);

    // CBOR round-trip
    let cbor1 = ir::to_cbor_vec(&ir);
    let decoded = ir::from_cbor_slice(&cbor1).expect("decode cbor");
    let cbor2 = ir::to_cbor_vec(&decoded);
    assert_eq!(cbor1, cbor2, "CBOR round-trip must be idempotent");

    // Serde JSON agreement
    let json1 = serde_json::to_value(&ir).expect("json 1");
    let json2 = serde_json::to_value(&decoded).expect("json 2");
    assert_eq!(
        json1, json2,
        "cbor_fast and serde must agree on every metadata shape"
    );

    // Also test JSON string -> MoonIr -> CBOR round-trip (preserving IndexMap order)
    let json_str = serde_json::to_string(&ir).expect("serialize json string");
    let from_json: MoonIr = serde_json::from_str(&json_str).expect("deserialize json");
    assert_eq!(ir::to_cbor_vec(&from_json), cbor1);

    // Also exercise FrontendLanguage::Compact, FrontendLanguage::Custom,
    // GovernanceSpec::Keyset, and GovernanceSpec::Custom.
    for (lang, gov) in [
        (
            FrontendLanguage::Compact,
            GovernanceSpec::Keyset {
                name: "admin-keyset".to_owned(),
            },
        ),
        (
            FrontendLanguage::Custom("noir".to_owned()),
            GovernanceSpec::Custom {
                description: "multisig 2-of-3".to_owned(),
            },
        ),
    ] {
        let sample = MoonIr::new("c", "l", "r")
            .with_frontend(FrontendMeta {
                language: lang,
                frontend_version: "1.0".to_owned(),
                source_module: None,
                source_hash: None,
                metadata: IndexMap::new(),
            })
            .with_capabilities(CapabilitiesMeta {
                governance: Some(gov),
                capabilities: vec![],
                circuit_usage: IndexMap::new(),
            });
        let bytes = ir::to_cbor_vec(&sample);
        let back = ir::from_cbor_slice(&bytes).expect("decode variant sample");
        assert_eq!(
            serde_json::to_value(&sample).unwrap(),
            serde_json::to_value(&back).unwrap()
        );
    }
}

#[test]
fn native_resolve_intrinsic_handles_explicit_prefixed_and_bare() {
    let explicit = ir::Native {
        name: "h".to_owned(),
        internal_uniq: None,
        host_symbol: "__compactRuntime.legacyName".to_owned(),
        intrinsic: Some("transientHash".to_owned()),
        class: "hash".to_owned(),
        arguments: vec![],
        result_type: ir::TypeDescriptor::Field,
    };
    assert_eq!(explicit.resolve_intrinsic(), "transientHash");

    let prefixed = ir::Native {
        name: "h".to_owned(),
        internal_uniq: None,
        host_symbol: "__compactRuntime.persistentHash".to_owned(),
        intrinsic: None,
        class: "hash".to_owned(),
        arguments: vec![],
        result_type: ir::TypeDescriptor::Bytes { length: 32 },
    };
    assert_eq!(prefixed.resolve_intrinsic(), "persistentHash");

    let bare = ir::Native {
        name: "h".to_owned(),
        internal_uniq: None,
        host_symbol: "ecAdd".to_owned(),
        intrinsic: None,
        class: "ec".to_owned(),
        arguments: vec![],
        result_type: ir::TypeDescriptor::JubjubPoint,
    };
    assert_eq!(bare.resolve_intrinsic(), "ecAdd");
}

#[test]
fn field_layout_handles_all_flat_fixture_descriptors() {
    for name in ["counter", "vault", "issuer_registry"] {
        let ir = load(name);
        for td in ir.descriptors.values() {
            let layout = ir::FieldLayout::from_descriptor(td);
            assert!(
                layout.is_some(),
                "{name}: expected flat layout for descriptor {td}"
            );
        }
    }
}

#[test]
fn cbor_round_trip_preserves_i128_bignum_literals() {
    let mut doc = ir::MoonIr::new("0.1.0", "0.1.0", "0.1.0");
    let big_values = [
        i128::MIN,
        -(1i128 << 64) - 1,
        i128::from(u64::MAX) + 1,
        i128::MAX,
    ];
    for (idx, &v) in big_values.iter().enumerate() {
        doc.add_circuit(ir::CircuitBody {
            name: format!("big_{idx}"),
            internal_name: format!("big_{idx}"),
            internal_uniq: None,
            exported: true,
            pure: true,
            proof: false,
            arguments: vec![],
            result_type: ir::TypeDescriptor::Field,
            body: ir::Statement::Expr {
                value: ir::Expression::Literal {
                    value: ir::RuntimeValue::Int(v),
                },
            },
        });
    }

    let bytes = ir::to_cbor_vec(&doc);
    let back = ir::from_cbor_slice(&bytes).expect("decode IR with i128 bignum literals");
    assert_eq!(back.circuits.len(), big_values.len());
    for (circuit, &expected) in back.circuits.iter().zip(&big_values) {
        match &circuit.body {
            ir::Statement::Expr {
                value: ir::Expression::Literal { value },
            } => assert_eq!(*value, ir::RuntimeValue::Int(expected)),
            other => panic!("unexpected body {other:?}"),
        }
    }
}

#[test]
fn canonical_intrinsic_name_unifies_compact_and_mp_uris() {
    assert_eq!(
        ir::canonical_intrinsic_name("mp:hash/persistent"),
        "persistentHash"
    );
    assert_eq!(
        ir::canonical_intrinsic_name("__compactRuntime.persistentHash"),
        "persistentHash"
    );
    assert_eq!(
        ir::canonical_intrinsic_name("mp:hash/transient"),
        "transientHash"
    );
    assert_eq!(
        ir::canonical_intrinsic_name("mp:hash/poseidon"),
        "transientHash"
    );
    assert_eq!(
        ir::canonical_intrinsic_name("mp:commit/persistent"),
        "persistentCommit"
    );
    assert_eq!(
        ir::canonical_intrinsic_name("mp:commit/transient"),
        "transientCommit"
    );
    assert_eq!(
        ir::canonical_intrinsic_name("mp:context/own-public-key"),
        "ownPublicKey"
    );
    assert_eq!(
        ir::canonical_intrinsic_name("mp:auth/own-public-key"),
        "ownPublicKey"
    );
    assert_eq!(
        ir::canonical_intrinsic_name("mp:ec/mul-generator"),
        "ecMulGenerator"
    );
    assert_eq!(
        ir::canonical_intrinsic_name("mp:curve/jubjub-mul-generator"),
        "ecMulGenerator"
    );
    assert_eq!(
        ir::canonical_intrinsic_name("mp:merkle/path-root"),
        "merkleTreePathRoot"
    );
    assert_eq!(
        ir::canonical_intrinsic_name("mp:crypto/ed25519-verify"),
        "ed25519Verify"
    );
    assert_eq!(
        ir::canonical_intrinsic_name("mp:crypto/secp256r1-ecdsa-verify"),
        "secp256r1EcdsaVerify"
    );
    assert_eq!(
        ir::canonical_intrinsic_name("mp:crypto/secp256k1-ecdsa-verify"),
        "secp256k1EcdsaVerify"
    );
}
