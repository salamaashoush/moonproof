//! Multi-language identifier normalization tests for Pact-style IR contracts
//! carrying kebab-case and punctuated identifiers (`transfer-crosschain`,
//! `note-record`, `guard-key`, `enforce-unit?`, `coin-schema`, `status-ok`,
//! `status-err`).
//!
//! Verifies that all 9 host-language emitters produce syntactically valid
//! host identifiers without panicking while preserving exact raw wire IDs in
//! FFI calls and serialization keys.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

use moonproof_codegen::{emit, CodegenError, Lang};
use moonproof_codegen_core::{
    ContentAddressedManifest, ManifestEntry, Resolver, TypedContractIR, TypesTable,
};
use moonproof_ir::ir::{
    Argument, CircuitBody, Constructor, IntLit, LedgerField, MoonIr, StateValue, Statement,
    Storage, StructField, TypeDescriptor, Witness,
};

const ALL_LANGS: [Lang; 9] = [
    Lang::Rust,
    Lang::Ts,
    Lang::Python,
    Lang::Ruby,
    Lang::Kotlin,
    Lang::Swift,
    Lang::Csharp,
    Lang::Go,
    Lang::Dart,
];

fn u64_descriptor() -> TypeDescriptor {
    TypeDescriptor::Uint {
        maxval: IntLit::from_u128(u128::from(u64::MAX)),
        alignment_bytes: None,
    }
}

fn build_pact_ir() -> MoonIr {
    let note_record = TypeDescriptor::Struct {
        name: "note-record".into(),
        elements: vec![
            StructField {
                name: "guard-key".into(),
                field_type: TypeDescriptor::Bytes { length: 32 },
            },
            StructField {
                name: "amount-in".into(),
                field_type: u64_descriptor(),
            },
        ],
    };
    let tx_status = TypeDescriptor::Enum {
        name: "tx-status".into(),
        elements: vec!["status-ok".into(), "status-err".into()],
    };

    let mut ir = MoonIr::new_v3("pact-5.0.0", "5.0.0", "0.21.0");
    ir.descriptors.insert("d0".into(), note_record.clone());
    ir.descriptors.insert("d1".into(), tx_status.clone());
    ir.descriptors
        .insert("d2".into(), TypeDescriptor::Bytes { length: 32 });
    ir.descriptors.insert("d3".into(), u64_descriptor());
    ir.descriptors.insert("d4".into(), TypeDescriptor::Boolean);

    ir.ledger = vec![LedgerField {
        name: "total-supply".into(),
        index: vec![0],
        exported: true,
        storage: Storage::Counter,
    }];
    ir.circuits = vec![
        CircuitBody {
            name: "transfer-crosschain".into(),
            internal_name: "transfer-crosschain".into(),
            internal_uniq: None,
            exported: true,
            pure: false,
            proof: true,
            arguments: vec![
                Argument {
                    name: "note-data".into(),
                    arg_type: note_record,
                },
                Argument {
                    name: "guard-key".into(),
                    arg_type: TypeDescriptor::Bytes { length: 32 },
                },
            ],
            result_type: tx_status,
            body: Statement::Noop,
        },
        CircuitBody {
            name: "enforce-unit?".into(),
            internal_name: "enforce-unit?".into(),
            internal_uniq: None,
            exported: true,
            pure: false,
            proof: true,
            arguments: vec![Argument {
                name: "unit-val".into(),
                arg_type: u64_descriptor(),
            }],
            result_type: TypeDescriptor::Boolean,
            body: Statement::Noop,
        },
    ];
    ir.constructor = Constructor {
        arguments: vec![Argument {
            name: "admin-guard".into(),
            arg_type: TypeDescriptor::Bytes { length: 32 },
        }],
        initial_state: StateValue::Null,
        init_ops: Vec::new(),
        register_operations: vec!["transfer-crosschain".into(), "enforce-unit?".into()],
        body: Statement::Noop,
    };
    ir
}

fn build_pact_contract_ir() -> TypedContractIR {
    let ir = build_pact_ir();
    let table = TypesTable::load();
    let mut resolver = Resolver::new(&table);
    let descriptor_bindings = resolver
        .resolve_descriptor_table(&ir.descriptors)
        .expect("resolve Pact descriptors");

    let mut verifier_keys = BTreeMap::new();
    verifier_keys.insert(
        "transfer-crosschain".into(),
        ManifestEntry {
            path: "keys/transfer-crosschain.verifier".into(),
            sha256: "11".repeat(32),
        },
    );
    verifier_keys.insert(
        "enforce-unit?".into(),
        ManifestEntry {
            path: "keys/enforce-unit.verifier".into(),
            sha256: "22".repeat(32),
        },
    );

    TypedContractIR {
        contract_name: "coin-schema".into(),
        project_name: "pact-demo".into(),
        runtime_ir: Arc::new(ir),
        descriptor_bindings,
        manifest: ContentAddressedManifest {
            root: PathBuf::new(),
            verifier_keys,
            prover_keys: BTreeMap::new(),
            zkir: BTreeMap::new(),
        },
    }
}

