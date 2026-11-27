// Deploy counter and run two increments on the configured chain.
//
// Run via `moonproof run scripts/simulate/main.go` (simulator by default) or
// `moonproof run --network localdev --wallet dev scripts/simulate/main.go`.

package main

import (
	"fmt"
	"log"

	moonproof "github.com/salamaashoush/moonproof-go"
)

func main() {
	chain, err := moonproof.ChainFromEnvSync()
	if err != nil {
		log.Fatalf("ChainFromEnvSync: %v", err)
	}
	counter, err := chain.DeployContract("counter")
	if err != nil {
		log.Fatalf("DeployContract: %v", err)
	}
	if _, err := counter.CallSync("increment", nil); err != nil {
		log.Fatalf("increment: %v", err)
	}
	bob, err := counter.AsAccount("bob")
	if err != nil {
		log.Fatalf("AsAccount(bob): %v", err)
	}
	if _, err := bob.CallSync("increment", nil); err != nil {
		log.Fatalf("bob.increment: %v", err)
	}
	round, err := counter.ReadInt("round")
	if err != nil {
		log.Fatalf("ReadInt(round): %v", err)
	}
	fmt.Printf("chain=%s address=%s round=%d\n", chain.Kind(), counter.Address(), round)
}
