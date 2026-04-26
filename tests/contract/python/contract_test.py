"""Python harness for the cross-binding contract test suite.

Loads `tests/contract/scenarios.json` and runs every scenario against
the Python binding, asserting the expected output. Mirrors the harness
in every other host language under `tests/bindings/<lang>/contract/`.

Per RFC 0001 §"Cross-binding contract tests": adding a scenario in
`scenarios.json` adds it to every host-language harness automatically.
Failures here mean the Python binding diverged from the spec; failures
in another binding mean *that* binding diverged.
"""
from __future__ import annotations

import asyncio
import base64
import json
import os
import sys
import unittest
from typing import Any

REPO_ROOT = os.path.abspath(os.path.join(os.path.dirname(__file__), "..", "..", ".."))
BINDINGS = os.path.join(REPO_ROOT, "bindings", "python")
if BINDINGS not in sys.path:
    sys.path.insert(0, BINDINGS)

import moonproof  # noqa: E402

SCENARIOS_PATH = os.path.join(REPO_ROOT, "tests", "contract", "scenarios.json")
COUNTER_IR_FIXTURE = os.path.join(
    REPO_ROOT, "crates", "runtime-ir", "tests", "fixtures", "counter.json"
)


def b64d(s: str) -> bytes:
    return base64.b64decode(s)


class _Reverser(moonproof.SigningProvider):
    """Deterministic test signer used by `sign_payloads_with_reverser`."""

    def sign(self, payload: moonproof.SecretBytes) -> bytes:
        return bytes(reversed(payload.expose()))


async def _run_scenario(scenario: dict[str, Any], case: unittest.TestCase) -> None:
    call = scenario["call"]

    if call == "moonproof_version":
        out = moonproof.moonproof_version()
        case.assertIsInstance(out, str)
        case.assertTrue(out, "moonproof_version returned empty string")

    elif call == "proof_versions":
        out = moonproof.proof_versions()
        case.assertIn(scenario["expect_contains"], out)

    elif call == "secret_bytes_round_trip":
        plaintext = b64d(scenario["args"]["plaintext_b64"])
        sb = moonproof.SecretBytes.from_plaintext(plaintext)
        case.assertEqual(sb.expose(), b64d(scenario["expect_b64"]))

    elif call == "secret_bytes_len":
        plaintext = b64d(scenario["args"]["plaintext_b64"])
        sb = moonproof.SecretBytes.from_plaintext(plaintext)
        case.assertEqual(sb.len(), scenario["expect_int"])

    elif call == "circuit_k_throws":
        prover = moonproof.Prover()
        expected_kind = scenario["expect_error"]
        kind_to_class = {
            "ZkirParse": moonproof.ProverError.ZkirParse,
            "Proving": moonproof.ProverError.Proving,
            "Verification": moonproof.ProverError.Verification,
            "SrsLoad": moonproof.ProverError.SrsLoad,
            "InvalidWitness": moonproof.ProverError.InvalidWitness,
            "Deserialization": moonproof.ProverError.Deserialization,
            "Io": moonproof.ProverError.Io,
            "Serialization": moonproof.ProverError.Serialization,
            "Internal": moonproof.ProverError.Internal,
        }
        with case.assertRaises(kind_to_class[expected_kind]):
            prover.circuit_k(scenario["args"]["zkir_json"])

    elif call == "sign_payloads_with_reverser":
        payloads = [b64d(p) for p in scenario["args"]["payloads_b64"]]
        sigs = await moonproof.sign_payloads(_Reverser(), payloads)
        expected = [b64d(p) for p in scenario["expect_b64_list"]]
        case.assertEqual(sigs, expected)

    elif call == "runtime_ir_handle_parses_counter_fixture":
        ir = moonproof.RuntimeIrHandle.from_path(COUNTER_IR_FIXTURE)
        case.assertIsNotNone(ir)

    elif call == "runtime_ir_handle_compiler_version_starts_with":
        ir = moonproof.RuntimeIrHandle.from_path(COUNTER_IR_FIXTURE)
        meta = ir.contract_metadata()
        prefix = scenario["args"]["expected_prefix"]
        case.assertTrue(
            meta.compiler_version.startswith(prefix),
            f"compiler_version {meta.compiler_version!r} does not start with {prefix!r}",
        )

    elif call == "runtime_ir_handle_has_at_least_one_circuit":
        ir = moonproof.RuntimeIrHandle.from_path(COUNTER_IR_FIXTURE)
        meta = ir.contract_metadata()
        case.assertGreaterEqual(meta.circuit_count, 1)

    elif call == "runtime_ir_handle_circuit_signature_includes":
        ir = moonproof.RuntimeIrHandle.from_path(COUNTER_IR_FIXTURE)
        names = [sig.name for sig in ir.circuit_signatures()]
        case.assertIn(scenario["args"]["expected_circuit_name"], names)

    else:
        case.fail(f"unhandled scenario call: {call}")


class ContractTest(unittest.IsolatedAsyncioTestCase):
    """Generated test method per scenario in scenarios.json."""


def _attach_scenarios() -> None:
    with open(SCENARIOS_PATH) as f:
        spec = json.load(f)

    for scenario in spec["scenarios"]:
        # Make a closure that captures the scenario by value (Python's
        # late-binding loop variable bites here without the default-arg
        # trick).
        async def runner(self, _s=scenario):
            await _run_scenario(_s, self)

        # Sanitize the scenario name into a valid test method name.
        method_name = "test_" + (
            scenario["name"]
            .replace(" ", "_")
            .replace("-", "_")
            .replace("'", "")
        )
        runner.__name__ = method_name
        setattr(ContractTest, method_name, runner)


_attach_scenarios()


if __name__ == "__main__":
    unittest.main()
