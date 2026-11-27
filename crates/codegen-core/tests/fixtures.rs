//! Validation gate: every `TypeDescriptor` in the moonproof contract
//! fixtures must resolve to a Rust binding via the type-mapping
//! pipeline.  Unmapped descriptors hard-error here long before
//! anyone runs `moonproof codegen` on a real contract.

use std::path::PathBuf;

use moonproof_codegen_core::{load_typed_contract_ir, BindingKind, BindingModel, TypedContractIR};

fn fixture_dir(name: &str) -> PathBuf {
    let mut p = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    p.pop();
    p.push("test-fixtures/contracts");
    p.push(name);
    p
}

fn load(name: &str) -> TypedContractIR {
    load_typed_contract_ir(name, &fixture_dir(name))
        .unwrap_or_else(|e| panic!("loading {name}: {e}"))
}

#[test]
fn counter_resolves() {
    let t = load("counter");
    assert_eq!(t.runtime_ir.circuits.len(), 1);
    assert_eq!(t.descriptor_bindings.len(), t.runtime_ir.descriptors.len());
    // Specifically verify the load-bearing descriptors.
    assert_eq!(
        t.descriptor_bindings.get("0").unwrap().rendered,
        "u16",
        "Uint<0..65535>"
    );
    assert_eq!(
        t.descriptor_bindings.get("1").unwrap().rendered,
        "u64",
        "Uint<0..u64::MAX>"
    );
    assert_eq!(t.descriptor_bindings.get("2").unwrap().rendered, "bool");
    assert_eq!(t.descriptor_bindings.get("3").unwrap().rendered, "[u8; 32]");
    let either = t.descriptor_bindings.get("4").unwrap();
    assert_eq!(either.rendered, "Either");
    assert!(matches!(either.kind, BindingKind::Struct(_)));
    assert_eq!(t.descriptor_bindings.get("10").unwrap().rendered, "u8");
}

#[test]
fn mint_resolves_every_descriptor() {
    let t = load("mint");
    assert_eq!(t.descriptor_bindings.len(), t.runtime_ir.descriptors.len());
    // ZswapCoinPublicKey + Either + ShieldedCoinInfo all generate
    // nominal struct decls.
    let zswap = t
        .descriptor_bindings
        .iter()
        .find_map(|(_, b)| match &b.kind {
            BindingKind::Struct(d) if d.ir_name == "ZswapCoinPublicKey" => Some(d),
            _ => None,
        })
        .expect("ZswapCoinPublicKey resolved");
    assert_eq!(zswap.fields.len(), 1);
    assert_eq!(zswap.fields[0].name, "bytes");
    assert_eq!(zswap.fields[0].binding.rendered, "[u8; 32]");
    let coin = t
        .descriptor_bindings
        .iter()
        .find_map(|(_, b)| match &b.kind {
            BindingKind::Struct(d) if d.ir_name == "ShieldedCoinInfo" => Some(d),
            _ => None,
        })
        .expect("ShieldedCoinInfo resolved");
    assert_eq!(coin.fields.len(), 3);
    assert!(coin.fields.iter().any(|f| f.name == "value"));
}

#[test]
fn registry_resolves_with_witness() {
    let t = load("registry");
    assert_eq!(t.runtime_ir.witnesses.len(), 1);
    assert_eq!(t.runtime_ir.witnesses[0].name, "localCount");
    assert_eq!(t.descriptor_bindings.len(), t.runtime_ir.descriptors.len());
}

#[test]
fn vault_resolves_field_and_vector() {
    let t = load("vault");
    assert_eq!(t.descriptor_bindings.len(), t.runtime_ir.descriptors.len());
    // Field descriptor renders as the opaque [u8; 32] bound declared
    // in types.toml.
    let field = t
        .descriptor_bindings
        .values()
        .find(|b| b.rendered == "[u8; 32]" && matches!(b.kind, BindingKind::Primitive));
    assert!(field.is_some(), "Field descriptor rendered as [u8; 32]");
    // Vector renders as `[T; N]`.
    let vector = t
        .descriptor_bindings
        .values()
        .find(|b| b.rendered.starts_with('[') && matches!(b.kind, BindingKind::Array));
    assert!(vector.is_some(), "Vector descriptor rendered as array");
}

#[test]
fn curve_points_resolves_every_point_to_its_host_type() {
    let t = load("curve_points");
    assert_eq!(t.descriptor_bindings.len(), t.runtime_ir.descriptors.len());
    let rendered: Vec<&str> = t
        .descriptor_bindings
        .values()
        .map(|b| b.rendered.as_str())
        .collect();
    for host in [
        "::moonproof::__codegen::runtime::JubjubPoint",
        "::moonproof::__codegen::runtime::Secp256k1Point",
        "::moonproof::__codegen::runtime::Secp256r1Point",
        "::moonproof::__codegen::runtime::Curve25519Point",
    ] {
        assert!(rendered.contains(&host), "{host} not among {rendered:?}");
    }
    let model = BindingModel::build(&t).unwrap();
    assert_eq!(
        model.curve_points,
        [
            "Curve25519Point",
            "JubjubPoint",
            "Secp256k1Point",
            "Secp256r1Point"
        ]
    );
    for circuit in &model.meta.provable_circuits {
        assert!(
            t.manifest.verifier_keys.contains_key(circuit),
            "verifier key missing for {circuit}"
        );
    }
}

#[test]
fn manifest_present_for_every_provable_circuit() {
    for name in ["counter", "mint", "vault", "registry"] {
        let t = load(name);
        for circuit in &t.runtime_ir.constructor.register_operations {
            assert!(
                t.manifest.verifier_keys.contains_key(circuit),
                "{name}: verifier key missing for {circuit}",
            );
            assert!(
                t.manifest.prover_keys.contains_key(circuit),
                "{name}: prover key missing for {circuit}",
            );
            assert!(
                t.manifest.zkir.contains_key(circuit),
                "{name}: bzkir missing for {circuit}",
            );
            // Every digest is a 64-char lowercase hex string.
            let v = &t.manifest.verifier_keys[circuit];
            assert_eq!(v.sha256.len(), 64);
            assert!(v.sha256.chars().all(|c| c.is_ascii_hexdigit()));
        }
    }
}

#[test]
fn typed_contract_ir_struct_names_capitalise() {
    let t = load("counter");
    assert_eq!(t.rust_struct_name(), "Counter");
    assert_eq!(t.deployed_struct_name(), "DeployedCounter");
    assert_eq!(t.witnesses_trait_name(), "CounterWitnesses");
}
