// Smoke test for the Moonproof Go binding.
//
// Mirrors the Python / Kotlin / Swift smoke tests — every UDL surface
// exercised once, plus the SigningProvider callback. Run via the
// driver `tests/bindings/go/run.sh` (which sets CGO_LDFLAGS to point
// at the cdylib next to the generated package).
//
// We intentionally use plain `testing` instead of testify so the
// dependency graph stays tiny: a smoke test should run with `go test`
// on any host with the cdylib present, no module download needed.

package smoke

import (
	"errors"
	"os"
	"strings"
	"sync"
	"testing"

	moonproof "github.com/salamaashoush/moonproof-go"
)

// ---------------------------------------------------------------------------
// Namespace functions
// ---------------------------------------------------------------------------

func TestMoonproofVersion(t *testing.T) {
	v := moonproof.MoonproofVersion()
	if v == "" {
		t.Fatal("MoonproofVersion returned empty string")
	}
	if !strings.ContainsAny(v, "0123456789") {
		t.Fatalf("MoonproofVersion %q has no digits", v)
	}
}

func TestProofVersionsHasV2(t *testing.T) {
	got := moonproof.ProofVersions()
	for _, v := range got {
		if v == "V2" {
			return
		}
	}
	t.Fatalf("ProofVersions = %v, expected to contain V2", got)
}

// ---------------------------------------------------------------------------
// SecretBytes
// ---------------------------------------------------------------------------

func TestSecretBytesRoundTrip(t *testing.T) {
	sb := moonproof.SecretBytesFromPlaintext([]byte("hello secret"))
	if got := sb.Len(); got != 12 {
		t.Fatalf("Len = %d, want 12", got)
	}
	if sb.IsEmpty() {
		t.Fatal("IsEmpty = true on non-empty buffer")
	}
	if got := string(sb.Expose()); got != "hello secret" {
		t.Fatalf("Expose = %q, want 'hello secret'", got)
	}
}

func TestSecretBytesEmpty(t *testing.T) {
	sb := moonproof.SecretBytesFromPlaintext([]byte{})
	if got := sb.Len(); got != 0 {
		t.Fatalf("Len = %d, want 0", got)
	}
	if !sb.IsEmpty() {
		t.Fatal("IsEmpty = false on empty buffer")
	}
}

// ---------------------------------------------------------------------------
// Prover — error surface
// ---------------------------------------------------------------------------

func TestProverRejectsGarbageJson(t *testing.T) {
	prover, err := moonproof.NewProver()
	if err != nil {
		t.Fatalf("NewProver: %v", err)
	}
	_, err = prover.CircuitK("not valid json")
	if err == nil {
		t.Fatal("CircuitK on garbage returned nil error")
	}
	if !errors.Is(err, moonproof.ErrProverErrorZkirParse) {
		t.Fatalf("expected ZkirParse, got %T: %v", err, err)
	}
}

// ---------------------------------------------------------------------------
// SigningProvider callback
// ---------------------------------------------------------------------------

type countingProvider struct {
	mu    sync.Mutex
	calls int
}

func (p *countingProvider) Sign(payload *moonproof.SecretBytes) ([]byte, error) {
	p.mu.Lock()
	p.calls += 1
	p.mu.Unlock()

	plain := payload.Expose()
	rev := make([]byte, len(plain))
	for i, b := range plain {
		rev[len(plain)-1-i] = b
	}
	return rev, nil
}

type refusingProvider struct{}

func (refusingProvider) Sign(_ *moonproof.SecretBytes) ([]byte, error) {
	return nil, moonproof.NewSigningErrorRefused("user said no")
}

func TestSignPayloadsHappyPath(t *testing.T) {
	p := &countingProvider{}
	signatures, err := moonproof.SignPayloads(p, [][]byte{
		[]byte("alpha"),
		[]byte("bravo"),
		[]byte("charlie"),
	})
	if err != nil {
		t.Fatalf("SignPayloads: %v", err)
	}
	if len(signatures) != 3 {
		t.Fatalf("got %d signatures, want 3", len(signatures))
	}
	want := []string{"ahpla", "ovarb", "eilrahc"}
	for i, w := range want {
		if got := string(signatures[i]); got != w {
			t.Errorf("sig[%d] = %q, want %q", i, got, w)
		}
	}
	if p.calls != 3 {
		t.Errorf("provider observed %d calls, want 3", p.calls)
	}
}

