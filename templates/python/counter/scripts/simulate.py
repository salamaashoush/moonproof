"""Deploy counter and run two increments on the configured chain.

Run via `moonproof run scripts/simulate.py` (simulator by default) or
`moonproof run --network localdev --wallet dev scripts/simulate.py`.
"""

from __future__ import annotations

import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

import moonproof
from managed.counter.contract.counter import Counter

chain = moonproof.chain_from_env()
counter = Counter.deploy(chain)
counter.increment()
counter.as_("bob").increment()
print(f"chain={chain.kind} address={counter.address} round={counter.read_round()}")