/// Strip single/double-quoted string literals and single-line comments (`//`,
/// `#`) so assertions check only identifier/code positions.
fn strip_strings_and_comments(src: &str, hash_comments: bool) -> String {
    let mut out = String::with_capacity(src.len());
    for line in src.lines() {
        let mut chars = line.chars().peekable();
        let mut in_single = false;
        let mut in_double = false;
        let mut escaped = false;
        while let Some(ch) = chars.next() {
            if escaped {
                escaped = false;
                continue;
            }
            if in_double {
                if ch == '\\' {
                    escaped = true;
                } else if ch == '"' {
                    in_double = false;
                }
                continue;
            }
            if in_single {
                if ch == '\\' {
                    escaped = true;
                } else if ch == '\'' {
                    in_single = false;
                }
                continue;
            }
            if ch == '/' && chars.peek() == Some(&'/') {
                break;
            }
            if hash_comments && ch == '#' {
                break;
            }
            if ch == '"' {
                in_double = true;
                out.push(' ');
                continue;
            }
            if ch == '\'' {
                in_single = true;
                out.push(' ');
                continue;
            }
            out.push(ch);
        }
        out.push('\n');
    }
    out
}

fn assert_no_raw_pact_ident_in_code(src: &str, lang: Lang) {
    let hash_comments = matches!(lang, Lang::Python | Lang::Ruby);
    let code_only = strip_strings_and_comments(src, hash_comments);
    for raw in [
        "transfer-crosschain",
        "note-record",
        "guard-key",
        "amount-in",
        "enforce-unit?",
        "tx-status",
        "status-ok",
        "status-err",
        "coin-schema",
        "total-supply",
        "admin-guard",
        "note-data",
        "unit-val",
    ] {
        assert!(
            !code_only.contains(raw),
            "unquoted raw Pact identifier `{raw}` leaked into {lang:?} code:\n{code_only}"
        );
    }
}

#[test]
fn pact_all_nine_languages_emit_without_unquoted_kebab_or_punctuation() {
    let typed = build_pact_contract_ir();
    for lang in ALL_LANGS {
        let out =
            emit(&typed, lang).unwrap_or_else(|e| panic!("Pact IR emit failed for {lang:?}: {e}"));
        assert!(!out.source.is_empty(), "empty output for {lang:?}");
        assert_no_raw_pact_ident_in_code(&out.source, lang);

        let (wire_transfer, wire_enforce) = match lang {
            Lang::Ruby | Lang::Dart => ("'transfer-crosschain'", "'enforce-unit?'"),
            _ => ("\"transfer-crosschain\"", "\"enforce-unit?\""),
        };
        assert!(
            out.source.contains(wire_transfer),
            "{lang:?} lost raw wire circuit name {wire_transfer}"
        );
        assert!(
            out.source.contains(wire_enforce),
            "{lang:?} lost raw wire circuit name {wire_enforce}"
        );
    }
}

#[test]
fn pact_rust_and_typescript_emit_normalized_idents_and_wire_keys() {
    let typed = build_pact_contract_ir();

    let rust = emit(&typed, Lang::Rust).unwrap().source;
    syn::parse_file(&rust).expect("emitted Pact Rust module must be valid Rust syntax");
    for expected in [
        "mod coin_schema_impl",
        "pub struct NoteRecord",
        "pub guard_key: [u8; 32]",
        "pub amount_in: u64",
        "pub enum TxStatus",
        "StatusOk",
        "StatusErr",
        "pub async fn transfer_crosschain",
        "pub async fn enforce_unit",
        "\"guard-key\"",
        "\"amount-in\"",
        "\"status-ok\"",
        "\"status-err\"",
        "\"transfer-crosschain\"",
        "\"enforce-unit?\"",
    ] {
        assert!(rust.contains(expected), "Rust missing `{expected}`");
    }

    let ts = emit(&typed, Lang::Ts).unwrap().source;
    for expected in [
        "export interface NoteRecord",
        "\"guard-key\": Uint8Array;",
        "export type TxStatus =",
        "| \"status-ok\"",
        "| \"status-err\"",
        "transferCrosschain(",
        "enforceUnit(",
        "\"transfer-crosschain\":",
        "\"guard-key\": Uint8Array",
        "this._exec<TxStatus>(\"transfer-crosschain\"",
        "this._exec<boolean>(\"enforce-unit?\"",
    ] {
        assert!(ts.contains(expected), "TS missing `{expected}`");
    }
}

