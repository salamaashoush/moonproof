"""End-to-end tests for the Moonproof Python Foundry testing API.

Exercises all six Foundry-grade capabilities against real compiled Midnight
contract fixtures in the repository:
1. Live ZKIR v3.2 verification (`set_zkir_check(True)` -> `receipt.zkir_reports`).
2. Dynamic witness overrides (`with contract.witness(...)`, `set_witness_sequence`,
   `set_witness_with_state`, `witness_calls()`, snapshot/revert).
3. Structured state diffs (`tx_with_diff`, `call_with_diff`, `diff_since`,
   `inspect_all_ledgers`, `receipt.state_diffs`).
4. Static privacy audit (`static_audit`, `audit`, `assert_privacy_clean`) for
   both clean and leaky (`MP001`) contracts.
5. 5D circuit profiler (`profiler_summary`, `profiler_table`, `profiler_json`,
   `reset_profiler`) plus cheatcodes (`warp`, `deal`, `prank`, `prank_scope`,
   `snapshot_scope`).
6. Stateful invariant fuzzing (`chain.invariants()`, `@suite.action`,
   `@suite.invariant`, fluent builders, delta-debugged counterexample shrinking,
   and `AsyncChain` / `AsyncInvariantSuite`).
"""

from __future__ import annotations

import json
import os
import sys
import unittest

REPO_ROOT = os.path.abspath(
    os.path.join(os.path.dirname(__file__), "..", "..", "..", "..")
)
PYTHON_BINDINGS = os.path.join(REPO_ROOT, "bindings", "ffi", "python")
if PYTHON_BINDINGS not in sys.path:
    sys.path.insert(0, PYTHON_BINDINGS)

import moonproof  # noqa: E402

FIXTURES_DIR = os.path.join(REPO_ROOT, "crates", "test-fixtures", "contracts")

COUNTER_DIR = os.path.join(FIXTURES_DIR, "counter")
REGISTRY_DIR = os.path.join(FIXTURES_DIR, "registry")
TIMELOCK_DIR = os.path.join(FIXTURES_DIR, "timelock")
TOKEN_DEPOSIT_DIR = os.path.join(FIXTURES_DIR, "token_deposit")


def _dummy_shielded_coin(value: int) -> dict[str, object]:
    return {
        "nonce": bytes([0x11] * 32),
        "color": bytes([0x22] * 32),
        "value": value,
    }


class TypedRegistryHandle(moonproof.ContractHandle):
    """Minimal ContractHandle subclass mirroring codegen-emitted typed handles."""

    def increment_by(self, amount: int) -> int:
        return self._contract.call("incrementBy", amount)


