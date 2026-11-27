//! Per-fixture Kotlin emit gate. Drops the emitted `<name>.kt`
//! alongside a stub `Stubs.kt` declaring the `uniffi.moonproof`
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

const STUBS: &str = r#"package uniffi.moonproof

interface Witnesses

// Variant names and field types are copied from the checked-in
// uniffi-bindgen output at
// `bindings/ffi/kotlin/src/main/kotlin/uniffi/moonproof/moonproof.kt`.
// `Int` and `Object` are nested in the sealed class, so they do not
// collide with `kotlin.Int` / `kotlin.Any`.
sealed class RuntimeValue {
    object Null : RuntimeValue()
    data class Bool(val value: Boolean) : RuntimeValue()
    data class Int(val value: String) : RuntimeValue()
    data class Bytes(val value: ByteArray) : RuntimeValue()
    data class Str(val value: String) : RuntimeValue()
    data class Array(val items: List<RuntimeValue>) : RuntimeValue()
    data class Object(val entries: List<RuntimeValueEntry>) : RuntimeValue()
}

data class RuntimeValueEntry(val key: String, val value: RuntimeValue)

data class JubjubPoint(val x: ByteArray, val y: ByteArray)
data class Secp256k1Point(val x: ByteArray, val y: ByteArray, val identity: Boolean)
data class Secp256r1Point(val x: ByteArray, val y: ByteArray, val identity: Boolean)
data class Curve25519Point(val x: ByteArray, val y: ByteArray)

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
    // Decimal string, not a ULong — the ledger counter is u128 and the
    // FFI has no 128-bit type. Matches `read_counter_field` in
    // crates/ffi/src/contract_state.rs.
    fun readCounterField(index: UInt): String = "0"
    fun readCellField(index: UInt): RuntimeValue = RuntimeValue.Null
    fun readMapField(index: UInt): List<MapEntry> = emptyList()
    fun readSetField(index: UInt): List<RuntimeValue> = emptyList()
    fun readListField(index: UInt): List<RuntimeValue> = emptyList()
    fun readMerkleTreeField(index: UInt): MerkleTreeSnapshot = MerkleTreeSnapshot(ByteArray(0), 0u)
    fun readHistoricMerkleTreeField(index: UInt): HistoricMerkleTreeSnapshot =
        HistoricMerkleTreeSnapshot(MerkleTreeSnapshot(ByteArray(0), 0u), emptyList())
}

class Receipt
"#;

const SDK_STUBS: &str = r#"package io.moonproof

import uniffi.moonproof.IrExecutable
import uniffi.moonproof.Receipt
import uniffi.moonproof.RuntimeValue
import uniffi.moonproof.Witnesses

data class CircuitContext(
    val contractAddressBytes: ByteArray,
    val contractStateBytes: ByteArray,
    val privateState: Any,
    val coinPublicKeyBytes: ByteArray,
    val currentTimeSecs: Long,
    val ledgerParametersBytes: ByteArray? = null,
)

data class CircuitResults(
    val result: Any,
    val context: CircuitContext,
    val inputBytes: ByteArray,
    val outputBytes: ByteArray,
)

data class ConstructorContext(
    val initialPrivateState: Any,
    val coinPublicKeyBytes: ByteArray,
    val signingKeyBytes: ByteArray? = null,
)

data class ConstructorResult(
    val initialContractStateBytes: ByteArray,
    val initialPrivateState: Any,
)

suspend fun IrExecutable.runInitialize(ctx: ConstructorContext, args: RuntimeValue): ConstructorResult =
    ConstructorResult(ByteArray(0), RuntimeValue.Null)

suspend fun IrExecutable.runCircuit(circuitName: String, ctx: CircuitContext, args: RuntimeValue): CircuitResults =
    CircuitResults(RuntimeValue.Null, ctx, ByteArray(0), ByteArray(0))

open class ContractHandle(val contract: Contract) : AutoCloseable {
    val address: String get() = contract.address
    val name: String get() = contract.name
    suspend fun state(): Map<String, Any?> = contract.state()
    suspend fun privateState(): Any? = contract.privateState()
    suspend fun publicState(): ByteArray = contract.publicState()
    override fun close() = contract.close()
}

class Contract : AutoCloseable {
    val address: String get() = ""
    val name: String get() = ""
    fun asAccount(name: String): Contract = this
    suspend fun call(circuit: String, vararg args: Any?): Any? = null
    suspend fun tx(circuit: String, vararg args: Any?): Receipt = Receipt()
    suspend fun prove(circuit: String, vararg args: Any?): ByteArray = ByteArray(0)
    suspend fun merklePath(field: String, leaf: Any?, index: ULong? = null): RuntimeValue? = null
    suspend fun read(field: String): Any? = null
    suspend fun readLong(field: String): Long = 0L
    suspend fun state(): Map<String, Any?> = emptyMap()
    suspend fun privateState(): Any? = null
    suspend fun publicState(): ByteArray = ByteArray(0)
    override fun close() {}
}

class Chain : AutoCloseable {
    suspend fun deploy(
        contract: String,
        account: String? = null,
        args: Any? = null,
        privateState: Any? = null,
        witnesses: Witnesses? = null,
    ): Contract = Contract()
    suspend fun join(
        contract: String,
        address: String,
        privateState: Any? = null,
        witnesses: Witnesses? = null,
    ): Contract = Contract()
    override fun close() {}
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
    std::fs::write(root.join("SdkStubs.kt"), SDK_STUBS).unwrap();
    std::fs::write(root.join(out.source_filename), out.source).unwrap();

    // `-d` wants a directory (or a .jar); `/dev/null` makes kotlinc
    // exit non-zero with "directory not found" before it reports any
    // real diagnostic, so classes go to a scratch subdir instead.
    let classes = root.join("classes");
    let status = Command::new("kotlinc")
        .arg("-d")
        .arg(&classes)
        .arg("-Werror")
        .arg(root.join("Stubs.kt"))
        .arg(root.join("SdkStubs.kt"))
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

#[test]
#[ignore = "shells out to kotlinc; opt in with --ignored"]
fn curve_points_kotlin_compiles() {
    check_one("curve_points");
}