#[test]
fn pact_python_ruby_kotlin_swift_emit_normalized_idents_and_wire_keys() {
    let typed = build_pact_contract_ir();

    let py = emit(&typed, Lang::Python).unwrap().source;
    for expected in [
        "class NoteRecord:",
        "guard_key: bytes",
        "\"guard-key\": self.guard_key",
        "TxStatus = Literal[\"status-ok\", \"status-err\"]",
        "def transfer_crosschain(",
        "def enforce_unit(",
        "self._contract.call(\"transfer-crosschain\"",
        "self._contract.call(\"enforce-unit?\"",
    ] {
        assert!(py.contains(expected), "Python missing `{expected}`");
    }

    let rb = emit(&typed, Lang::Ruby).unwrap().source;
    for expected in [
        "module CoinSchema",
        "def transfer_crosschain(",
        "def enforce_unit(",
        "def read_total_supply",
        "Moonproof.run_circuit(@executable, 'transfer-crosschain'",
        "@contract.call('enforce-unit?'",
    ] {
        assert!(rb.contains(expected), "Ruby missing `{expected}`");
    }

    let kt = emit(&typed, Lang::Kotlin).unwrap().source;
    for expected in [
        "data class NoteRecord(",
        "val guardKey: ByteArray,",
        "RuntimeValueEntry(\"guard-key\"",
        "enum class TxStatus(val wireName: String)",
        "StatusOk(\"status-ok\")",
        "suspend fun transferCrosschain(",
        "suspend fun enforceUnit(",
        "executable.runCircuit(\"transfer-crosschain\"",
    ] {
        assert!(kt.contains(expected), "Kotlin missing `{expected}`");
    }

    let swift = emit(&typed, Lang::Swift).unwrap().source;
    for expected in [
        "struct NoteRecord {",
        "public let guardKey: Data",
        "RuntimeValueEntry(key: \"guard-key\"",
        "enum TxStatus: String {",
        "case statusOk = \"status-ok\"",
        "case statusErr = \"status-err\"",
        "public func transferCrosschain(",
        "public func enforceUnit(",
    ] {
        assert!(swift.contains(expected), "Swift missing `{expected}`");
    }
}

#[test]
fn pact_csharp_go_dart_emit_normalized_idents_and_wire_keys() {
    let typed = build_pact_contract_ir();

    let cs = emit(&typed, Lang::Csharp).unwrap().source;
    for expected in [
        "public sealed record NoteRecord(",
        "byte[] GuardKey",
        "new RuntimeValueEntry(\"guard-key\"",
        "public enum TxStatus {",
        "TxStatus.StatusOk => \"status-ok\"",
        "TransferCrosschain(CircuitContext ctx, NoteRecord noteData, byte[] guardKey)",
        "EnforceUnit(CircuitContext ctx, ulong unitVal)",
    ] {
        assert!(cs.contains(expected), "C# missing `{expected}`");
    }

    let go = emit(&typed, Lang::Go).unwrap().source;
    for expected in [
        "package coin_schema",
        "type NoteRecord struct {",
        "GuardKey []byte",
        "{Key: \"guard-key\"",
        "TxStatusStatusOk TxStatus = \"status-ok\"",
        "func (cs *CoinSchemaCircuits) TransferCrosschain(",
        "func (cs *CoinSchemaCircuits) EnforceUnit(",
    ] {
        assert!(go.contains(expected), "Go missing `{expected}`");
    }

    let dart = emit(&typed, Lang::Dart).unwrap().source;
    for expected in [
        "class NoteRecord implements MoonproofEncodable {",
        "final Uint8List guardKey;",
        "'guard-key': MoonproofBytes(guardKey)",
        "enum TxStatus implements MoonproofEncodable {",
        "statusOk('status-ok')",
        "Future<MoonproofValue> transferCrosschain(",
        "Future<MoonproofValue> enforceUnit(",
    ] {
        assert!(dart.contains(expected), "Dart missing `{expected}`");
    }
}

