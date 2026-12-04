// Simulator and network tests for the counter contract.
//
// Run via `moonproof test` (or `moonproof test --coverage` for circuit coverage).
// Switch chains without editing tests via `moonproof test --chain localdev --wallet dev`.

package main

import (
	"testing"

	moonproof "github.com/salamaashoush/moonproof-go"
)

func TestCounterStartsAtZero(t *testing.T) {
	chain, err := moonproof.ChainFromEnvSync()
	if err != nil {
		t.Fatalf("ChainFromEnvSync: %v", err)
	}
	defer chain.Destroy()
	counter, err := chain.DeployContract("counter")
	if err != nil {
		t.Fatalf("DeployContract(counter): %v", err)
	}
	defer counter.Destroy()
	got, err := counter.ReadInt("round")
	if err != nil {
		t.Fatalf("ReadInt(round): %v", err)
	}
	if got != 0 {
		t.Fatalf("round = %d, want 0", got)
	}
}

func TestIncrementAdvancesRound(t *testing.T) {
	chain, err := moonproof.ChainFromEnvSync()
	if err != nil {
		t.Fatalf("ChainFromEnvSync: %v", err)
	}
	defer chain.Destroy()
	counter, err := chain.DeployContract("counter")
	if err != nil {
		t.Fatalf("DeployContract(counter): %v", err)
	}
	defer counter.Destroy()
	for i := 0; i < 2; i++ {
		if _, err := counter.CallSync("increment", nil); err != nil {
			t.Fatalf("increment %d: %v", i, err)
		}
	}
	got, err := counter.ReadInt("round")
	if err != nil {
		t.Fatalf("ReadInt(round): %v", err)
	}
	if got != 2 {
		t.Fatalf("round = %d, want 2", got)
	}
}

func TestAnyoneMayIncrement(t *testing.T) {
	chain, err := moonproof.ChainFromEnvSync()
	if err != nil {
		t.Fatalf("ChainFromEnvSync: %v", err)
	}
	defer chain.Destroy()
	counter, err := chain.DeployContract("counter")
	if err != nil {
		t.Fatalf("DeployContract(counter): %v", err)
	}
	defer counter.Destroy()
	bob, err := counter.AsAccount("bob")
	if err != nil {
		t.Fatalf("AsAccount(bob): %v", err)
	}
	defer bob.Destroy()
	if _, err := bob.CallSync("increment", nil); err != nil {
		t.Fatalf("bob.increment: %v", err)
	}
	got, err := counter.ReadInt("round")
	if err != nil {
		t.Fatalf("ReadInt(round): %v", err)
	}
	if got != 1 {
		t.Fatalf("round = %d, want 1", got)
	}
}

func TestSnapshotAndRevert(t *testing.T) {
	chain, err := moonproof.Simulator()
	if err != nil {
		t.Fatalf("Simulator: %v", err)
	}
	defer chain.Destroy()
	counter, err := chain.DeployContract("counter")
	if err != nil {
		t.Fatalf("DeployContract(counter): %v", err)
	}
	defer counter.Destroy()
	err = chain.WithSnapshot(func() error {
		if _, err := counter.CallSync("increment", nil); err != nil {
			return err
		}
		got, err := counter.ReadInt("round")
		if err != nil {
			return err
		}
		if got != 1 {
			t.Fatalf("round inside snapshot = %d, want 1", got)
		}
		return nil
	})
	if err != nil {
		t.Fatalf("WithSnapshot: %v", err)
	}
	got, err := counter.ReadInt("round")
	if err != nil {
		t.Fatalf("ReadInt(round): %v", err)
	}
	if got != 0 {
		t.Fatalf("round after revert = %d, want 0", got)
	}
}
