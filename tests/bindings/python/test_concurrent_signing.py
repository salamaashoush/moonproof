"""Nonce-reuse regression test: concurrent_signing_does_not_reuse_nonces.

Schnorr nonce-reuse defense: `Send + Sync` on the FFI signer is load-bearing.
specifies this exact test:

    Test-suite gate: every binding's contract-test harness includes a
    `concurrent_signing_does_not_reuse_nonces` test that drives 1000
    parallel `sign(...)` calls and asserts no signature pair shares a
    nonce. Per RULES.md §11 (load-bearing tests), this test cannot be
    removed without an RFC.

The test models a vulnerable host signer (one that derives a per-call
nonce from a *non-thread-safe* counter) and asserts that the FFI
boundary's serialization-by-default protects it: even when the Rust
side fans out 1000 parallel calls via `sign_payloads`, no two of them
race the host's nonce derivation.

If a future binding regression let parallel calls bypass the
serialization (e.g. by switching the callback interface from
`Send + Sync` to a lock-free wrapper), the test would observe two
"signatures" sharing the embedded nonce and fail.
"""
from __future__ import annotations

import os
import struct
import sys
import unittest

REPO_ROOT = os.path.abspath(os.path.join(os.path.dirname(__file__), "..", "..", ".."))
BINDINGS = os.path.join(REPO_ROOT, "bindings", "ffi", "python")
if BINDINGS not in sys.path:
    sys.path.insert(0, BINDINGS)

import moonproof  # noqa: E402


class _NonceLeakingSigner(moonproof.SigningProvider):
    """A deliberately fragile host signer.

    Derives each call's "nonce" from a counter incremented WITHOUT a
    lock. Two threads racing `sign()` would both see the same counter
    value and produce signatures sharing that nonce — the very Schnorr
    failure the RFC's defense exists to prevent.

    The "signature" we emit is `[nonce: u64][payload]` so the test can
    detect collisions purely by looking at the nonce prefix.
    """

    def __init__(self) -> None:
        self.counter = 0
        # We deliberately do NOT use threading.Lock here — that's the
        # whole point of the test. The defense lives at the FFI layer,
        # not in this provider.

    def sign(self, payload: moonproof.SecretBytes) -> bytes:
        # Read-modify-write with a tiny spin so any concurrent call is
        # almost guaranteed to interleave. We pin the order so the
        # nonce is monotonic when the FFI serialization holds.
        nonce = self.counter
        # busy-loop a few times so a parallel caller has a real window
        # to clobber `self.counter` before our increment runs
        for _ in range(50):
            pass
        self.counter = nonce + 1

        return struct.pack(">Q", nonce) + payload.expose()


class ConcurrentSigningTest(unittest.IsolatedAsyncioTestCase):
    async def test_no_two_signatures_share_a_nonce(self):
        """1000 parallel sign() calls — every nonce must be unique.

        If the FFI serialization protection ever regresses, a fraction
        of the 1000 calls will read a stale `counter` value and emit
        signatures sharing the embedded nonce. The assertion below
        catches that regression deterministically.
        """
        signer = _NonceLeakingSigner()
        # 1000 distinct payloads so we can spot which calls collided
        # if the test fails — easier debugging than 1000 identical ones.
        payloads = [f"intent-{i:04d}".encode() for i in range(1000)]

        signatures = await moonproof.sign_payloads(signer, payloads)

        nonces = [sig[:8] for sig in signatures]
        nonce_set = set(nonces)
        duplicates = len(nonces) - len(nonce_set)

        self.assertEqual(
            duplicates,
            0,
            f"{duplicates} of {len(nonces)} signatures shared a nonce — "
            "the FFI boundary's Send+Sync serialization regressed. See "
            "the Schnorr nonce-reuse defense.",
        )
        self.assertEqual(signer.counter, 1000)

if __name__ == "__main__":
    unittest.main()