fn wrap_ir(contract_name: &str, project_name: &str, ir: MoonIr) -> TypedContractIR {
    let table = TypesTable::load();
    let mut resolver = Resolver::new(&table);
    let descriptor_bindings = resolver
        .resolve_descriptor_table(&ir.descriptors)
        .expect("resolve descriptors");
    TypedContractIR {
        contract_name: contract_name.into(),
        project_name: project_name.into(),
        runtime_ir: Arc::new(ir),
        descriptor_bindings,
        manifest: ContentAddressedManifest::default(),
    }
}

fn simple_circuit(
    name: &str,
    arguments: Vec<Argument>,
    result_type: TypeDescriptor,
) -> CircuitBody {
    CircuitBody {
        name: name.into(),
        internal_name: name.into(),
        internal_uniq: None,
        exported: true,
        pure: false,
        proof: true,
        arguments,
        result_type,
        body: Statement::Noop,
    }
}

#[test]
fn adversarial_empty_struct_emits_valid_code_all_languages() {
    let empty_box = TypeDescriptor::Struct {
        name: "empty-box".into(),
        elements: Vec::new(),
    };
    let mut ir = MoonIr::new_v3("pact-5.0.0", "5.0.0", "0.21.0");
    ir.descriptors.insert("d0".into(), empty_box.clone());
    ir.circuits = vec![simple_circuit(
        "echo-empty",
        vec![Argument {
            name: "box-val".into(),
            arg_type: empty_box.clone(),
        }],
        empty_box,
    )];
    ir.constructor.register_operations = vec!["echo-empty".into()];
    let typed = wrap_ir("empty-demo", "demo", ir);

    for lang in ALL_LANGS {
        let out = emit(&typed, lang)
            .unwrap_or_else(|e| panic!("empty struct emit failed for {lang:?}: {e}"));
        assert_ne!(out.source, "");
    }

    let rust = emit(&typed, Lang::Rust).unwrap().source;
    syn::parse_file(&rust).expect("empty struct Rust must parse");
    assert!(rust.contains("pub struct EmptyBox;"));

    let kt = emit(&typed, Lang::Kotlin).unwrap().source;
    assert!(
        kt.contains("class EmptyBox"),
        "Kotlin missing plain class:\n{kt}"
    );
    assert!(
        !kt.contains("data class EmptyBox"),
        "Kotlin must not emit empty data class:\n{kt}"
    );

    let dart = emit(&typed, Lang::Dart).unwrap().source;
    assert!(
        dart.contains("const EmptyBox();"),
        "Dart missing empty const ctor:\n{dart}"
    );
    assert!(
        !dart.contains("const EmptyBox({"),
        "Dart must not emit empty named-param ctor:\n{dart}"
    );

    let cs = emit(&typed, Lang::Csharp).unwrap().source;
    assert!(cs.contains("public sealed record EmptyBox() {"));
}

#[test]
fn adversarial_ctx_and_context_params_do_not_duplicate() {
    let mut ir = MoonIr::new_v3("pact-5.0.0", "5.0.0", "0.21.0");
    ir.circuits = vec![simple_circuit(
        "ping",
        vec![
            Argument {
                name: "ctx".into(),
                arg_type: u64_descriptor(),
            },
            Argument {
                name: "context".into(),
                arg_type: TypeDescriptor::Boolean,
            },
        ],
        TypeDescriptor::Boolean,
    )];
    ir.witnesses = vec![Witness {
        name: "peek".into(),
        arguments: vec![
            Argument {
                name: "privateState".into(),
                arg_type: TypeDescriptor::Boolean,
            },
            Argument {
                name: "ctx".into(),
                arg_type: u64_descriptor(),
            },
        ],
        result_type: TypeDescriptor::Boolean,
    }];
    ir.constructor.register_operations = vec!["ping".into()];
    let typed = wrap_ir("ctx-demo", "demo", ir);

    for lang in ALL_LANGS {
        emit(&typed, lang).unwrap_or_else(|e| panic!("ctx param emit failed for {lang:?}: {e}"));
    }

    let rust = emit(&typed, Lang::Rust).unwrap().source;
    syn::parse_file(&rust).expect("ctx param Rust must parse");
    assert!(rust.contains("ctx: CircuitCallContext,"));
    assert!(rust.contains("ctx_: u64"));
    assert!(rust.contains("context: bool"));

    let ts = emit(&typed, Lang::Ts).unwrap().source;
    assert!(ts.contains("context: CircuitContext<PS>, ctx: bigint, context_: boolean"));
    assert!(ts.contains("peek(privateState: PS, privateState_: boolean, ctx: bigint)"));

    let py = emit(&typed, Lang::Python).unwrap().source;
    assert!(py.contains("async def ping(self, ctx: CircuitContext, ctx_: int, context: bool)"));

    let rb = emit(&typed, Lang::Ruby).unwrap().source;
    assert!(rb.contains("def ping(ctx, ctx_, context)"));

    let kt = emit(&typed, Lang::Kotlin).unwrap().source;
    assert!(kt.contains("suspend fun ping(ctx: CircuitContext, ctx_: ULong, context: Boolean)"));

    let swift = emit(&typed, Lang::Swift).unwrap().source;
    assert!(swift.contains("public func ping(ctx: CircuitContext, ctx_: UInt64, context: Bool)"));

    let cs = emit(&typed, Lang::Csharp).unwrap().source;
    assert!(cs.contains(
        "public Task<CircuitResults> Ping(CircuitContext ctx, ulong ctx_, bool context)"
    ));

    // Declaring both `ctx` and `ctx_` must be rejected as a collision in ctx-using languages.
    let mut clash_ir = MoonIr::new_v3("pact-5.0.0", "5.0.0", "0.21.0");
    clash_ir.circuits = vec![simple_circuit(
        "dup",
        vec![
            Argument {
                name: "ctx".into(),
                arg_type: u64_descriptor(),
            },
            Argument {
                name: "ctx_".into(),
                arg_type: u64_descriptor(),
            },
        ],
        TypeDescriptor::Boolean,
    )];
    let clash_typed = wrap_ir("ctx-clash", "demo", clash_ir);
    for lang in [
        Lang::Rust,
        Lang::Python,
        Lang::Ruby,
        Lang::Kotlin,
        Lang::Swift,
        Lang::Csharp,
    ] {
        let err = emit(&clash_typed, lang).unwrap_err();
        assert!(
            matches!(
                err,
                CodegenError::Core(moonproof_codegen_core::CodegenError::IdentifierClash(_))
            ),
            "expected ctx/ctx_ clash for {lang:?}, got {err:?}"
        );
    }
}

