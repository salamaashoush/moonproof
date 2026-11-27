//! Per-fixture Swift emit gate. Drops the emitted `<name>.swift`
//! into a fake `Moonproof` module (a single Swift file
//! declaring the surface) and runs `swiftc -typecheck`.
//!
//! Gated `#[ignore]`. Skips gracefully when `swiftc` is missing.

use std::path::PathBuf;
use std::process::Command;

use moonproof_codegen::{emit, Lang};
use moonproof_codegen_core::load_typed_contract_ir;

fn workspace_root() -> PathBuf {
    let mut p = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    p.pop();
    p.pop();
    p
}

fn fixture_dir(name: &str) -> PathBuf {
    let mut p = workspace_root();
    p.push("crates/test-fixtures/contracts");
    p.push(name);
    p
}

const STUBS: &str = r#"import Foundation

public protocol Witnesses: AnyObject {}

public enum RuntimeValue {
    case null
    case bool(value: Bool)
    case int(value: String)
    case bytes(value: Data)
    case str(value: String)
    case array(items: [RuntimeValue])
    case object(entries: [RuntimeValueEntry])
}

public struct RuntimeValueEntry {
    public var key: String
    public var value: RuntimeValue
    public init(key: String, value: RuntimeValue) {
        self.key = key
        self.value = value
    }
}

public struct JubjubPoint { public var x: Data; public var y: Data }
public struct Secp256k1Point { public var x: Data; public var y: Data; public var identity: Bool }
public struct Secp256r1Point { public var x: Data; public var y: Data; public var identity: Bool }
public struct Curve25519Point { public var x: Data; public var y: Data }

public struct MapEntry { public let key: RuntimeValue; public let value: RuntimeValue }
public struct MerkleTreeSnapshot { public let root: Data; public let height: UInt32 }
public struct HistoricMerkleTreeSnapshot {
    public let live: MerkleTreeSnapshot
    public let history: [MerkleTreeSnapshot]
}

public final class LedgerSchemasHandle {}

public struct ConstructorContextRecord {
    public let initialPrivateState: RuntimeValue
    public let coinPublicKeyBytes: Data
    public let signingKeyBytes: Data?
    public init(initialPrivateState: RuntimeValue, coinPublicKeyBytes: Data, signingKeyBytes: Data?) {
        self.initialPrivateState = initialPrivateState
        self.coinPublicKeyBytes = coinPublicKeyBytes
        self.signingKeyBytes = signingKeyBytes
    }
}

public struct CircuitCallContextRecord {
    public let contractAddressBytes: Data
    public let privateState: RuntimeValue
    public let coinPublicKeyBytes: Data
    public let currentTimeSecs: Int64
    public let ledgerParametersBytes: Data?
    public init(contractAddressBytes: Data, privateState: RuntimeValue, coinPublicKeyBytes: Data, currentTimeSecs: Int64, ledgerParametersBytes: Data?) {
        self.contractAddressBytes = contractAddressBytes
        self.privateState = privateState
        self.coinPublicKeyBytes = coinPublicKeyBytes
        self.currentTimeSecs = currentTimeSecs
        self.ledgerParametersBytes = ledgerParametersBytes
    }
}

public struct InitializeResultRecord {
    public let initialContractStateBytes: Data
    public let initialPrivateState: RuntimeValue
}

public struct ExecuteCircuitResultRecord {
    public let nextContractStateBytes: Data
    public let nextPrivateState: RuntimeValue
    public let result: RuntimeValue
    public let inputBytes: Data
    public let outputBytes: Data
}

public final class IrExecutable {
    public static func fromCborSlice(cbor: Data, witnesses: any Witnesses) throws -> IrExecutable { IrExecutable() }
    public func ledgerSchemas() -> LedgerSchemasHandle { LedgerSchemasHandle() }
    public func initialize(ctx: ConstructorContextRecord, args: RuntimeValue) async throws -> InitializeResultRecord {
        InitializeResultRecord(initialContractStateBytes: Data(), initialPrivateState: .null)
    }
    public func executeCircuit(circuitName: String, ctx: CircuitCallContextRecord, contractStateBytes: Data, args: RuntimeValue) async throws -> ExecuteCircuitResultRecord {
        ExecuteCircuitResultRecord(nextContractStateBytes: Data(), nextPrivateState: .null, result: .null, inputBytes: Data(), outputBytes: Data())
    }
}

