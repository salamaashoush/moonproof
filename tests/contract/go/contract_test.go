// Go harness for the cross-binding contract test suite.
//
// Loads `tests/contract/scenarios.json` and runs every scenario
// against the Go binding, asserting the expected output. Uses Go's
// `testing` package so each scenario shows up as a separate t.Run sub-
// test for nicer pass/fail output.
//
// Per RFC 0001 §"Cross-binding contract tests": adding a scenario in
// `scenarios.json` adds it to every host-language harness automatically.

package contract

import (
	"bytes"
	"encoding/base64"
	"encoding/json"
	"errors"
	"fmt"
	"math/big"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"moonproof/moonproof"
	counter "moonproof-contract/counter"
)

type noWitnesses struct{}

func (noWitnesses) Invoke(witnessName string, args moonproof.RuntimeValue, privateState moonproof.RuntimeValue) (moonproof.WitnessInvocation, error) {
	return moonproof.WitnessInvocation{}, fmt.Errorf("counter has no witnesses: %s", witnessName)
}

func generatedCounterRound(t *testing.T, increment bool) *big.Int {
	t.Helper()
	contract, err := counter.NewCounter(noWitnesses{})
	if err != nil {
		t.Fatalf("NewCounter: %v", err)
	}
	pk := bytes.Repeat([]byte{1}, 32)
	init, err := contract.InitialState(counter.ConstructorContext{
		InitialPrivateState: moonproof.RuntimeValueNull{},
		CoinPublicKeyBytes:  pk,
	})
	if err != nil {
		t.Fatalf("InitialState: %v", err)
	}
	state := init.InitialContractStateBytes
	if increment {
		res, err := contract.Circuits.Increment(counter.CircuitContext{
			ContractAddressBytes: bytes.Repeat([]byte{7}, 32),
			ContractStateBytes:   state,
			PrivateState:         init.InitialPrivateState,
			CoinPublicKeyBytes:   pk,
			CurrentTimeSecs:      0,
		})
		if err != nil {
			t.Fatalf("Increment: %v", err)
		}
		state = res.Context.ContractStateBytes
	}
	ledger, err := contract.Ledger(state)
	if err != nil {
		t.Fatalf("Ledger: %v", err)
	}
	return ledger.Round
}

type scenarioFile struct {
	Scenarios []map[string]any `json:"scenarios"`
}

func b64(s string) []byte {
	out, _ := base64.StdEncoding.DecodeString(s)
	return out
}

type reverser struct{}

func (reverser) Sign(p *moonproof.SecretBytes) ([]byte, error) {
	plain := p.Expose()
	out := make([]byte, len(plain))
	for i, b := range plain {
		out[len(plain)-1-i] = b
	}
	return out, nil
}

// findScenarios looks for `tests/contract/scenarios.json` by walking
// up from the test working directory. Lets `go test ./...` work
// regardless of where the developer invokes it from.
func findScenarios(t *testing.T) string {
	t.Helper()
	dir, err := os.Getwd()
	if err != nil {
		t.Fatalf("getwd: %v", err)
	}
	for i := 0; i < 6; i++ {
		candidate := filepath.Join(dir, "tests", "contract", "scenarios.json")
		if _, err := os.Stat(candidate); err == nil {
			return candidate
		}
		dir = filepath.Dir(dir)
	}
	t.Fatal("could not locate tests/contract/scenarios.json")
	return ""
}

// counterIrFixturePath finds crates/runtime-ir/tests/fixtures/counter.cbor
// by walking up like findScenarios does.
func counterIrFixturePath(t *testing.T) string {
	t.Helper()
	if v := os.Getenv("MOONPROOF_COUNTER_IR_FIXTURE"); v != "" {
		return v
	}
	dir, err := os.Getwd()
	if err != nil {
		t.Fatalf("getwd: %v", err)
	}
	for i := 0; i < 6; i++ {
		candidate := filepath.Join(
			dir, "crates", "runtime-ir", "tests", "fixtures", "counter.cbor",
		)
		if _, err := os.Stat(candidate); err == nil {
			return candidate
		}
		dir = filepath.Dir(dir)
	}
	t.Fatal("could not locate crates/runtime-ir/tests/fixtures/counter.cbor")
	return ""
}

func TestContractScenarios(t *testing.T) {
	scenariosPath := os.Getenv("MOONPROOF_CONTRACT_SCENARIOS")
	if scenariosPath == "" {
		scenariosPath = findScenarios(t)
	}
	data, err := os.ReadFile(scenariosPath)
	if err != nil {
		t.Fatalf("read %s: %v", scenariosPath, err)
	}
	var spec scenarioFile
	if err := json.Unmarshal(data, &spec); err != nil {
		t.Fatalf("parse scenarios.json: %v", err)
	}

	for _, s := range spec.Scenarios {
		s := s
		name, _ := s["name"].(string)
		call, _ := s["call"].(string)
		t.Run(name, func(t *testing.T) {
			runScenario(t, call, s)
		})
	}
}