#[test]
fn adversarial_self_crate_default_type_keywords_and_leading_digits() {
    let crate_struct = TypeDescriptor::Struct {
        name: "crate".into(),
        elements: vec![
            StructField {
                name: "self".into(),
                field_type: TypeDescriptor::Boolean,
            },
            StructField {
                name: "default".into(),
                field_type: u64_descriptor(),
            },
        ],
    };
    let class_struct = TypeDescriptor::Struct {
        name: "class".into(),
        elements: vec![StructField {
            name: "any".into(),
            field_type: TypeDescriptor::Boolean,
        }],
    };
    let any_struct = TypeDescriptor::Struct {
        name: "Any".into(),
        elements: vec![StructField {
            name: "self".into(),
            field_type: TypeDescriptor::Boolean,
        }],
    };
    let mut ir = MoonIr::new_v3("pact-5.0.0", "5.0.0", "0.21.0");
    ir.descriptors.insert("d0".into(), crate_struct.clone());
    ir.descriptors.insert("d1".into(), class_struct.clone());
    ir.descriptors.insert("d2".into(), any_struct.clone());
    ir.circuits = vec![simple_circuit(
        "default",
        vec![
            Argument {
                name: "self".into(),
                arg_type: crate_struct,
            },
            Argument {
                name: "crate".into(),
                arg_type: class_struct,
            },
            Argument {
                name: "super".into(),
                arg_type: any_struct,
            },
        ],
        TypeDescriptor::Boolean,
    )];
    ir.constructor.register_operations = vec!["default".into()];

    let typed = wrap_ir("self", "in", ir);
    for lang in ALL_LANGS {
        emit(&typed, lang).unwrap_or_else(|e| panic!("keyword contract failed for {lang:?}: {e}"));
    }

    let rust = emit(&typed, Lang::Rust).unwrap().source;
    syn::parse_file(&rust).expect("contract_name=self Rust must parse");
    for illegal in ["r#self", "r#Self", "r#crate", "r#super"] {
        assert!(
            !rust.contains(illegal),
            "Rust emitted illegal `{illegal}`:\n{rust}"
        );
    }
    // The contract struct sits inside a macro call, which the formatter
    // wraps by width, so compare with whitespace collapsed.
    let flat = rust.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(flat.contains("pub struct Self_"));
    assert!(rust.contains("pub struct crate_"));
    assert!(rust.contains("pub self_: bool"));

    let ts = emit(&typed, Lang::Ts).unwrap().source;
    assert!(ts.contains("export interface class_ {"));
    assert!(!ts.contains("export interface class {"));

    let swift = emit(&typed, Lang::Swift).unwrap().source;
    assert!(swift.contains("public final class Self_ {"));
    assert!(swift.contains("struct Any_ {"));
    assert!(swift.contains("struct class_ {"));
    assert!(swift.contains("public let self_: Bool"));

    let kt = emit(&typed, Lang::Kotlin).unwrap().source;
    assert!(kt.contains("package `in`.contracts.self"));
}

