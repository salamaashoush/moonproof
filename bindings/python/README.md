# Python bindings for Moonproof

Generated artifacts for the Python host language. Source of truth lives in
[`crates/ffi-uniffi`](../../crates/ffi-uniffi); this directory only holds
generated output and host-language-only scaffolding (examples, packaging
metadata, README).

Produced from [RFC 0001 — Multi-language FFI
bridges](../../docs/rfcs/0001-multi-language-ffi-bridges.md). The same
proc-macro-declared FFI surface in `crates/ffi-uniffi` drives every
other binding (Kotlin, Swift, Go, .NET, …); behavior is identical
across hosts and verified by a cross-binding contract suite.

## Install

```sh
pip install moonproof
```

(Or build from the workspace: `./scripts/generate-bindings.sh && cd
bindings/python && python3 -m build --wheel`.)

## Surface

The full FFI surface is enumerated in
[`crates/ffi-uniffi/README.md`](../../crates/ffi-uniffi/README.md).
At a glance:

- `moonproof.Prover` / `moonproof.IrSource` — proof generation, SRS
  pre-fetch, ZKIR parsing.
- `moonproof.HDWallet` + the address family (`ShieldedAddress`,
  `UnshieldedAddress`, `DustAddress`, `MidnightBech32m`) — BIP-32
  derivation + bech32m encoding.
- `moonproof.ShieldedState` / `UnshieldedState` / `DustState` /
  `FacadeState` — the four wallet state machines, each with chain-event
  applicators + balance projections.
- `moonproof.IndexerClient` + 24 governance/SPO/epoch query free
  functions + nine typed subscription Objects.
- `moonproof.NodeClient` + `SubmissionStream` — Polkadot-backed tx
  submission with lifecycle event streams.
- `moonproof.RuntimeIrHandle` — typed introspection over a parsed
  `runtime-ir.json` (circuit / witness / native / ledger field
  signatures + named type descriptors).
- `moonproof.deploy_from_ir` / `find_deployed_from_ir` — the cross-FFI
  dynamic-loading primitive RFC 0001 §Architecture mandates. Plus the
  bundled-contract typed handles (`Counter`, `Registry`, `Mint`,
  `Vault`).
- `moonproof.ContractProvidersBuilder` — fluent assembly of the
  six-provider bundle from any mix of built-in providers
  (`use_facade_wallet`, `use_filesystem_zk_config`,
  `use_in_memory_private_state`, `use_indexer_public_data`,
  `use_moonproof_proof`, `use_node_client_midnight`) and host
  callbacks (`set_*`).
- `moonproof.submit_insert_verifier_key_tx` /
  `submit_remove_verifier_key_tx` /
  `submit_replace_authority_tx` — contract-maintenance transactions.
- `moonproof.SecretBytes` + `moonproof.SigningProvider` — the
  RFC 0001 §"Secret types across the FFI boundary" opaque-handle
  pattern, with `Send + Sync` enforced for parallel-signing safety.

## Usage

```python
import asyncio
import moonproof

# Module identity + supported proof versions.
print(moonproof.moonproof_version(), moonproof.proof_versions())

# Prover — SRS files are fetched on demand.
prover = moonproof.Prover()

# Indexer client — pass the indexer's HTTP base URL or full GraphQL URL.
indexer = moonproof.IndexerClient("http://localhost:8088")
latest_block = asyncio.run(indexer.block(None))

# A typed concurrent-safe signer — Send + Sync enforced under the hood.
class HardwareWalletSigner(moonproof.SigningProvider):
    def sign(self, payload: moonproof.SecretBytes) -> bytes:
        return my_hardware_wallet.sign(payload.expose())

sigs = asyncio.run(
    moonproof.sign_payloads(HardwareWalletSigner(), [b"intent_a", b"intent_b"])
)

# Built-in providers — assemble a contract-pipeline bundle without
# implementing the six callback interfaces by hand.
zk_config = moonproof.FileSystemZkConfigProvider("/path/to/contract/artifacts")
private_state = moonproof.InMemoryPrivateStateProvider()
public_data = moonproof.IndexerPublicDataProvider("http://localhost:8088")
proof = moonproof.MoonproofProofProvider(prover)
node = asyncio.run(moonproof.NodeClient("ws://localhost:9944"))
midnight = moonproof.NodeClientMidnightProvider(node)
wallet = moonproof.FacadeWalletProvider.zero_keys()  # tests / stateless flows

bundle = asyncio.run(
    moonproof.ContractProvidersBuilder()
    .use_in_memory_private_state(private_state)
    .use_indexer_public_data(public_data)
    .use_filesystem_zk_config(zk_config)
    .use_moonproof_proof(proof)
    .use_facade_wallet(wallet)
    .use_node_client_midnight(midnight)
    .build()
)

# Dynamic-loading primitive — drives any contract from its
# runtime-ir.json without per-contract Rust specialization.
ir = moonproof.RuntimeIrHandle.from_path("contract/runtime-ir.json")
print(ir.contract_metadata().compiler_version)
print([sig.name for sig in ir.circuit_signatures()])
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
