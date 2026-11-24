// Nonce-reuse regression test: concurrent_signing_does_not_reuse_nonces.
//
// Schnorr nonce-reuse defense: `Send + Sync` on the FFI signer is load-bearing.
// requires every binding's contract-test harness to drive 1000 parallel
// `sign(...)` calls and assert no signature pair shares a nonce.
//
// This file lives alongside `smoke_test.go` so both tests run from a
// single `go test ./...`.

package smoke

import (
	"encoding/binary"
	"fmt"
	"testing"

	moonproof "github.com/salamaashoush/moonproof-go"
)

// nonceLeakingProvider models a Schnorr-style host signer whose nonce
// derivation is NOT internally synchronized. The FFI boundary's
// serialize-by-default semantic is what's supposed to protect it; if a
// future regression bypasses that, two `Sign(...)` calls will read the
// same `counter` value and emit signatures sharing the embedded nonce.
type nonceLeakingProvider struct {
	counter uint64
}

func (p *nonceLeakingProvider) Sign(payload *moonproof.SecretBytes) ([]byte, error) {
	nonce := p.counter
	// Tiny window so a parallel caller has a real chance to interleave.
	for i := 0; i < 50; i++ {
		_ = i
	}
	p.counter = nonce + 1

	plain := payload.Expose()
	out := make([]byte, 8+len(plain))
	binary.BigEndian.PutUint64(out[:8], nonce)
	copy(out[8:], plain)
	return out, nil
}

func TestConcurrentSigningDoesNotReuseNonces(t *testing.T) {
	signer := &nonceLeakingProvider{}
	payloads := make([][]byte, 1000)
	for i := range payloads {
		payloads[i] = []byte(fmt.Sprintf("intent-%04d", i))
	}

	signatures, err := moonproof.SignPayloads(signer, payloads)
	if err != nil {
		t.Fatalf("SignPayloads: %v", err)
	}
	if len(signatures) != len(payloads) {
		t.Fatalf("got %d signatures, want %d", len(signatures), len(payloads))
	}

	seen := make(map[uint64]int, len(signatures))
	duplicates := 0
	for i, sig := range signatures {
		if len(sig) < 8 {
			t.Fatalf("signature %d too short: %d bytes", i, len(sig))
		}
		nonce := binary.BigEndian.Uint64(sig[:8])
		if first, hit := seen[nonce]; hit {
			duplicates += 1
			t.Errorf("nonce %d collision: payload %d shares with %d", nonce, i, first)
		} else {
			seen[nonce] = i
		}
	}
	if duplicates > 0 {
		t.Fatalf("%d of %d signatures shared a nonce — FFI Send+Sync defense regressed", duplicates, len(signatures))
	}
	if signer.counter != 1000 {
		t.Errorf("counter ended at %d, want 1000", signer.counter)
	}
}