#[test]
fn adversarial_leading_digits_and_package_keywords() {
    // Leading-digit contract, package, struct, and circuit names + Go/Kotlin package keywords.
    let digit_struct = TypeDescriptor::Struct {
        name: "1bar".into(),
        elements: vec![StructField {
            name: "2baz".into(),
            field_type: u64_descriptor(),
        }],
    };
    let mut digit_ir = MoonIr::new_v3("pact-5.0.0", "5.0.0", "0.21.0");
    digit_ir
        .descriptors
        .insert("d0".into(), digit_struct.clone());
    digit_ir.circuits = vec![simple_circuit(
        "1foo",
        vec![Argument {
            name: "3qux".into(),
            arg_type: digit_struct,
        }],
        TypeDescriptor::Boolean,
    )];
    digit_ir.constructor.register_operations = vec!["1foo".into()];
    let digit_typed = wrap_ir("1demo", "9proj", digit_ir);

    for lang in ALL_LANGS {
        emit(&digit_typed, lang)
            .unwrap_or_else(|e| panic!("leading-digit emit failed for {lang:?}: {e}"));
    }
    let go_digit = emit(&digit_typed, Lang::Go).unwrap().source;
    assert!(go_digit.contains("package p1demo"));
    assert!(go_digit.contains("type N1demo struct"));
    assert!(go_digit.contains("type N1bar struct"));
    assert!(go_digit.contains("N2baz uint64"));
    assert!(go_digit.contains("func (cs *N1demoCircuits) N1foo("));

    let rb_digit = emit(&digit_typed, Lang::Ruby).unwrap().source;
    assert!(rb_digit.contains("module M1demo"));

    let kt_digit = emit(&digit_typed, Lang::Kotlin).unwrap().source;
    assert!(kt_digit.contains("package _9proj.contracts._1demo"));

    // Go package keyword escaping (`default` -> `package default_`).
    let mut pkg_kw_ir = MoonIr::new_v3("pact-5.0.0", "5.0.0", "0.21.0");
    pkg_kw_ir.circuits = vec![simple_circuit("run", Vec::new(), TypeDescriptor::Boolean)];
    pkg_kw_ir.constructor.register_operations = vec!["run".into()];
    let pkg_kw_typed = wrap_ir("default", "demo", pkg_kw_ir);
    let go_pkg_kw = emit(&pkg_kw_typed, Lang::Go).unwrap().source;
    assert!(go_pkg_kw.contains("package default_"));
}

#[test]
fn adversarial_separator_only_and_wildcard_rejected_as_empty_identifier() {
    for bad in ["---", "_", "???"] {
        let mut ir = MoonIr::new_v3("pact-5.0.0", "5.0.0", "0.21.0");
        ir.circuits = vec![simple_circuit(bad, Vec::new(), TypeDescriptor::Boolean)];
        ir.constructor.register_operations = vec![bad.into()];
        let typed = wrap_ir("demo", "proj", ir);
        for lang in ALL_LANGS {
            let err = emit(&typed, lang).unwrap_err();
            assert!(
                matches!(
                    err,
                    CodegenError::Core(
                        moonproof_codegen_core::CodegenError::EmptyIdentifier { .. }
                    )
                ),
                "expected EmptyIdentifier for circuit `{bad}` in {lang:?}, got {err:?}"
            );
        }
    }
}