public final class ContractStateHandle {
    public static func fromBytes(bytes: Data) throws -> ContractStateHandle { ContractStateHandle() }
    public static func fromBytesWithSchemas(bytes: Data, schemas: LedgerSchemasHandle) throws -> ContractStateHandle { ContractStateHandle() }
    public func readCounterField(index: UInt32) throws -> String { "0" }
    public func readCellField(index: UInt32) throws -> RuntimeValue { .null }
    public func readMapField(index: UInt32) throws -> [MapEntry] { [] }
    public func readSetField(index: UInt32) throws -> [RuntimeValue] { [] }
    public func readListField(index: UInt32) throws -> [RuntimeValue] { [] }
    public func readMerkleTreeField(index: UInt32) throws -> MerkleTreeSnapshot { MerkleTreeSnapshot(root: Data(), height: 0) }
    public func readHistoricMerkleTreeField(index: UInt32) throws -> HistoricMerkleTreeSnapshot {
        HistoricMerkleTreeSnapshot(live: MerkleTreeSnapshot(root: Data(), height: 0), history: [])
    }
}

public final class Artifact {}

public func artifactFromBytes(name: String, runtimeIr: Data, verifierKeys: [String: Data]) throws -> Artifact {
    Artifact()
}

public struct CircuitContext {
    public var contractAddressBytes: Data
    public var contractStateBytes: Data
    public var privateState: Any
    public var coinPublicKeyBytes: Data
    public var currentTimeSecs: Int64
    public var ledgerParametersBytes: Data?
}

public struct CircuitResults {
    public var result: Any
    public var context: CircuitContext
    public var inputBytes: Data
    public var outputBytes: Data
}

public struct ConstructorContext {
    public var initialPrivateState: Any
    public var coinPublicKeyBytes: Data
    public var signingKeyBytes: Data?
}

public struct ConstructorResult {
    public var initialContractStateBytes: Data
    public var initialPrivateState: Any
}

public final class Receipt {}

public enum TestkitError: Error {
    case Call(contract: String, circuit: String, details: String)
}

public final class Contract {
    public func address() -> String { "" }
    public func name() -> String { "" }
    public func asAccount(name: String) throws -> Contract { self }
    public func call(circuit: String, args: [RuntimeValue]) async throws -> RuntimeValue { .null }
    public func tx(circuit: String, args: [RuntimeValue]) async throws -> Receipt { Receipt() }
    public func prove(circuit: String, args: [RuntimeValue]) async throws -> Data { Data() }
    public func read(field: String) async throws -> RuntimeValue { .null }
    public func readInt64(_ field: String) async throws -> Int64 { 0 }
    public func merklePath(field: String, leaf: RuntimeValue, index: UInt64?) async throws -> RuntimeValue? { nil }
    public func state() async throws -> RuntimeValue { .null }
    public func privateState() async throws -> RuntimeValue { .null }
    public func publicState() async throws -> Data { Data() }
}

public final class Chain {
    public func deploy(
        _ contract: String,
        as account: String? = nil,
        args: RuntimeValue? = nil,
        privateState: RuntimeValue? = nil,
        witnesses: Witnesses? = nil
    ) async throws -> Contract { Contract() }
    public func deploy(
        _ artifact: Artifact,
        as account: String? = nil,
        args: RuntimeValue? = nil,
        privateState: RuntimeValue? = nil,
        witnesses: Witnesses? = nil
    ) async throws -> Contract { Contract() }
    public func join(
        _ contract: String,
        address: String,
        privateState: RuntimeValue? = nil,
        witnesses: Witnesses? = nil
    ) async throws -> Contract { Contract() }
    public func join(
        _ artifact: Artifact,
        address: String,
        privateState: RuntimeValue? = nil,
        witnesses: Witnesses? = nil
    ) async throws -> Contract { Contract() }
}
"#;

