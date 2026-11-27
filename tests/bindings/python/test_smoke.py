"""Smoke test for the Moonproof Python binding.

Exercises every UDL function/class once with both happy- and sad-path
inputs. Run via `pytest tests/bindings/python` after generating bindings
with `scripts/generate-ffi-packages.sh`.

The test does NOT depend on `pip install moonproof`; it tweaks
`sys.path` to import the generated `bindings/ffi/python/moonproof`
package directly, which carries the cdylib next to its module.
"""
from __future__ import annotations

import asyncio
import os
import sys
import unittest

REPO_ROOT = os.path.abspath(os.path.join(os.path.dirname(__file__), "..", "..", ".."))
BINDINGS = os.path.join(REPO_ROOT, "bindings", "ffi", "python")
if BINDINGS not in sys.path:
    sys.path.insert(0, BINDINGS)

import moonproof  # noqa: E402 — sys.path manipulation above must come first


class NamespaceFunctionsTest(unittest.TestCase):
    def test_moonproof_version_is_a_semver_string(self):
        v = moonproof.moonproof_version()
        self.assertIsInstance(v, str)
        # Just check it's non-empty + contains digits — exact value
        # tracks Cargo.toml so over-specific assertions break on bumps.
        self.assertTrue(v)
        self.assertTrue(any(c.isdigit() for c in v), v)

    def test_proof_versions_includes_v2(self):
        versions = moonproof.proof_versions()
        self.assertIn("V2", versions)


class SecretBytesTest(unittest.TestCase):
    def test_round_trip(self):
        sb = moonproof.SecretBytes.from_plaintext(b"hello secret")
        self.assertEqual(sb.len(), 12)
        self.assertFalse(sb.is_empty())
        self.assertEqual(sb.expose(), b"hello secret")

    def test_empty_handle(self):
        sb = moonproof.SecretBytes.from_plaintext(b"")
        self.assertEqual(sb.len(), 0)
        self.assertTrue(sb.is_empty())
        self.assertEqual(sb.expose(), b"")

    def test_repr_does_not_leak_contents(self):
        # The Python wrapper class itself decides repr formatting; we
        # at least verify the inner Rust handle's `Debug` redaction
        # holds by NOT seeing the bytes in the repr of any nested
        # error / debug surface. (UniFFI Python wrappers don't expose
        # __repr__ via Rust's Debug, but if it ever did, the redacted
        # form would surface here.)
        sb = moonproof.SecretBytes.from_plaintext(b"\xde\xad\xbe\xef")
        self.assertNotIn(b"\xde\xad\xbe\xef".hex(), repr(sb))


class ProverTest(unittest.TestCase):
    def setUp(self):
        self.prover = moonproof.Prover()

    def test_circuit_k_rejects_non_json(self):
        with self.assertRaises(moonproof.ProverError.ZkirParse) as ctx:
            self.prover.circuit_k("not valid json")
        # ProverError.ZkirParse details surface the raw parse failure
        # from the underlying serde reader (line/column info, etc.).
        self.assertTrue(ctx.exception.details, "details should not be empty")

    def test_check_preimage_rejects_non_json_zkir(self):
        with self.assertRaises(moonproof.ProverError.ZkirParse):
            self.prover.check_preimage("garbage", b"\x00\x01")


class SignPayloadsTest(unittest.IsolatedAsyncioTestCase):
    """Exercises the SigningProvider callback interface.

    Concrete demonstration of:
      - host implements `SigningProvider`
      - Rust spawns parallel callbacks
      - errors propagate as typed `SigningError`
      - the `SecretBytes` payload is opaque on the host side
    """

    async def test_host_signer_returns_signatures_in_order(self):
        class CountingProvider(moonproof.SigningProvider):
            def __init__(self) -> None:
                self.calls = 0

            def sign(self, payload: moonproof.SecretBytes) -> bytes:
                self.calls += 1
                # Reverse the bytes — fake but deterministic "signature".
                return bytes(reversed(payload.expose()))

        provider = CountingProvider()
        payloads = [b"alpha", b"bravo", b"charlie"]
        signatures = await moonproof.sign_payloads(provider, payloads)

        self.assertEqual(len(signatures), 3)
        self.assertEqual(signatures[0], b"ahpla")
        self.assertEqual(signatures[1], b"ovarb")
        self.assertEqual(signatures[2], b"eilrahc")
        self.assertEqual(provider.calls, 3)

    async def test_host_refusal_propagates_as_typed_error(self):
        class RefusingProvider(moonproof.SigningProvider):
            def sign(self, payload: moonproof.SecretBytes) -> bytes:
                raise moonproof.SigningError.Refused(details="user said no")

        with self.assertRaises(moonproof.SigningError.Refused) as ctx:
            await moonproof.sign_payloads(RefusingProvider(), [b"x"])
        self.assertIn("no", ctx.exception.details.lower())