#[test]
fn adversarial_wire_string_escaping_dollar_quotes_and_backslash() {
    let tricky_struct = TypeDescriptor::Struct {
        name: "fee-info".into(),
        elements: vec![
            StructField {
                name: "pay$fee".into(),
                field_type: u64_descriptor(),
            },
            StructField {
                name: "user's-key".into(),
                field_type: TypeDescriptor::Bytes { length: 32 },
            },
            StructField {
                name: "foo\\(bar)".into(),
                field_type: TypeDescriptor::Boolean,
            },
        ],
    };
    let tricky_enum = TypeDescriptor::Enum {
        name: "wire-tag".into(),
        elements: vec!["tag$one".into(), "say\"hi\"".into()],
    };
    let mut ir = MoonIr::new_v3("pact-5.0.0", "5.0.0", "0.21.0");
    ir.descriptors.insert("d0".into(), tricky_struct.clone());
    ir.descriptors.insert("d1".into(), tricky_enum.clone());
    ir.circuits = vec![simple_circuit(
        "charge$fee",
        vec![Argument {
            name: "info".into(),
            arg_type: tricky_struct,
        }],
        tricky_enum,
    )];
    ir.constructor.register_operations = vec!["charge$fee".into()];
    let typed = wrap_ir("wire-esc", "demo", ir);

    for lang in ALL_LANGS {
        emit(&typed, lang)
            .unwrap_or_else(|e| panic!("wire string escaping failed for {lang:?}: {e}"));
    }

    let rust = emit(&typed, Lang::Rust).unwrap().source;
    syn::parse_file(&rust).expect("wire-escaped Rust must parse");

    let dart = emit(&typed, Lang::Dart).unwrap().source;
    assert!(
        dart.contains("'pay\\$fee'"),
        "Dart failed to escape `$`:\n{dart}"
    );
    assert!(
        dart.contains("'user\\'s-key'"),
        "Dart failed to escape `'`:\n{dart}"
    );
    assert!(
        dart.contains("'charge\\$fee'"),
        "Dart failed to escape circuit `$`:\n{dart}"
    );

    let kt = emit(&typed, Lang::Kotlin).unwrap().source;
    assert!(
        kt.contains("\"pay\\$fee\""),
        "Kotlin failed to escape `$`:\n{kt}"
    );
    assert!(
        kt.contains("\"charge\\$fee\""),
        "Kotlin failed to escape circuit `$`:\n{kt}"
    );
    assert!(
        kt.contains("\"say\\\"hi\\\"\""),
        "Kotlin failed to escape `\"`:\n{kt}"
    );

    let swift = emit(&typed, Lang::Swift).unwrap().source;
    assert!(
        swift.contains("\"foo\\\\(bar)\""),
        "Swift failed to escape `\\(`:\n{swift}"
    );
    assert!(
        swift.contains("\"say\\\"hi\\\"\""),
        "Swift failed to escape `\"`:\n{swift}"
    );

    let ts = emit(&typed, Lang::Ts).unwrap().source;
    assert!(
        ts.contains("| \"say\\\"hi\\\"\""),
        "TS enum failed to escape `\"`:\n{ts}"
    );
    assert!(
        ts.contains("\"foo\\\\(bar)\": boolean;"),
        "TS struct failed to escape `\\(`:\n{ts}"
    );
}

#[test]
fn adversarial_kotlin_two_tuple_emits_pair() {
    let pair_in = TypeDescriptor::Tuple {
        types: vec![TypeDescriptor::Boolean, u64_descriptor()],
    };
    let pair_out = TypeDescriptor::Tuple {
        types: vec![
            TypeDescriptor::Bytes { length: 32 },
            TypeDescriptor::Boolean,
        ],
    };
    let mut ir = MoonIr::new_v3("pact-5.0.0", "5.0.0", "0.21.0");
    ir.circuits = vec![simple_circuit(
        "swap-pair",
        vec![Argument {
            name: "input".into(),
            arg_type: pair_in,
        }],
        pair_out,
    )];
    ir.constructor.register_operations = vec!["swap-pair".into()];
    let typed = wrap_ir("tuple-demo", "demo", ir);

    let kt = emit(&typed, Lang::Kotlin).unwrap().source;
    assert!(
        kt.contains("Pair<Boolean, ULong>"),
        "Kotlin missing Pair<Boolean, ULong>:\n{kt}"
    );
    assert!(
        !kt.contains("Triple<Boolean, ULong>"),
        "Kotlin must not emit 2-arg Triple:\n{kt}"
    );
}

#[test]
fn adversarial_dart_enum_forbidden_members_escaped() {
    let dart_enum = TypeDescriptor::Enum {
        name: "kind".into(),
        elements: vec![
            "values".into(),
            "index".into(),
            "name".into(),
            "hashCode".into(),
            "runtimeType".into(),
            "toString".into(),
            "toMoonproofValue".into(),
            "active".into(),
        ],
    };
    let mut ir = MoonIr::new_v3("pact-5.0.0", "5.0.0", "0.21.0");
    ir.descriptors.insert("d0".into(), dart_enum.clone());
    ir.circuits = vec![simple_circuit("get-kind", Vec::new(), dart_enum)];
    ir.constructor.register_operations = vec!["get-kind".into()];
    let typed = wrap_ir("dart-enum", "demo", ir);

    let dart = emit(&typed, Lang::Dart).unwrap().source;
    for expected in [
        "values_('values')",
        "index_('index')",
        "name_('name')",
        "hashCode_('hashCode')",
        "runtimeType_('runtimeType')",
        "toString_('toString')",
        "toMoonproofValue_('toMoonproofValue')",
        "active('active')",
        "MoonproofStr(wireName)",
    ] {
        assert!(
            dart.contains(expected),
            "Dart enum missing `{expected}`:\n{dart}"
        );
    }
}