fn check_one(name: &str) {
    if Command::new("swiftc").arg("--version").output().is_err() {
        eprintln!("swiftc not on PATH; skipping");
        return;
    }

    let typed = load_typed_contract_ir(name, &fixture_dir(name)).unwrap();
    let out = emit(&typed, Lang::Swift).unwrap();

    let scratch = tempfile::tempdir().expect("tempdir");
    let root = scratch.path();
    // Drop the `import Moonproof` line — the stubs live in
    // the same compile unit so the import would fail to resolve.
    let rewritten = out
        .source
        .replace("import Moonproof\n", "")
        .replace("import Moonproof", "");
    std::fs::write(root.join("Stubs.swift"), STUBS).unwrap();
    std::fs::write(root.join(out.source_filename), rewritten).unwrap();

    let mut cmd = if cfg!(target_os = "macos")
        && Command::new("xcrun")
            .args(["--find", "swiftc"])
            .output()
            .is_ok_and(|o| o.status.success())
    {
        let mut c = Command::new("xcrun");
        c.arg("swiftc");
        c
    } else {
        Command::new("swiftc")
    };
    let status = cmd
        .args(["-typecheck"])
        .arg(root.join("Stubs.swift"))
        .arg(root.join(format!("{name}.swift")))
        .status()
        .expect("swiftc -typecheck");
    assert!(
        status.success(),
        "emitted Swift source for `{name}` failed `swiftc -typecheck` (scratch dir: {})",
        root.display()
    );
}

#[test]
#[ignore = "shells out to swiftc; opt in with --ignored"]
fn counter_swift_compiles() {
    check_one("counter");
}

#[test]
#[ignore = "shells out to swiftc; opt in with --ignored"]
fn registry_swift_compiles() {
    check_one("registry");
}

#[test]
#[ignore = "shells out to swiftc; opt in with --ignored"]
fn mint_swift_compiles() {
    check_one("mint");
}

#[test]
#[ignore = "shells out to swiftc; opt in with --ignored"]
fn vault_swift_compiles() {
    check_one("vault");
}

#[test]
#[ignore = "shells out to swiftc; opt in with --ignored"]
fn curve_points_swift_compiles() {
    check_one("curve_points");
}

#[test]
#[ignore = "shells out to swiftc; opt in with --ignored"]
fn all_fixtures_compile_together_without_symbol_collisions() {
    if Command::new("swiftc").arg("--version").output().is_err() {
        eprintln!("swiftc not on PATH; skipping");
        return;
    }

    let scratch = tempfile::tempdir().expect("tempdir");
    let root = scratch.path();
    std::fs::write(root.join("Stubs.swift"), STUBS).unwrap();

    let mut files = vec![root.join("Stubs.swift")];
    for name in ["counter", "registry", "mint", "vault", "curve_points"] {
        let typed = load_typed_contract_ir(name, &fixture_dir(name)).unwrap();
        let out = emit(&typed, Lang::Swift).unwrap();
        let rewritten = out
            .source
            .replace("import Moonproof\n", "")
            .replace("import Moonproof", "");
        let path = root.join(out.source_filename);
        std::fs::write(&path, rewritten).unwrap();
        files.push(path);
    }

    let mut cmd = if cfg!(target_os = "macos")
        && Command::new("xcrun")
            .args(["--find", "swiftc"])
            .output()
            .is_ok_and(|o| o.status.success())
    {
        let mut c = Command::new("xcrun");
        c.arg("swiftc");
        c
    } else {
        Command::new("swiftc")
    };
    cmd.arg("-typecheck");
    for f in &files {
        cmd.arg(f);
    }
    let status = cmd.status().expect("swiftc -typecheck");
    assert!(
        status.success(),
        "multi-contract Swift emit failed `swiftc -typecheck` (scratch dir: {})",
        root.display()
    );
}