class FoundryApiSyncTest(unittest.TestCase):
    """Synchronous Chain / Contract / ContractHandle end-to-end tests."""

    def test_01_live_zkir_v32_verification(self) -> None:
        counter_artifact = moonproof.load(COUNTER_DIR)

        chain = moonproof.simulator()
        self.assertFalse(chain.zkir_check_enabled)
        chain.set_zkir_check(True)
        self.assertTrue(chain.zkir_check_enabled)

        counter = chain.deploy(counter_artifact)
        receipt = counter.tx("increment")

        reports = receipt.zkir_reports
        self.assertIsInstance(reports, list)
        self.assertEqual(len(reports), 1)
        # Also callable for direct UniFFI method parity
        self.assertEqual(receipt.zkir_reports(), reports)

        rep = reports[0]
        self.assertIsInstance(rep, moonproof.ZkirCheckReportRecord)
        self.assertEqual(rep.circuit, "increment")
        self.assertGreater(rep.instruction_count, 0)
        self.assertGreaterEqual(rep.halo2_k, 1)
        self.assertGreater(rep.verified_public_ops, 0)

        # Also test `simulator(zkir_check=True)` keyword option + property setter
        chain2 = moonproof.simulator(zkir_check=True)
        self.assertTrue(chain2.zkir_check_enabled)
        c2 = chain2.deploy(counter_artifact)
        r2 = c2.tx("increment")
        self.assertEqual(len(r2.zkir_reports), 1)
        self.assertEqual(r2.zkir_reports[0].halo2_k, rep.halo2_k)

        chain2.zkir_check_enabled = False
        self.assertFalse(chain2.zkir_check_enabled)
        r3 = c2.tx("increment")
        self.assertEqual(r3.zkir_reports, [])

    def test_02_scoped_witness_overrides_sequence_and_log(self) -> None:
        registry_artifact = moonproof.load(REGISTRY_DIR)
        chain = moonproof.simulator()
        registry = chain.deploy(registry_artifact, private_state=0)

        # Baseline witness override
        registry.set_witness("localCount", 10)
        self.assertEqual(registry.call("incrementBy", 1), 10)

        # Scoped kwargs override reverts automatically on normal exit
        with registry.witness(localCount=999):
            self.assertEqual(registry.call("incrementBy", 2), 999)
            inner_calls = registry.witness_calls()
            self.assertEqual(
                [moonproof.from_runtime_value(c.observed) for c in inner_calls],
                [10, 999],
            )
        self.assertEqual(registry.call("incrementBy", 1), 10)

        # Scoped mapping override reverts even when the block raises
        with self.assertRaises(RuntimeError):
            with registry.witness({"localCount": 555}):
                self.assertEqual(registry.call("incrementBy", 1), 555)
                raise RuntimeError("boom")
        self.assertEqual(registry.call("incrementBy", 1), 10)

        # Witness call log reflects non-reverted calls (revert_witnesses restores the log too)
        calls = registry.witness_calls()
        self.assertEqual(len(calls), 3)
        self.assertIsInstance(calls[0], moonproof.WitnessCallRecord)
        self.assertEqual([c.name for c in calls], ["localCount"] * 3)
        self.assertEqual(
            [moonproof.from_runtime_value(c.observed) for c in calls],
            [10, 10, 10],
        )

        registry.clear_witness_log()
        self.assertEqual(registry.witness_calls(), [])

        # Sequence override returns queued values in FIFO order
        snap = registry.snapshot_witnesses()
        registry.set_witness_sequence("localCount", [101, 202, 303])
        self.assertEqual(registry.call("incrementBy", 1), 101)
        self.assertEqual(registry.call("incrementBy", 1), 202)
        self.assertEqual(registry.call("incrementBy", 1), 303)
        registry.revert_witnesses(snap)
        self.assertEqual(registry.call("incrementBy", 1), 10)

        # set_witness_with_state updates private state
        registry.set_witness_with_state("localCount", 42, 777)
        self.assertEqual(registry.call("incrementBy", 1), 42)
        self.assertEqual(registry.private_state(), 777)

        # remove_witness / clear_witnesses
        registry.remove_witness("localCount")
        with self.assertRaises(moonproof.TestkitError):
            registry.call("incrementBy", 1)
        registry.set_witness("localCount", 7)
        self.assertEqual(registry.call("incrementBy", 1), 7)
        registry.clear_witnesses()
        with self.assertRaises(moonproof.TestkitError):
            registry.call("incrementBy", 1)

        # Typed ContractHandle inherits all witness & audit & diff ergonomics
        typed = TypedRegistryHandle(registry)
        with typed.witness(localCount=88) as handle:
            self.assertIs(handle, typed)
            self.assertEqual(handle.increment_by(5), 88)
        self.assertGreaterEqual(len(typed.witness_calls()), 1)

    def test_03_state_diffs_and_ledger_inspection(self) -> None:
        counter_artifact = moonproof.load(COUNTER_DIR)
        chain = moonproof.simulator()
        counter = chain.deploy(counter_artifact)

        snap = chain.snapshot()

        res1 = counter.tx_with_diff("increment")
        self.assertIsInstance(res1, moonproof.CallWithDiffResult)
        self.assertIsInstance(res1.receipt, moonproof.Receipt)
        self.assertEqual(len(res1.diffs), 1)
        diff1 = res1.diffs[0]
        self.assertIsInstance(diff1, moonproof.ContractStateDiffRecord)
        self.assertEqual(diff1.contract_name, "counter")
        self.assertEqual(diff1.contract_address, counter.address)
        self.assertFalse(diff1.is_empty)
        self.assertEqual(len(diff1.changes), 1)
        change = diff1.changes[0]
        self.assertIsInstance(change, moonproof.FieldChangeRecord)
        self.assertEqual(change.field, "round")
        self.assertEqual(change.kind, "modified")
        self.assertEqual(change.before, "0")
        self.assertEqual(change.after, "1")
        # Receipt also carries state_diffs
        self.assertEqual(res1.receipt.state_diffs, res1.diffs)

        res2 = counter.call_with_diff("increment")
        self.assertEqual(res2.diffs[0].changes[0].before, "1")
        self.assertEqual(res2.diffs[0].changes[0].after, "2")

        # diff_since(snap) summarizes net change 0 -> 2
        since_diffs = chain.diff_since(snap)
        self.assertEqual(len(since_diffs), 1)
        self.assertEqual(since_diffs[0].changes[0].before, "0")
        self.assertEqual(since_diffs[0].changes[0].after, "2")

        # inspect_all_ledgers returns live ledger snapshot for every deployed contract
        ledgers = chain.inspect_all_ledgers()
        self.assertEqual(len(ledgers), 1)
        self.assertIsInstance(ledgers[0], moonproof.LedgerContractSnapshotRecord)
        self.assertEqual(ledgers[0].contract_name, "counter")
        self.assertEqual(ledgers[0].contract_address, counter.address)
        self.assertEqual(ledgers[0].fields.get("round"), "2")

    def test_04_static_privacy_audit_clean_and_leaky(self) -> None:
        counter_artifact = moonproof.load(COUNTER_DIR)
        registry_artifact = moonproof.load(REGISTRY_DIR)

        # Clean contract: Artifact, Contract, ContractHandle, and helper all pass
        art_report = counter_artifact.static_audit()
        self.assertIsInstance(art_report, moonproof.StaticAuditReportRecord)
        self.assertTrue(art_report.clean)
        self.assertEqual(art_report.findings, [])
        self.assertTrue(counter_artifact.assert_privacy_clean().clean)
        self.assertTrue(moonproof.assert_privacy_clean(counter_artifact).clean)

        chain = moonproof.simulator()
        counter = chain.deploy(counter_artifact)
        self.assertTrue(counter.audit().clean)
        self.assertTrue(counter.static_audit().clean)
        self.assertTrue(counter.assert_privacy_clean().clean)
        self.assertTrue(moonproof.assert_privacy_clean(counter).clean)
        self.assertTrue(moonproof.assert_privacy_clean(counter.audit()).clean)

        # Leaky contract: triggers MP001 direct witness disclosure
        reg_report = registry_artifact.static_audit()
        self.assertFalse(reg_report.clean)
        rule_ids = [f.rule_id for f in reg_report.findings]
        self.assertIn("MP001", rule_ids)
        self.assertIsInstance(reg_report.findings[0], moonproof.StaticFindingRecord)

        with self.assertRaises(moonproof.TestkitError):
            registry_artifact.assert_privacy_clean()
        with self.assertRaises(AssertionError) as ctx:
            moonproof.assert_privacy_clean(registry_artifact)
        self.assertIn("MP001", str(ctx.exception))

        registry = chain.deploy(registry_artifact)
        self.assertFalse(registry.audit().clean)
        with self.assertRaises(moonproof.TestkitError):
            registry.assert_privacy_clean()
        with self.assertRaises(AssertionError):
            moonproof.assert_privacy_clean(registry)

        typed = TypedRegistryHandle(registry)
        self.assertFalse(typed.audit().clean)
        with self.assertRaises(AssertionError):
            moonproof.assert_privacy_clean(typed)

    def test_05_profiler_and_cheatcodes_warp_deal_prank_snapshot(self) -> None:
        counter_artifact = moonproof.load(COUNTER_DIR)
        timelock_artifact = moonproof.load(TIMELOCK_DIR)
        deposit_artifact = moonproof.load(TOKEN_DEPOSIT_DIR)

        chain = moonproof.simulator(zkir_check=True)
        counter = chain.deploy(counter_artifact)
        counter.call("increment")
        counter.call("increment")

        # 5D profiler summary, Markdown table, JSON, and reset
        summary = chain.profiler_summary()
        self.assertEqual(len(summary), 1)
        rec = summary[0]
        self.assertIsInstance(rec, moonproof.CircuitProfileRecord)
        self.assertEqual(rec.contract, "counter")
        self.assertEqual(rec.circuit, "increment")
        self.assertEqual(rec.calls, 2)
        self.assertEqual(rec.failures, 0)
        self.assertGreater(rec.zkir_instructions or 0, 0)
        self.assertGreater(rec.halo2_k or 0, 0)

        table = chain.profiler_table()
        self.assertIn("counter", table)
        self.assertIn("increment", table)
        self.assertIn("Halo2 k", table)

        parsed = json.loads(chain.profiler_json())
        self.assertEqual(parsed["total_calls"], 2)
        self.assertEqual(len(parsed["circuits"]), 1)

        chain.reset_profiler()
        self.assertEqual(chain.profiler_summary(), [])

        # warp(): deploy timelock unlocking at now + 10_000, verify locked -> warp -> opens
        t0 = chain.now()
        unlock_at = t0 + 10_000
        timelock = chain.deploy(
            timelock_artifact,
            args=unlock_at,
            witnesses=moonproof.witnesses({"nextNonce": 123}),
        )
        with self.assertRaises(moonproof.TestkitError):
            timelock.call("open")
        chain.warp(unlock_at)
        self.assertEqual(chain.now(), unlock_at)
        timelock.call("open")
        self.assertEqual(timelock.read("opened"), 1)

        # deal(): sets exact balance (replacing previous balance, both up and down)
        chain.deal("bob", 500)
        self.assertEqual(chain.balance("bob"), 500)
        chain.deal("bob", 300)
        self.assertEqual(chain.balance("bob"), 300)
        self.assertEqual(chain.balance("alice"), 0)

        # prank / start_prank / stop_prank / prank_scope verified via token_deposit spend
        deposit_contract = chain.deploy(deposit_artifact)
        coin = _dummy_shielded_coin(10)

        # Without prank, alice has 0 NIGHT -> overspend error
        with self.assertRaises(moonproof.TestkitError):
            deposit_contract.call("deposit", coin, 100)

        # One-shot prank("bob") spends from bob's balance (300 -> 200)
        chain.prank("bob")
        deposit_contract.call("deposit", coin, 100)
        self.assertEqual(chain.balance("bob"), 200)

        # Next call reverts to alice automatically -> fails again
        with self.assertRaises(moonproof.TestkitError):
            deposit_contract.call("deposit", coin, 100)

        # Scoped prank_scope applies across multiple calls and ALWAYS stops on exit
        bob = chain.account("bob")
        with chain.prank_scope(bob) as pranked:
            self.assertEqual(pranked.name, "bob")
            deposit_contract.call("deposit", coin, 100)
            deposit_contract.call("deposit", coin, 100)
        self.assertEqual(chain.balance("bob"), 0)

        chain.deal("bob", 200)
        with self.assertRaises(moonproof.TestkitError):
            deposit_contract.call("deposit", coin, 100)

        # prank_scope ALWAYS stops even on exception
        with self.assertRaises(ValueError):
            with chain.prank_scope("bob"):
                deposit_contract.call("deposit", coin, 100)
                raise ValueError("abort inside prank_scope")
        self.assertEqual(chain.balance("bob"), 100)
        with self.assertRaises(moonproof.TestkitError):
            deposit_contract.call("deposit", coin, 100)

        # Explicit start_prank / stop_prank
        chain.start_prank("bob")
        deposit_contract.call("deposit", coin, 100)
        chain.stop_prank()
        self.assertEqual(chain.balance("bob"), 0)

        # snapshot_scope ALWAYS reverts even on exception
        before_round = counter.read("round")
        with self.assertRaises(RuntimeError):
            with chain.snapshot_scope():
                counter.call("increment")
                self.assertEqual(counter.read("round"), before_round + 1)
                raise RuntimeError("abort inside snapshot_scope")
        self.assertEqual(counter.read("round"), before_round)

    def test_06_stateful_invariants_pass_and_shrunk_failure(self) -> None:
        counter_artifact = moonproof.load(COUNTER_DIR)
        chain = moonproof.simulator()
        counter = chain.deploy(counter_artifact)

        # 6a. Passing campaign with decorators + expected revert ignored
        passing_suite = chain.invariants()

        @passing_suite.action(weight=3)
        def inc(seed: int) -> str:
            counter.call("increment")
            return f"seed={seed}"

        @passing_suite.action
        def maybe_revert(seed: int) -> None:
            if seed % 2 == 0:
                raise RuntimeError("expected revert ignored by fuzzer")

        @passing_suite.invariant
        def round_non_negative() -> None:
            assert counter.read("round") >= 0

        @passing_suite.invariant(name="round_bounded_by_depth")
        def round_bounded() -> bool:
            return counter.read("round") <= 8

        pass_report = passing_suite.run(runs=8, depth=8, seed=42)
        self.assertIsInstance(pass_report, moonproof.InvariantReportDto)
        self.assertTrue(pass_report.passed, pass_report.pretty)
        self.assertIsNone(pass_report.failure)
        self.assertEqual(pass_report.runs_executed, 8)
        self.assertGreater(pass_report.reverts_ignored, 0)
        moonproof.assert_invariants_hold(pass_report)
        # Also verify state was restored cleanly after campaign
        self.assertEqual(counter.read("round"), 0)

        # 6b. Failing campaign with noisy noop action so delta-debugging shrinks it
        failing_suite = chain.invariants()
        failing_suite.add_action("inc", lambda seed: (counter.call("increment"), "inc")[1], weight=2)
        failing_suite.add_action("noop", lambda: "noop", weight=5)
        failing_suite.add_invariant(
            "round_lt_3",
            lambda: _assert_lt(counter.read("round"), 3),
        )

        fail_report = failing_suite.run(runs=12, depth=12, seed=7, max_shrink_steps=64)
        self.assertFalse(fail_report.passed)
        self.assertIsNotNone(fail_report.failure)
        failure = fail_report.failure
        assert failure is not None
        self.assertIsInstance(failure, moonproof.InvariantFailureDto)
        self.assertEqual(failure.invariant_name, "round_lt_3")
        self.assertEqual(len(failure.minimal_sequence), 3)
        self.assertLess(len(failure.minimal_sequence), len(failure.original_sequence))
        self.assertTrue(all(step.action_name == "inc" for step in failure.minimal_sequence))
        self.assertEqual(len(failure.state_diffs), 1)
        self.assertEqual(failure.state_diffs[0].changes[0].after, "3")

        with self.assertRaises(AssertionError) as ctx:
            moonproof.assert_invariants_hold(fail_report)
        self.assertIn("round_lt_3", str(ctx.exception))