func runScenario(t *testing.T, call string, s map[string]any) {
	switch call {
	case "moonproof_version":
		if v := moonproof.MoonproofVersion(); v == "" {
			t.Fatal("got empty version")
		}
	case "proof_versions":
		want, _ := s["expect_contains"].(string)
		got := moonproof.ProofVersions()
		for _, v := range got {
			if v == want {
				return
			}
		}
		t.Fatalf("proof_versions = %v, want to contain %q", got, want)
	case "secret_bytes_round_trip":
		args, _ := s["args"].(map[string]any)
		plaintext := b64(args["plaintext_b64"].(string))
		sb := moonproof.SecretBytesFromPlaintext(plaintext)
		want := b64(s["expect_b64"].(string))
		if !bytes.Equal(sb.Expose(), want) {
			t.Fatalf("round-trip mismatch")
		}
	case "secret_bytes_len":
		args, _ := s["args"].(map[string]any)
		plaintext := b64(args["plaintext_b64"].(string))
		sb := moonproof.SecretBytesFromPlaintext(plaintext)
		want := uint32(s["expect_int"].(float64))
		if sb.Len() != want {
			t.Fatalf("len = %d, want %d", sb.Len(), want)
		}
	case "circuit_k_throws":
		args, _ := s["args"].(map[string]any)
		want, _ := s["expect_error"].(string)
		prover, err := moonproof.NewProver()
		if err != nil {
			t.Fatalf("NewProver: %v", err)
		}
		_, err = prover.CircuitK(args["zkir_json"].(string))
		if err == nil {
			t.Fatal("expected error, got nil")
		}
		var sentinel error
		switch want {
		case "ZkirParse":
			sentinel = moonproof.ErrProverErrorZkirParse
		case "Proving":
			sentinel = moonproof.ErrProverErrorProving
		case "Verification":
			sentinel = moonproof.ErrProverErrorVerification
		case "SrsLoad":
			sentinel = moonproof.ErrProverErrorSrsLoad
		case "InvalidWitness":
			sentinel = moonproof.ErrProverErrorInvalidWitness
		case "Deserialization":
			sentinel = moonproof.ErrProverErrorDeserialization
		case "Io":
			sentinel = moonproof.ErrProverErrorIo
		case "Serialization":
			sentinel = moonproof.ErrProverErrorSerialization
		case "Internal":
			sentinel = moonproof.ErrProverErrorInternal
		default:
			t.Fatalf("unknown expect_error %q", want)
		}
		if !errors.Is(err, sentinel) {
			t.Fatalf("got %T (%v), want %T", err, err, sentinel)
		}
	case "sign_payloads_with_reverser":
		args, _ := s["args"].(map[string]any)
		payloadsRaw, _ := args["payloads_b64"].([]any)
		payloads := make([][]byte, len(payloadsRaw))
		for i, p := range payloadsRaw {
			payloads[i] = b64(p.(string))
		}
		expectRaw, _ := s["expect_b64_list"].([]any)
		expected := make([][]byte, len(expectRaw))
		for i, p := range expectRaw {
			expected[i] = b64(p.(string))
		}
		sigs, err := moonproof.SignPayloads(reverser{}, payloads)
		if err != nil {
			t.Fatalf("SignPayloads: %v", err)
		}
		if len(sigs) != len(expected) {
			t.Fatalf("got %d sigs, want %d", len(sigs), len(expected))
		}
		for i, want := range expected {
			if !bytes.Equal(sigs[i], want) {
				t.Errorf("sig[%d] = %x, want %x", i, sigs[i], want)
			}
		}
	case "runtime_ir_handle_parses_counter_fixture":
		_, err := moonproof.RuntimeIrHandleFromPath(counterIrFixturePath(t))
		if err != nil {
			t.Fatalf("RuntimeIrHandleFromPath: %v", err)
		}
	case "runtime_ir_handle_compiler_version_starts_with":
		args, _ := s["args"].(map[string]any)
		want, _ := args["expected_prefix"].(string)
		ir, err := moonproof.RuntimeIrHandleFromPath(counterIrFixturePath(t))
		if err != nil {
			t.Fatalf("RuntimeIrHandleFromPath: %v", err)
		}
		meta := ir.ContractMetadata()
		if !strings.HasPrefix(meta.CompilerVersion, want) {
			t.Fatalf("compiler_version %q does not start with %q",
				meta.CompilerVersion, want)
		}
	case "runtime_ir_handle_has_at_least_one_circuit":
		ir, err := moonproof.RuntimeIrHandleFromPath(counterIrFixturePath(t))
		if err != nil {
			t.Fatalf("RuntimeIrHandleFromPath: %v", err)
		}
		if ir.ContractMetadata().CircuitCount < 1 {
			t.Fatalf("circuit_count = %d, want >= 1",
				ir.ContractMetadata().CircuitCount)
		}
	case "runtime_ir_handle_circuit_signature_includes":
		args, _ := s["args"].(map[string]any)
		want, _ := args["expected_circuit_name"].(string)
		ir, err := moonproof.RuntimeIrHandleFromPath(counterIrFixturePath(t))
		if err != nil {
			t.Fatalf("RuntimeIrHandleFromPath: %v", err)
		}
		sigs, err := ir.CircuitSignatures()
		if err != nil {
			t.Fatalf("CircuitSignatures: %v", err)
		}
		found := false
		for _, sig := range sigs {
			if sig.Name == want {
				found = true
				break
			}
		}
		if !found {
			names := make([]string, len(sigs))
			for i, sig := range sigs {
				names[i] = sig.Name
			}
			t.Fatalf("circuit %q not in %v", want, names)
		}
	case "generated_counter_initial_round":
		round := generatedCounterRound(t, false)
		want := big.NewInt(scenarioExpectInt(t, s))
		if round.Cmp(want) != 0 {
			t.Fatalf("round %v != %v", round, want)
		}
	case "generated_counter_increment_round":
		round := generatedCounterRound(t, true)
		want := big.NewInt(scenarioExpectInt(t, s))
		if round.Cmp(want) != 0 {
			t.Fatalf("round %v != %v", round, want)
		}
	default:
		t.Fatalf("unknown call: %s", call)
	}
}

func scenarioExpectInt(t *testing.T, scenario map[string]any) int64 {
	t.Helper()
	v, ok := scenario["expect_int"].(float64)
	if !ok {
		t.Fatalf("scenario missing expect_int")
	}
	return int64(v)
}

