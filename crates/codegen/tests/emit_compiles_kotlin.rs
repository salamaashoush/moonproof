//! Per-fixture Kotlin emit gate. Drops the emitted `<name>.kt`
//! alongside a stub `Stubs.kt` declaring the `moonproof.runtime`
//! surface (the real surface comes from uniffi-bindgen-kotlin against
//! the cdylib; for a syntax/type gate, hand-rolled stubs match
//! signatures only). Runs `kotlinc` to compile both.
//!
//! Gated `#[ignore]`. Skips gracefully when `kotlinc` is missing.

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

const STUBS: &str = r#"package moonproof.runtime

interface Witnesses

sealed class RuntimeValue {
    object Null : RuntimeValue()
    data class Bool(val value: Boolean) : RuntimeValue()
    data class IntValue(val value: String) : RuntimeValue()
    data class Bytes(val value: ByteArray) : RuntimeValue()
    data class Str(val value: String) : RuntimeValue()
    data class Array(val items: List<RuntimeValue>) : RuntimeValue()
    data class ObjectValue(val entries: List<Pair<String, RuntimeValue>>) : RuntimeValue()
}

data class MapEntry(val key: RuntimeValue, val value: RuntimeValue)
data class MerkleTreeSnapshot(val root: ByteArray, val height: UInt)
data class HistoricMerkleTreeSnapshot(val live: MerkleTreeSnapshot, val history: List<MerkleTreeSnapshot>)

class LedgerSchemasHandle

data class ConstructorContextRecord(
    val initialPrivateState: RuntimeValue,
    val coinPublicKeyBytes: ByteArray,
    val signingKeyBytes: ByteArray?,
)

data class CircuitCallContextRecord(
    val contractAddressBytes: ByteArray,
    val privateState: RuntimeValue,
    val coinPublicKeyBytes: ByteArray,
    val currentTimeSecs: Long,
    val ledgerParametersBytes: ByteArray?,
)

data class InitializeResultRecord(
    val initialContractStateBytes: ByteArray,
    val initialPrivateState: RuntimeValue,
)

data class ExecuteCircuitResultRecord(
    val nextContractStateBytes: ByteArray,
    val nextPrivateState: RuntimeValue,
    val result: RuntimeValue,
    val inputBytes: ByteArray,
    val outputBytes: ByteArray,
)

class IrExecutable {
    companion object {
        fun fromCborSlice(cbor: ByteArray, witnesses: Witnesses): IrExecutable = IrExecutable()
    }
    fun ledgerSchemas(): LedgerSchemasHandle = LedgerSchemasHandle()
    suspend fun initialize(ctx: ConstructorContextRecord, args: RuntimeValue): InitializeResultRecord =
        InitializeResultRecord(ByteArray(0), RuntimeValue.Null)
    suspend fun executeCircuit(name: String, ctx: CircuitCallContextRecord, state: ByteArray, args: RuntimeValue): ExecuteCircuitResultRecord =
        ExecuteCircuitResultRecord(ByteArray(0), RuntimeValue.Null, RuntimeValue.Null, ByteArray(0), ByteArray(0))
}

class ContractStateHandle {
    companion object {
        fun fromBytes(state: ByteArray): ContractStateHandle = ContractStateHandle()
        fun fromBytesWithSchemas(state: ByteArray, schemas: LedgerSchemasHandle): ContractStateHandle = ContractStateHandle()
    }
    fun readCounterField(index: UInt): ULong = 0u
    fun readCellField(index: UInt): RuntimeValue = RuntimeValue.Null
    fun readMapField(index: UInt): List<MapEntry> = emptyList()
    fun readSetField(index: UInt): List<RuntimeValue> = emptyList()
    fun readListField(index: UInt): List<RuntimeValue> = emptyList()
    fun readMerkleTreeField(index: UInt): MerkleTreeSnapshot = MerkleTreeSnapshot(ByteArray(0), 0u)
    fun readHistoricMerkleTreeField(index: UInt): HistoricMerkleTreeSnapshot =
        HistoricMerkleTreeSnapshot(MerkleTreeSnapshot(ByteArray(0), 0u), emptyList())
}
"#;

fn check_one(name: &str) {
    if Command::new("kotlinc").arg("-version").output().is_err() {
        eprintln!("kotlinc not on PATH; skipping");
        return;
    }

    let typed = load_typed_contract_ir(name, &fixture_dir(name)).unwrap();
    let out = emit(&typed, Lang::Kotlin).unwrap();

    let scratch = tempfile::tempdir().expect("tempdir");
    let root = scratch.path();
    std::fs::write(root.join("Stubs.kt"), STUBS).unwrap();
    std::fs::write(root.join(out.source_filename), out.source).unwrap();

    let status = Command::new("kotlinc")
        .args(["-d", "/dev/null", "-Werror"])
        .arg(root.join("Stubs.kt"))
        .arg(root.join(format!("{name}.kt")))
        .status()
        .expect("kotlinc");
    assert!(
        status.success(),
        "emitted Kotlin source for `{name}` failed kotlinc (scratch dir: {})",
        root.display()
    );
}

#[test]
#[ignore = "shells out to kotlinc; opt in with --ignored"]
fn counter_kotlin_compiles() {
    check_one("counter");
}

#[test]
#[ignore = "shells out to kotlinc; opt in with --ignored"]
fn registry_kotlin_compiles() {
    check_one("registry");
}

#[test]
#[ignore = "shells out to kotlinc; opt in with --ignored"]
fn mint_kotlin_compiles() {
    check_one("mint");
}

#[test]
#[ignore = "shells out to kotlinc; opt in with --ignored"]
fn vault_kotlin_compiles() {
    check_one("vault");
}