func TestSignPayloadsRefusalPropagates(t *testing.T) {
	_, err := moonproof.SignPayloads(refusingProvider{}, [][]byte{[]byte("x")})
	if err == nil {
		t.Fatal("expected error, got nil")
	}
	if !errors.Is(err, moonproof.ErrSigningErrorRefused) {
		t.Fatalf("expected SigningErrorRefused, got %T: %v", err, err)
	}
}

// ---------------------------------------------------------------------------
// Built-in providers — constructor reachability + error surfaces.
// ---------------------------------------------------------------------------

func TestFacadeWalletZeroKeys(t *testing.T) {
	provider := moonproof.WalletProviderStatelessZeroKeys()
	cpk := provider.CoinPublicKey()
	epk := provider.EncryptionPublicKey()
	for i, b := range cpk.Bytes {
		if b != 0 {
			t.Fatalf("zeroKeys coin pk[%d] = %x, want 0", i, b)
		}
	}
	for i, b := range epk.Bytes {
		if b != 0 {
			t.Fatalf("zeroKeys enc pk[%d] = %x, want 0", i, b)
		}
	}
}

func TestFacadeWalletWithKeys(t *testing.T) {
	cpk := make([]byte, 32)
	for i := range cpk {
		cpk[i] = 0xAB
	}
	epk := make([]byte, 32)
	for i := range epk {
		epk[i] = 0xCD
	}
	provider, err := moonproof.WalletProviderStateless(
		moonproof.CoinPublicKey{Bytes: cpk},
		moonproof.EncPublicKey{Bytes: epk},
	)
	if err != nil {
		t.Fatalf("NewFacadeWalletProvider: %v", err)
	}
	if string(provider.CoinPublicKey().Bytes) != string(cpk) {
		t.Fatal("coin pk did not round-trip")
	}
	if string(provider.EncryptionPublicKey().Bytes) != string(epk) {
		t.Fatal("enc pk did not round-trip")
	}
}

func TestFacadeWalletRejectsShortKey(t *testing.T) {
	_, err := moonproof.WalletProviderStateless(
		moonproof.CoinPublicKey{Bytes: []byte{0, 1, 2, 3}},
		moonproof.EncPublicKey{Bytes: make([]byte, 32)},
	)
	if err == nil {
		t.Fatal("expected error, got nil")
	}
	if !errors.Is(err, moonproof.ErrContractRuntimeErrorRuntime) {
		t.Fatalf("expected ContractRuntimeErrorRuntime, got %T: %v", err, err)
	}
}

func TestFilesystemZkConfigRoot(t *testing.T) {
	provider := moonproof.ZkConfigProviderFilesystem("/tmp/moonproof-test-fixture")
	got := provider.Root()
	if got == nil || *got != "/tmp/moonproof-test-fixture" {
		t.Fatalf("Root = %v, want '/tmp/moonproof-test-fixture'", got)
	}
}

func TestInMemoryPrivateStateConstructs(t *testing.T) {
	_ = moonproof.PrivateStateProviderInMemory()
}

func TestIndexerPublicDataConstructs(t *testing.T) {
	_, err := moonproof.PublicDataProviderIndexer("http://127.0.0.1:65535")
	if err != nil {
		t.Fatalf("NewIndexerPublicDataProvider: %v", err)
	}
}

func TestIndexerPublicDataRejectsBadUrl(t *testing.T) {
	_, err := moonproof.PublicDataProviderIndexer("not a url")
	if err == nil {
		t.Fatal("expected error, got nil")
	}
	if !errors.Is(err, moonproof.ErrIndexerErrorHttp) {
		t.Fatalf("expected IndexerErrorHttp, got %T: %v", err, err)
	}
}

func TestBuilderRejectsEmpty(t *testing.T) {
	builder := moonproof.NewContractProvidersBuilder()
	_, err := builder.Build()
	if err == nil {
		t.Fatal("expected error from empty builder, got nil")
	}
	if !errors.Is(err, moonproof.ErrBuildErrorMissingSlot) {
		t.Fatalf("expected BuildErrorMissingSlot, got %T: %v", err, err)
	}
	if !strings.Contains(err.Error(), "private_state") {
		t.Fatalf("expected message naming the private_state slot, got: %v", err)
	}
}

