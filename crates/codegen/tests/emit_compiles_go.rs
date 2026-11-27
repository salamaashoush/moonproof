//! Per-fixture Go emit gate. Drops the emitted `<name>.go` into a
//! scratch module alongside a hand-written `runtimeffi/` stub package
//! that declares the FFI surface (just the type names + method
//! signatures the emitter references). Then runs `go vet ./...` —
//! type-checks the emit against the stubs.
//!
//! Gated `#[ignore]`. Skips gracefully when `go` is not on PATH.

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

const GO_MOD: &str = r"module emit_check

go 1.21
";

// Hand-rolled stub of moonproof-ffi's Go binding surface. The
// real binding is produced by uniffi-bindgen-go from the cdylib; for
// this gate we just need the type names + method signatures the
// emitter references so `go vet` can type-check the emit.
const RUNTIMEFFI_STUB: &str = r#"package runtimeffi

type Witnesses interface{}

// The shape uniffi-bindgen-go gives a Rust enum: an interface with a
// `Destroy()` marker, one struct per variant. Copied from the
// uniffi-bindgen-go output at `bindings/ffi/go/moonproof.go`.
// Spelled out here (rather than as a bare `interface{}`) so the gate
// rejects an emit that hands a host-typed value straight to an FFI
// parameter declared `RuntimeValue`.
type RuntimeValue interface{ Destroy() }

type RuntimeValueNull struct{}
type RuntimeValueBool struct{ Value bool }
type RuntimeValueInt struct{ Value string }
type RuntimeValueBytes struct{ Value []byte }
type RuntimeValueStr struct{ Value string }
type RuntimeValueArray struct{ Items []RuntimeValue }
type RuntimeValueObject struct{ Entries []RuntimeValueEntry }

type RuntimeValueEntry struct {
    Key   string
    Value RuntimeValue
}

func (RuntimeValueNull) Destroy()   {}
func (RuntimeValueBool) Destroy()   {}
func (RuntimeValueInt) Destroy()    {}
func (RuntimeValueBytes) Destroy()  {}
func (RuntimeValueStr) Destroy()    {}
func (RuntimeValueArray) Destroy()  {}
func (RuntimeValueObject) Destroy() {}

type JubjubPoint struct {
    X []byte
    Y []byte
}

type Secp256k1Point struct {
    X        []byte
    Y        []byte
    Identity bool
}

type Secp256r1Point struct {
    X        []byte
    Y        []byte
    Identity bool
}

type Curve25519Point struct {
    X []byte
    Y []byte
}

type MapEntry struct {
    Key   RuntimeValue
    Value RuntimeValue
}

type MerkleTreeSnapshot struct {
    Root   []byte
    Height uint32
}

type HistoricMerkleTreeSnapshot struct {
    Live    MerkleTreeSnapshot
    History []MerkleTreeSnapshot
}

type LedgerSchemasHandle struct{}

// `Option<Vec<u8>>` crosses uniffi-bindgen-go as `*[]byte`, so the
// optional fields are pointers here and the required ones are not.
type ConstructorContextRecord struct {
    InitialPrivateState RuntimeValue
    CoinPublicKeyBytes  []byte
    SigningKeyBytes     *[]byte
}

type CircuitCallContextRecord struct {
    ContractAddressBytes  []byte
    PrivateState          RuntimeValue
    CoinPublicKeyBytes    []byte
    CurrentTimeSecs       int64
    LedgerParametersBytes *[]byte
}

type InitializeResultRecord struct {
    InitialContractStateBytes []byte
    InitialPrivateState       RuntimeValue
}

type ExecuteCircuitResultRecord struct {
    NextContractStateBytes []byte
    NextPrivateState       RuntimeValue
    Result                 RuntimeValue
    InputBytes             []byte
    OutputBytes            []byte
}

type IrExecutable struct{}

func IrExecutableFromCborSlice(_ []byte, _ Witnesses) (*IrExecutable, error) {
    return &IrExecutable{}, nil
}
func (e *IrExecutable) LedgerSchemas() *LedgerSchemasHandle { return &LedgerSchemasHandle{} }
func (e *IrExecutable) Initialize(_ ConstructorContextRecord, _ RuntimeValue) (InitializeResultRecord, error) {
    return InitializeResultRecord{}, nil
}
func (e *IrExecutable) ExecuteCircuit(_ string, _ CircuitCallContextRecord, _ []byte, _ RuntimeValue) (ExecuteCircuitResultRecord, error) {
    return ExecuteCircuitResultRecord{}, nil
}

type ContractStateHandle struct{}