def _assert_lt(actual: int, limit: int) -> None:
    if actual >= limit:
        raise AssertionError(f"round {actual} >= {limit}")


class FoundryApiAsyncTest(unittest.IsolatedAsyncioTestCase):
    """Asynchronous AsyncChain / AsyncContract / AsyncInvariantSuite tests."""

    async def test_async_foundry_api_and_invariants(self) -> None:
        counter_artifact = moonproof.load(COUNTER_DIR)
        registry_artifact = moonproof.load(REGISTRY_DIR)
        deposit_artifact = moonproof.load(TOKEN_DEPOSIT_DIR)

        chain = moonproof.async_simulator(zkir_check=True)
        self.assertTrue(chain.zkir_check_enabled)

        counter = await chain.deploy(counter_artifact)
        res = await counter.tx_with_diff("increment")
        self.assertEqual(len(res.receipt.zkir_reports), 1)
        self.assertEqual(res.diffs[0].changes[0].after, "1")

        # Async snapshot_scope
        async with chain.snapshot_scope():
            await counter.call("increment")
            self.assertEqual(await counter.read("round"), 2)
        self.assertEqual(await counter.read("round"), 1)

        # Async witness scope
        registry = await chain.deploy(registry_artifact)
        await registry.set_witness("localCount", 11)
        async with registry.witness(localCount=22):
            self.assertEqual(await registry.call("incrementBy", 1), 22)
            self.assertEqual(len(await registry.witness_calls()), 1)
        self.assertEqual(await registry.call("incrementBy", 1), 11)
        self.assertEqual(len(await registry.witness_calls()), 1)

        # Async audit
        self.assertTrue((await counter.audit()).clean)
        self.assertFalse((await registry.audit()).clean)

        # Async cheatcodes: deal, warp, prank_scope
        await chain.deal("bob", 250)
        self.assertEqual(await chain.balance("bob"), 250)
        t0 = await chain.now()
        await chain.warp(t0 + 500)
        self.assertEqual(await chain.now(), t0 + 500)

        deposit_contract = await chain.deploy(deposit_artifact)
        coin = _dummy_shielded_coin(10)
        with self.assertRaises(moonproof.TestkitError):
            await deposit_contract.call("deposit", coin, 100)
        async with chain.prank_scope("bob"):
            await deposit_contract.call("deposit", coin, 100)
        self.assertEqual(await chain.balance("bob"), 150)
        with self.assertRaises(moonproof.TestkitError):
            await deposit_contract.call("deposit", coin, 100)

        # Async profiler + ledgers
        self.assertGreaterEqual(len(await chain.profiler_summary()), 1)
        self.assertIn("counter", await chain.profiler_table())
        self.assertGreaterEqual(len(await chain.inspect_all_ledgers()), 3)

        # Async invariant suite (both passing and failing)
        suite = chain.invariants()

        @suite.action(weight=2)
        async def inc_async(seed: int) -> str:
            await counter.call("increment")
            return f"async:{seed}"

        @suite.invariant
        async def always_below_limit() -> None:
            val = await counter.read("round")
            assert val < 4, f"async round={val} >= 4"

        report = await suite.run(runs=4, depth=6, seed=123)
        self.assertFalse(report.passed)
        self.assertIsNotNone(report.failure)
        assert report.failure is not None
        self.assertEqual(report.failure.invariant_name, "always_below_limit")
        # Counter started at 1, so 3 increments reach 4
        self.assertEqual(len(report.failure.minimal_sequence), 3)


if __name__ == "__main__":
    unittest.main()
