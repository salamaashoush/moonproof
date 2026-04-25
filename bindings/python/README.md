# Python bindings for Moonproof

Generated artifacts for the Python host language. Source of truth lives in
[`crates/ffi-uniffi`](../../crates/ffi-uniffi); this directory only holds
generated output and host-language-only scaffolding (examples, packaging
metadata, README).

Produced from [RFC 0001 — Multi-language FFI
bridges](../../docs/rfcs/0001-multi-language-ffi-bridges.md). Same UDL drives
every other binding (Kotlin, Swift, Go, .NET, …); behavior is identical
across hosts and verified by a cross-binding contract suite.

## Install

```sh
pip install moonproof
```

(Or build from the workspace: `./scripts/generate-bindings.sh && cd
bindings/python && python3 -m build --wheel`.)

## Surface

The Python module re-exports every public type and function from the Moonproof
crates:

- `moonproof.Prover` — wraps `moonproof-prover::ProverEngine`. Sync helpers
  (`circuit_k`, `check_preimage_count`, `parse_zkir`) plus async `prove`,
  `fetch_srs`.
- `moonproof.HDWallet`, `moonproof.AccountKey`, `moonproof.RoleKey`,
  `moonproof.Role` — wallet HD derivation; opaque `SecretKey` handles
  zeroize on drop.
- Address types — `ShieldedAddress`, `UnshieldedAddress`, `DustAddress`,
  `ShieldedCoinPublicKey`, `ShieldedEncryptionPublicKey`,
  `ShieldedEncryptionSecretKey`, plus the bech32m base type.
- Wallet sub-modules — balancer, dust, shielded, unshielded — each
  exposing the same recipe / state / utility shapes the Rust facade has.
- `moonproof.IndexerClient` — wraps `HttpIndexerClient` with every
  `PublicDataProvider` method, plus subscription iterators
  (`subscribe_blocks`, `subscribe_contract_actions`, …).
- `moonproof.NodeClient` — submission + status streams.
- `moonproof.ContractRuntimeState`, `moonproof.deploy_contract`,
  `moonproof.find_deployed_contract`, plus the providers
  (`PrivateStateProvider`, `MidnightProvider`, `ProofProvider`, …) as
  callback interfaces hosts can implement.
- `moonproof.SecretBytes` + `moonproof.SigningProvider` — the
  RFC 0001 §"Secret types across the FFI boundary" opaque-handle pattern,
  with `Send + Sync` enforced by the binding generator.

## Usage

```python
import asyncio
import moonproof

# Prover
prover = moonproof.Prover()
print(moonproof.moonproof_version(), moonproof.proof_versions())

# HD wallet
wallet = moonproof.HDWallet.from_seed(b"\x00" * 64, network=moonproof.NetworkId.MAIN_NET)
account = wallet.account(0)
addr = account.shielded_address(role=moonproof.Role.NIGHT_EXTERNAL, index=0)

# Indexer client
indexer = moonproof.IndexerClient("http://localhost:8088")
latest = asyncio.run(indexer.latest_block())

# Custom signer
class HardwareWalletSigner(moonproof.SigningProvider):
    def sign(self, payload: moonproof.SecretBytes) -> bytes:
        return my_hardware_wallet.sign(payload.expose())

sigs = asyncio.run(moonproof.sign_payloads(HardwareWalletSigner(), [intent_a, intent_b]))
```

## Regenerating

```sh
./scripts/generate-bindings.sh
```

That script:

1. Builds `crates/ffi-uniffi` as a `cdylib` (produces `libmoonproof_ffi.so`
   under `target/debug/`).
2. Builds the workspace's pinned `uniffi-bindgen` companion binary.
3. Runs the bindgen against the cdylib in `--library` mode and writes
   the Python module + a `moonproof/` package directory ready for wheel
   build.
4. Copies the cdylib alongside the module so `import moonproof` works
   in place without a wheel install.

The generated module + `.so` are gitignored.

## Tests

```sh
# smoke + RFC-mandated nonce-reuse regression + cross-binding contract
python3 -m unittest tests.bindings.python.test_smoke
python3 -m unittest tests.bindings.python.test_concurrent_signing
python3 -m unittest tests.contract.python.contract_test
```

## License

MIT