// ---------------------------------------------------------------------------
// Unified testkit simulator API
// ---------------------------------------------------------------------------

func TestTestkitSimulatorCounterLifecycle(t *testing.T) {
	fixture := os.Getenv("MOONPROOF_COUNTER_IR_FIXTURE")
	if fixture == "" {
		t.Fatal("MOONPROOF_COUNTER_IR_FIXTURE not set")
	}
	ir, err := os.ReadFile(fixture)
	if err != nil {
		t.Fatalf("read counter.mpir: %v", err)
	}
	artifact, err := moonproof.ArtifactFromBytes("counter", ir, map[string][]byte{})
	if err != nil {
		t.Fatalf("ArtifactFromBytes: %v", err)
	}
	if artifact.Name() != "counter" {
		t.Fatalf("artifact.Name = %q, want counter", artifact.Name())
	}
	chain, err := moonproof.Simulator()
	if err != nil {
		t.Fatalf("Simulator: %v", err)
	}
	if chain.Kind() != "simulator" {
		t.Fatalf("Kind = %q, want simulator", chain.Kind())
	}
	if moonproof.NightToken() != strings.Repeat("0", 64) {
		t.Fatalf("unexpected NightToken: %q", moonproof.NightToken())
	}
	counter, err := chain.DeployArtifactWithOptions(artifact)
	if err != nil {
		t.Fatalf("DeployArtifactWithOptions: %v", err)
	}
	roundVal, err := counter.ReadInt("round")
	if err != nil || roundVal != 0 {
		t.Fatalf("initial round = %d (%v), want 0", roundVal, err)
	}
	receipt, err := counter.TxSync("increment", nil)
	if err != nil {
		t.Fatalf("TxSync(increment): %v", err)
	}
	if receipt.TxHash() != nil {
		t.Fatalf("expected nil txHash on simulator, got %v", *receipt.TxHash())
	}
	err = chain.WithSnapshot(func() error {
		bob, err := counter.AsAccount("bob")
		if err != nil {
			return err
		}
		if _, err := bob.CallSync("increment", nil); err != nil {
			return err
		}
		got, err := counter.ReadInt("round")
		if err != nil || got != 2 {
			t.Fatalf("round inside snapshot = %d (%v), want 2", got, err)
		}
		return nil
	})
	if err != nil {
		t.Fatalf("WithSnapshot: %v", err)
	}
	roundVal, err = counter.ReadInt("round")
	if err != nil || roundVal != 1 {
		t.Fatalf("round after revert = %d (%v), want 1", roundVal, err)
	}
	if _, err := chain.Batch(func(batch uint64) error {
		_, err := counter.CallInBatchSync(batch, "increment", nil)
		return err
	}); err != nil {
		t.Fatalf("Batch: %v", err)
	}
	roundVal, err = counter.ReadInt("round")
	if err != nil || roundVal != 2 {
		t.Fatalf("round after batch = %d (%v), want 2", roundVal, err)
	}
	alice, err := chain.HolderForAccount("alice")
	if err != nil {
		t.Fatalf("HolderForAccount: %v", err)
	}
	if err := chain.FundSync(alice, "500", nil); err != nil {
		t.Fatalf("FundSync: %v", err)
	}
	bal, err := chain.BalanceSync(alice, nil)
	if err != nil || bal != "500" {
		t.Fatalf("BalanceSync = %q (%v), want 500", bal, err)
	}
	t0, err := chain.NowSync()
	if err != nil {
		t.Fatalf("NowSync: %v", err)
	}
	if err := chain.AdvanceSync(60); err != nil {
		t.Fatalf("AdvanceSync: %v", err)
	}
	t1, err := chain.NowSync()
	if err != nil || t1 != t0+60 {
		t.Fatalf("NowSync after advance = %d (%v), want %d", t1, err, t0+60)
	}
	phrase, err := moonproof.GenerateMnemonic(24)
	if err != nil || !moonproof.ValidateMnemonic(phrase) {
		t.Fatalf("GenerateMnemonic/ValidateMnemonic failed: %v", err)
	}
}
