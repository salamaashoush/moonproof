"""Smoke test for the Moonproof Python binding.

Exercises every UDL function/class once with both happy- and sad-path
inputs. Run via `pytest tests/bindings/python` after generating bindings
with `scripts/generate-bindings.sh`.

The test does NOT depend on `pip install moonproof`; it tweaks
`sys.path` to import the generated `bindings/python/moonproof.py`
directly. The `bindings/python` directory must contain the generated
module + a copy of the cdylib next to it (`generate-bindings.sh` does
both).
"""
from __future__ import annotations

import asyncio
import os
import sys
import unittest

REPO_ROOT = os.path.abspath(os.path.join(os.path.dirname(__file__), "..", "..", ".."))
BINDINGS = os.path.join(REPO_ROOT, "bindings", "python")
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


if __name__ == "__main__":
    unittest.main()