class BuiltInProvidersTest(unittest.TestCase):
    """Sanity-check the built-in provider FFI Objects construct + expose
    their accessors. End-to-end pipeline use is covered by the
    integration tests under `crates/runtime`; this just guards the FFI
    surface so binding consumers know the constructors are reachable.
    """

    def test_facade_wallet_zero_keys_constructor(self):
        provider = moonproof.WalletProvider.stateless_zero_keys()
        cpk = provider.coin_public_key()
        epk = provider.encryption_public_key()
        self.assertEqual(cpk.bytes, bytes(32))
        self.assertEqual(epk.bytes, bytes(32))

    def test_facade_wallet_with_supplied_keys(self):
        cpk_bytes = bytes([0xAB] * 32)
        epk_bytes = bytes([0xCD] * 32)
        provider = moonproof.WalletProvider.stateless(
            coin_public_key=moonproof.CoinPublicKey(bytes=cpk_bytes),
            encryption_public_key=moonproof.EncPublicKey(bytes=epk_bytes),
        )
        self.assertEqual(provider.coin_public_key().bytes, cpk_bytes)
        self.assertEqual(provider.encryption_public_key().bytes, epk_bytes)

    def test_facade_wallet_rejects_short_key_bytes(self):
        # CoinPublicKey expects 32 bytes — passing 4 must surface as a
        # typed ContractRuntimeError, not panic across the FFI boundary.
        with self.assertRaises(moonproof.ContractRuntimeError.Runtime):
            moonproof.WalletProvider.stateless(
                coin_public_key=moonproof.CoinPublicKey(bytes=b"\x00\x01\x02\x03"),
                encryption_public_key=moonproof.EncPublicKey(bytes=bytes(32)),
            )

    def test_filesystem_zk_config_round_trips_root(self):
        provider = moonproof.ZkConfigProvider.filesystem("/tmp/moonproof-test-fixture")
        self.assertEqual(provider.root(), "/tmp/moonproof-test-fixture")

    def test_in_memory_private_state_constructs(self):
        # No assertions beyond construction — the wire-shape provider
        # only acts via the Builder pipeline. Constructor reachability
        # is what we're guarding here.
        provider = moonproof.PrivateStateProvider.in_memory()
        self.assertIsNotNone(provider)

    def test_indexer_public_data_constructs_with_url(self):
        # No HTTP traffic — just constructor reachability.
        provider = moonproof.PublicDataProvider.indexer("http://127.0.0.1:65535")
        self.assertIsNotNone(provider)

    def test_indexer_public_data_with_poll_interval(self):
        provider = moonproof.PublicDataProvider.indexer_with_poll_interval_ms(
            "http://127.0.0.1:65535", 250
        )
        self.assertIsNotNone(provider)

    def test_indexer_public_data_rejects_invalid_url(self):
        with self.assertRaises(moonproof.IndexerError.Http):
            moonproof.PublicDataProvider.indexer("not a url")

    def test_builder_rejects_empty_slots_at_build_time(self):
        # An empty builder must fail validation — the first missing
        # required slot raises a typed BuildError. The Python wrapper
        # exposes `build()` as an awaitable; run it on a fresh event loop.
        builder = moonproof.ContractProvidersBuilder()
        with self.assertRaises(moonproof.BuildError.MissingSlot) as ctx:
            asyncio.run(builder.build())
        self.assertEqual(ctx.exception.slot, "private_state")


class TestkitChainTest(unittest.TestCase):
    """Exercises the unified idiomatic Python Chain/Contract/Keystore SDK."""

    def test_simulator_counter_lifecycle(self):
        fixture = os.path.join(
            REPO_ROOT, "crates", "runtime-ir", "tests", "fixtures", "counter.cbor"
        )
        with open(fixture, "rb") as f:
            ir = f.read()

        artifact = moonproof.artifact_from_bytes("counter", ir, {})
        self.assertEqual(artifact.name(), "counter")
        self.assertIn("increment", artifact.circuits())
        self.assertIn("round", artifact.ledger_fields())

        chain = moonproof.simulator()
        self.assertEqual(chain.kind, "simulator")
        self.assertEqual(moonproof.NIGHT, "0" * 64)

        counter = chain.deploy(artifact)
        self.assertEqual(counter.name, "counter")
        self.assertEqual(len(counter.address), 64)
        self.assertEqual(counter.read("round"), 0)

        receipt = counter.tx("increment")
        self.assertIsNone(receipt.tx_hash())
        self.assertEqual(counter.read("round"), 1)

        with chain.snapshot_scope():
            bob_counter = counter.as_("bob")
            self.assertEqual(bob_counter.account.name, "bob")
            bob_counter.call("increment")
            self.assertEqual(counter.read("round"), 2)
        self.assertEqual(counter.read("round"), 1)

        with chain.batch():
            counter.call("increment")
            self.assertEqual(counter.read("round"), 1)
        self.assertEqual(counter.read("round"), 2)

        chain.fund("alice", 500)
        self.assertEqual(chain.balance("alice"), 500)

        t0 = chain.now()
        chain.advance(60)
        self.assertEqual(chain.now(), t0 + 60)

        # Async chain works cleanly too
        async def run_async() -> int:
            ac = moonproof.async_simulator()
            c = await ac.deploy(artifact)
            await c.call("increment")
            return await c.read("round")

        self.assertEqual(asyncio.run(run_async()), 1)

        # Unified keystore mnemonic helpers
        phrase = moonproof.generate_mnemonic(24)
        self.assertTrue(moonproof.validate_mnemonic(phrase))
        self.assertFalse(moonproof.validate_mnemonic("not a valid mnemonic"))


if __name__ == "__main__":
    unittest.main()
