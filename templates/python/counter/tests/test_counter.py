"""Simulator and network tests for the counter contract.

Run via `moonproof test` (or `moonproof test --coverage` for circuit coverage).
Switch chains without editing tests via `moonproof test --chain localdev --wallet dev`.
"""

from __future__ import annotations

import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

import moonproof
from managed.counter.contract.counter import Counter


class CounterTest(unittest.TestCase):
    def test_starts_at_zero(self) -> None:
        chain = moonproof.chain_from_env()
        counter = Counter.deploy(chain)
        self.assertEqual(counter.read_round(), 0)

    def test_increment_advances_round(self) -> None:
        chain = moonproof.chain_from_env()
        counter = Counter.deploy(chain)
        counter.increment()
        counter.increment()
        self.assertEqual(counter.read_round(), 2)

    def test_anyone_may_increment(self) -> None:
        chain = moonproof.chain_from_env()
        counter = Counter.deploy(chain)
        counter.as_("bob").increment()
        self.assertEqual(counter.read_round(), 1)

    def test_snapshot_and_revert(self) -> None:
        chain = moonproof.simulator()
        counter = Counter.deploy(chain)
        with chain.snapshot_scope():
            counter.increment()
            self.assertEqual(counter.read_round(), 1)
        self.assertEqual(counter.read_round(), 0)


if __name__ == "__main__":
    unittest.main()