func ContractStateHandleFromBytes(_ []byte) (*ContractStateHandle, error) {
    return &ContractStateHandle{}, nil
}
func ContractStateHandleFromBytesWithSchemas(_ []byte, _ *LedgerSchemasHandle) (*ContractStateHandle, error) {
    return &ContractStateHandle{}, nil
}
// Every reader is `Result<T, ContractRuntimeError>` across the FFI, so
// uniffi-bindgen-go gives each a `(T, error)` return. The counter
// reader hands back a decimal string, not a uint64 — the ledger
// counter is u128 and the FFI has no 128-bit type.
func (h *ContractStateHandle) ReadCounterField(_ uint32) (string, error) { return "0", nil }
func (h *ContractStateHandle) ReadCellField(_ uint32) (RuntimeValue, error) {
    return RuntimeValueNull{}, nil
}
func (h *ContractStateHandle) ReadMapField(_ uint32) ([]MapEntry, error)      { return nil, nil }
func (h *ContractStateHandle) ReadSetField(_ uint32) ([]RuntimeValue, error)  { return nil, nil }
func (h *ContractStateHandle) ReadListField(_ uint32) ([]RuntimeValue, error) { return nil, nil }
func (h *ContractStateHandle) ReadMerkleTreeField(_ uint32) (MerkleTreeSnapshot, error) {
    return MerkleTreeSnapshot{}, nil
}
func (h *ContractStateHandle) ReadHistoricMerkleTreeField(_ uint32) (HistoricMerkleTreeSnapshot, error) {
    return HistoricMerkleTreeSnapshot{}, nil
}

type DeployOption func()
type Receipt struct{}
type Contract struct{}
type Chain struct{}

func AsUint64(_ RuntimeValue) (uint64, error) { return 0, nil }

func (c *Chain) DeployContract(_ string, _ ...DeployOption) (*Contract, error) {
    return &Contract{}, nil
}
func (c *Chain) JoinSync(_ string, _ string) (*Contract, error) {
    return &Contract{}, nil
}
func (c *Contract) Address() string { return "" }
func (c *Contract) Name() string    { return "" }
func (c *Contract) AsAccount(_ string) (*Contract, error) {
    return &Contract{}, nil
}
func (c *Contract) CallSync(_ string, _ []RuntimeValue) (RuntimeValue, error) {
    return RuntimeValueNull{}, nil
}
func (c *Contract) TxSync(_ string, _ []RuntimeValue) (*Receipt, error) {
    return &Receipt{}, nil
}
func (c *Contract) ReadSync(_ string) (RuntimeValue, error) {
    return RuntimeValueNull{}, nil
}
func (c *Contract) StateSync() (RuntimeValue, error) {
    return RuntimeValueNull{}, nil
}
func (c *Contract) ProveSync(_ string, _ []RuntimeValue) ([]byte, error) {
    return nil, nil
}
func (c *Contract) MerklePathSync(_ string, _ RuntimeValue, _ *uint64) (*RuntimeValue, error) {
    return nil, nil
}

type CircuitContext struct {
    ContractAddressBytes  []byte
    ContractStateBytes    []byte
    PrivateState          interface{}
    CoinPublicKeyBytes    []byte
    CurrentTimeSecs       int64
    LedgerParametersBytes []byte
}
type CircuitResults struct {
    Result      interface{}
    Context     CircuitContext
    InputBytes  []byte
    OutputBytes []byte
}
type ConstructorContext struct {
    InitialPrivateState interface{}
    CoinPublicKeyBytes  []byte
    SigningKeyBytes     []byte
}
type ConstructorResult struct {
    InitialContractStateBytes []byte
    InitialPrivateState       interface{}
}
func RunInitialize(_ *IrExecutable, _ ConstructorContext, _ RuntimeValue) (ConstructorResult, error) {
    return ConstructorResult{}, nil
}
func RunCircuit(_ *IrExecutable, _ string, _ CircuitContext, _ RuntimeValue) (CircuitResults, error) {
    return CircuitResults{}, nil
}
"#;

fn check_one(name: &str) {
    if Command::new("go").arg("version").output().is_err() {
        eprintln!("go not on PATH; skipping");
        return;
    }

    let typed = load_typed_contract_ir(name, &fixture_dir(name)).unwrap();
    let out = emit(&typed, Lang::Go).unwrap();

    let scratch = tempfile::tempdir().expect("tempdir");
    let root = scratch.path();
    std::fs::write(root.join("go.mod"), GO_MOD).unwrap();
    std::fs::create_dir_all(root.join("runtimeffi")).unwrap();
    std::fs::write(root.join("runtimeffi/runtimeffi.go"), RUNTIMEFFI_STUB).unwrap();

    // The emit imports `runtimeffi` from a fresh package path. Rewrite
    // its import to point at the local stub.
    let rewritten = out
        .source
        .replace(
            "github.com/salamaashoush/moonproof-go",
            "emit_check/runtimeffi",
        )
        .replace("\"runtimeffi\"", "\"emit_check/runtimeffi\"");
    let src = root.join(out.source_filename);
    std::fs::write(&src, rewritten).unwrap();

    let status = Command::new("go")
        .args(["vet", "./..."])
        .current_dir(root)
        .status()
        .expect("go vet");
    assert!(
        status.success(),
        "emitted Go source for `{name}` failed `go vet` (scratch dir: {})",
        root.display()
    );
}

#[test]
#[ignore = "shells out to go; opt in with --ignored"]
fn counter_go_compiles() {
    check_one("counter");
}

#[test]
#[ignore = "shells out to go; opt in with --ignored"]
fn registry_go_compiles() {
    check_one("registry");
}

#[test]
#[ignore = "shells out to go; opt in with --ignored"]
fn mint_go_compiles() {
    check_one("mint");
}

#[test]
#[ignore = "shells out to go; opt in with --ignored"]
fn vault_go_compiles() {
    check_one("vault");
}

#[test]
#[ignore = "shells out to go; opt in with --ignored"]
fn curve_points_go_compiles() {
    check_one("curve_points");
}