#[test]
fn adversarial_ts_witness_name_map_and_struct_wire_keys() {
    let note_record = TypeDescriptor::Struct {
        name: "note-record".into(),
        elements: vec![StructField {
            name: "guard-key".into(),
            field_type: TypeDescriptor::Bytes { length: 32 },
        }],
    };
    let mut ir = MoonIr::new_v3("pact-5.0.0", "5.0.0", "0.21.0");
    ir.descriptors.insert("d0".into(), note_record.clone());
    ir.witnesses = vec![
        Witness {
            name: "read-secret".into(),
            arguments: vec![Argument {
                name: "slot-id".into(),
                arg_type: u64_descriptor(),
            }],
            result_type: note_record.clone(),
        },
        Witness {
            name: "plainWitness".into(),
            arguments: Vec::new(),
            result_type: TypeDescriptor::Boolean,
        },
    ];
    ir.circuits = vec![simple_circuit(
        "use-note",
        vec![Argument {
            name: "note".into(),
            arg_type: note_record,
        }],
        TypeDescriptor::Boolean,
    )];
    ir.constructor.register_operations = vec!["use-note".into()];
    let typed = wrap_ir("witness-demo", "demo", ir);

    let ts = emit(&typed, Lang::Ts).unwrap().source;
    for expected in [
        "export interface NoteRecord {\n  \"guard-key\": Uint8Array;\n}",
        "static readonly WITNESS_NAME_MAP: Record<string, string> = {",
        "\"read-secret\": \"readSecret\",",
        "WitnessDemo.WITNESS_NAME_MAP[witnessName] ?? witnessName",
        "Object.entries(WitnessDemo.WITNESS_NAME_MAP).map(([wire, prop]) => [prop, wire])",
        "([name, fn]) => [toWire[name] ?? name,",
        "readSecret(privateState: PS, slotId: bigint): [PS, NoteRecord];",
        "\"read-secret\"(privateState: PS, slotId: bigint):",
    ] {
        assert!(ts.contains(expected), "TS missing `{expected}`:\n{ts}");
    }
}

#[test]
fn adversarial_reserved_and_sibling_method_collisions_rejected() {
    // 1. Reserved handle method `as_account` / `asAccount` / `AsAccount`.
    let mut ir = MoonIr::new_v3("pact-5.0.0", "5.0.0", "0.21.0");
    ir.circuits = vec![simple_circuit(
        "as_account",
        Vec::new(),
        TypeDescriptor::Boolean,
    )];
    ir.constructor.register_operations = vec!["as_account".into()];
    let typed = wrap_ir("res-demo", "demo", ir);
    for lang in [
        Lang::Python,
        Lang::Ruby,
        Lang::Kotlin,
        Lang::Swift,
        Lang::Dart,
        Lang::Go,
        Lang::Csharp,
    ] {
        let err = emit(&typed, lang).unwrap_err();
        assert!(
            matches!(
                err,
                CodegenError::Core(moonproof_codegen_core::CodegenError::IdentifierClash(_))
            ),
            "expected reserved-circuit clash for `as_account` in {lang:?}, got {err:?}"
        );
    }

    // 2. Sibling method clash (`foo` generates `prove_foo` / `proveFoo` / `ProveFoo`).
    let mut sib_ir = MoonIr::new_v3("pact-5.0.0", "5.0.0", "0.21.0");
    sib_ir.circuits = vec![
        simple_circuit("foo", Vec::new(), TypeDescriptor::Boolean),
        simple_circuit("prove_foo", Vec::new(), TypeDescriptor::Boolean),
    ];
    sib_ir.constructor.register_operations = vec!["foo".into(), "prove_foo".into()];
    let sib_typed = wrap_ir("sib-demo", "demo", sib_ir);
    for lang in [
        Lang::Rust,
        Lang::Python,
        Lang::Ruby,
        Lang::Kotlin,
        Lang::Swift,
        Lang::Dart,
        Lang::Go,
        Lang::Csharp,
    ] {
        let err = emit(&sib_typed, lang).unwrap_err();
        assert!(
            matches!(
                err,
                CodegenError::Core(moonproof_codegen_core::CodegenError::IdentifierClash(_))
            ),
            "expected handle sibling clash in {lang:?}, got {err:?}"
        );
    }
}
