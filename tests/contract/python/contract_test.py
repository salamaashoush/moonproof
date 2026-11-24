"""Python harness for the cross-binding contract test suite.

Loads `tests/contract/scenarios.json` and runs every scenario against
the Python binding, asserting the expected output. Mirrors the harness
in every other host language under `tests/bindings/<lang>/contract/`.

Cross-binding contract tests contract: adding a scenario in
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
BINDINGS = os.path.join(REPO_ROOT, "bindings", "ffi", "python")
if BINDINGS not in sys.path:
    sys.path.insert(0, BINDINGS)

import moonproof  # noqa: E402

SCENARIOS_PATH = os.path.join(REPO_ROOT, "tests", "contract", "scenarios.json")
COUNTER_IR_FIXTURE = os.path.join(
    REPO_ROOT, "crates", "runtime-ir", "tests", "fixtures", "counter.cbor"
)


def b64d(s: str) -> bytes:
    return base64.b64decode(s)


class _Reverser(moonproof.SigningProvider):
    """Deterministic test signer used by `sign_payloads_with_reverser`."""

    def sign(self, payload: moonproof.SecretBytes) -> bytes:
        return bytes(reversed(payload.expose()))




GENERATED_FACADES = os.path.join(REPO_ROOT, "target", "generated-facades", "python")


def _load_generated_counter():
    """Import the codegen-emitted counter facade, generating it on demand."""
    src = os.path.join(GENERATED_FACADES, "counter.py")
    if not os.path.exists(src):
        import subprocess

        subprocess.run(
            [
                "cargo", "run", "-q", "-p", "moonproof-codegen", "--example", "emit",
                "--", "counter", "python", GENERATED_FACADES,
            ],
            cwd=REPO_ROOT,
            check=True,
        )
    if GENERATED_FACADES not in sys.path:
        sys.path.insert(0, GENERATED_FACADES)
    import counter as generated_counter  # noqa: E402

    return generated_counter


class _NoWitnesses(moonproof.Witnesses):
    def invoke(self, witness_name, args, private_state):
        raise RuntimeError(f"counter has no witnesses, got call for {witness_name!r}")


async def _generated_counter_round(increment: bool) -> int:
    gen = _load_generated_counter()
    contract = gen.Counter(_NoWitnesses())
    init = await contract.initial_state(
        gen.ConstructorContext(
            initial_private_state=None,
            coin_public_key_bytes=bytes([1] * 32),
        )
    )
    state = init.initial_contract_state_bytes
    if increment:
        res = await contract.circuits.increment(
            gen.CircuitContext(
                contract_address_bytes=bytes([7] * 32),
                contract_state_bytes=state,
                private_state=init.initial_private_state,
                coin_public_key_bytes=bytes([1] * 32),
                current_time_secs=0,
            )
        )
        state = res.context.contract_state_bytes
    return contract.ledger(state).round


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

    elif call == "generated_counter_initial_round":
        round_ = await _generated_counter_round(increment=False)
        case.assertEqual(round_, scenario["expect_int"])

    elif call == "generated_counter_increment_round":
        round_ = await _generated_counter_round(increment=True)
        case.assertEqual(round_, scenario["expect_int"])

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
