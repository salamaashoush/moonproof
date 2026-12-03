"""Idiomatic Python facade over the generated UniFFI bindings (`_native`).

Provides:
- Native Python value coercion (`to_runtime_value` / `from_runtime_value`) so
  callers pass and receive plain `int`, `str`, `bytes`, `bool`, `list`, `dict`,
  and `None` rather than raw `RuntimeValue` sum wrappers.
- Synchronous `Chain` / `Contract` (ideal for `pytest`, `unittest`, and CLI
  scripts) AND asynchronous `AsyncChain` / `AsyncContract` (for `asyncio`
  apps and servers), sharing the exact `@moonproof/node` mental model.
- Context managers (`with chain.batch():`, `with chain.snapshot():`).
- `iter_stream(stream)` async generator for UniFFI subscription streams.
"""

from __future__ import annotations

from collections.abc import AsyncIterator, Callable, Iterable, Iterator, Mapping
from contextlib import asynccontextmanager, contextmanager
from dataclasses import asdict, dataclass, fields, is_dataclass
import inspect
from typing import Any, Optional, Union

from . import _native
from ._native import (
    Account,
    ActionRecordDto,
    Artifact,
    BalanceChange,
    CallEffects,
    CallWithDiffResult,
    CircuitProfileRecord,
    ContractEvent,
    ContractStateDiffRecord,
    DeployOptions,
    FieldChangeRecord,
    HolderRef,
    InvariantActionSpec,
    InvariantConfigRecord,
    InvariantFailureDto,
    InvariantReportDto,
    InvariantSession,
    InvariantStep,
    LandedTx,
    LedgerContractSnapshotRecord,
    RuntimeValue,
    RuntimeValueEntry,
    StaticAuditReportRecord,
    StaticFindingRecord,
    TestkitError,
    WitnessCallRecord,
    Witnesses,
    ZkirCheckReportRecord,
)

NIGHT: str = _native.night_token()


def to_runtime_value(value: Any) -> RuntimeValue:
    """Convert a native Python value (or existing RuntimeValue) to RuntimeValue."""
    if isinstance(value, RuntimeValue):
        return value
    if value is None:
        return RuntimeValue.NULL()
    if isinstance(value, bool):
        return RuntimeValue.BOOL(value=value)
    if isinstance(value, int):
        return RuntimeValue.INT(value=str(value))
    if isinstance(value, (bytes, bytearray, memoryview)):
        return RuntimeValue.BYTES(value=bytes(value))
    if isinstance(value, str):
        return RuntimeValue.STR(value=value)
    if isinstance(value, (list, tuple)):
        return RuntimeValue.ARRAY(items=[to_runtime_value(v) for v in value])
    if isinstance(value, dict):
        return RuntimeValue.OBJECT(
            entries=[
                RuntimeValueEntry(key=str(k), value=to_runtime_value(v))
                for k, v in value.items()
            ]
        )
    if hasattr(_native, "JubjubPoint") and isinstance(value, (_native.JubjubPoint, _native.Curve25519Point)):
        return RuntimeValue.OBJECT(
            entries=[
                RuntimeValueEntry(key="x", value=RuntimeValue.BYTES(value=bytes(value.x))),
                RuntimeValueEntry(key="y", value=RuntimeValue.BYTES(value=bytes(value.y))),
            ]
        )
    if hasattr(_native, "Secp256k1Point") and isinstance(value, (_native.Secp256k1Point, _native.Secp256r1Point)):
        return RuntimeValue.OBJECT(
            entries=[
                RuntimeValueEntry(key="x", value=RuntimeValue.BYTES(value=bytes(value.x))),
                RuntimeValueEntry(key="y", value=RuntimeValue.BYTES(value=bytes(value.y))),
                RuntimeValueEntry(key="identity", value=RuntimeValue.BOOL(value=value.identity)),
            ]
        )
    if not isinstance(value, type) and hasattr(value, "to_runtime_value") and callable(value.to_runtime_value):
        return value.to_runtime_value()
    if is_dataclass(value) and not isinstance(value, type):
        return RuntimeValue.OBJECT(
            entries=[
                RuntimeValueEntry(key=f.name, value=to_runtime_value(getattr(value, f.name)))
                for f in fields(value)
            ]
        )
    raise TypeError(f"cannot convert {type(value).__name__!r} to moonproof RuntimeValue")


def from_runtime_value(value: RuntimeValue) -> Any:
    """Convert a RuntimeValue into a native Python value."""
    if isinstance(value, RuntimeValue.NULL):
        return None
    if isinstance(value, RuntimeValue.BOOL):
        return value.value
    if isinstance(value, RuntimeValue.INT):
        return int(value.value)
    if isinstance(value, RuntimeValue.BYTES):
        return bytes(value.value)
    if isinstance(value, RuntimeValue.STR):
        return value.value
    if isinstance(value, RuntimeValue.ARRAY):
        return [from_runtime_value(item) for item in value.items]
    if isinstance(value, RuntimeValue.OBJECT):
        return {entry.key: from_runtime_value(entry.value) for entry in value.entries}
    return value


def _holder_of(
    chain: _native.Chain,
    target: HolderRef | Account | Contract | AsyncContract | ContractHandle | str,
) -> HolderRef:
    if isinstance(target, HolderRef):
        return target
    if isinstance(target, (Contract, AsyncContract)):
        return target.holder
    if isinstance(target, ContractHandle):
        return target.holder
    if isinstance(target, Account):
        return HolderRef.USER(address=target.user_address_hex)
    if isinstance(target, str):
        return chain.holder_for_account(target)
    raise TypeError(
        f"expected HolderRef, Account, Contract, ContractHandle, or account name; got {type(target).__name__}"
    )


def _account_of(chain: _native.Chain, account: str | Account) -> Account:
    if isinstance(account, Account):
        return account
    if isinstance(account, str):
        return chain.account(account)
    raise TypeError(f"expected Account or account name str; got {type(account).__name__}")


def _deploy_options(
    account: str | None = None,
    args: Any = None,
    private_state: Any = None,
) -> DeployOptions:
    return DeployOptions(
        account=account,
        args=None if args is None else to_runtime_value(args),
        private_state=None if private_state is None else to_runtime_value(private_state),
    )


class _CallableList(list):
    """A `list` that also supports zero-arg call syntax (`x()` == `x`)."""

    def __call__(self) -> _CallableList:
        return self


class Receipt:
    """Ergonomic wrapper over a UniFFI `Receipt`."""

    def __init__(self, raw: _native.Receipt) -> None:
        self._raw = raw

    @property
    def raw(self) -> _native.Receipt:
        return self._raw

    @property
    def value(self) -> Any:
        """Decoded Python value returned by the circuit."""
        return from_runtime_value(self._raw.result())

    @property
    def zkir_reports(self) -> list[ZkirCheckReportRecord]:
        return _CallableList(self._raw.zkir_reports())

    @property
    def state_diffs(self) -> list[ContractStateDiffRecord]:
        return _CallableList(self._raw.state_diffs())

    def result(self) -> RuntimeValue:
        return self._raw.result()

    def tx_hash(self) -> str | None:
        return self._raw.tx_hash()

    def block_height(self) -> int | None:
        return self._raw.block_height()

    def effects(self) -> CallEffects:
        return self._raw.effects()

    def events(self) -> list[ContractEvent]:
        return self._raw.events()

    def emitted_kind(self, kind: str) -> bool:
        return self._raw.emitted_kind(kind)

    def emitted_tag(self, tag: int) -> bool:
        return self._raw.emitted_tag(tag)

    def balance_change(self, holder: HolderRef, token: str | None = None) -> str:
        return self._raw.balance_change(holder, token)

    def balance_changes(self) -> list[BalanceChange]:
        return self._raw.balance_changes()

    def calls(self) -> list[Any]:
        return self._raw.calls()

    def public_data(self) -> bytes:
        return bytes(self._raw.public_data())

    def exposes_bytes(self, secret: bytes) -> bool:
        return self._raw.exposes_bytes(bytes(secret))

    def exposes_string(self, secret: str) -> bool:
        return self._raw.exposes_string(secret)

    def exposes_int(self, secret: int | str) -> bool:
        return self._raw.exposes_int(str(secret))

    def exposes(self, secret: bytes | str | int) -> bool:
        if isinstance(secret, (bytes, bytearray)):
            return self._raw.exposes_bytes(bytes(secret))
        if isinstance(secret, str):
            return self._raw.exposes_string(secret)
        if isinstance(secret, int) and not isinstance(secret, bool):
            return self._raw.exposes_int(str(secret))
        raise TypeError("secret must be bytes, str, or int")

    def __repr__(self) -> str:
        return f"Receipt(tx_hash={self.tx_hash()!r}, block_height={self.block_height()!r})"


class Contract:
    """Synchronous handle to a deployed or joined contract on a [`Chain`]."""

    def __init__(self, raw: _native.Contract, active_batch_ref: list[int | None] | None = None) -> None:
        self._raw = raw
        self._active_batch = active_batch_ref if active_batch_ref is not None else [None]

    @property
    def raw(self) -> _native.Contract:
        return self._raw

    @property
    def name(self) -> str:
        return self._raw.name()

    @property
    def address(self) -> str:
        return self._raw.address()

    @property
    def holder(self) -> HolderRef:
        return self._raw.holder()

    @property
    def account(self) -> Account:
        return self._raw.account()

    def as_(self, account: str | Account) -> Contract:
        name = account.name if isinstance(account, Account) else account
        return Contract(self._raw.as_account(name), self._active_batch)

    def as_account(self, account: str | Account) -> Contract:
        return self.as_(account)

    def call(self, circuit: str, *args: Any) -> Any:
        rv_args = [to_runtime_value(a) for a in args]
        batch_id = self._active_batch[0]
        if batch_id is not None:
            receipt = self._raw.call_in_batch_sync(batch_id, circuit, rv_args)
            return from_runtime_value(receipt.result())
        return from_runtime_value(self._raw.call_sync(circuit, rv_args))

    def tx(self, circuit: str, *args: Any) -> Receipt:
        rv_args = [to_runtime_value(a) for a in args]
        batch_id = self._active_batch[0]
        if batch_id is not None:
            return Receipt(self._raw.call_in_batch_sync(batch_id, circuit, rv_args))
        return Receipt(self._raw.tx_sync(circuit, rv_args))

    def tx_with_diff(self, circuit: str, *args: Any) -> CallWithDiffResult:
        """Call `circuit` and return both the `Receipt` and per-contract ledger state diffs."""
        rv_args = [to_runtime_value(a) for a in args]
        res = self._raw.call_with_diff_sync(circuit, rv_args)
        return CallWithDiffResult(receipt=Receipt(res.receipt), diffs=res.diffs)

    def call_with_diff(self, circuit: str, *args: Any) -> CallWithDiffResult:
        """Call `circuit` and return both the `Receipt` and per-contract ledger state diffs."""
        return self.tx_with_diff(circuit, *args)

    def prove(self, circuit: str, *args: Any) -> bytes:
        """Generate an unbalanced, ZK-proven `ProvenTx` payload without submitting."""
        rv_args = [to_runtime_value(a) for a in args]
        return bytes(self._raw.prove_sync(circuit, rv_args))

    def read(self, field: str) -> Any:
        return from_runtime_value(self._raw.read_sync(field))

    def state(self) -> dict[str, Any]:
        return from_runtime_value(self._raw.state_sync())

    def private_state(self) -> Any:
        return from_runtime_value(self._raw.private_state_sync())

    def public_state(self) -> bytes:
        return bytes(self._raw.public_state_sync())

    def minted_token(self, domain_sep: bytes) -> str:
        return self._raw.minted_token_sync(domain_sep)

    def merkle_path(self, field: str, leaf: Any, index: int | None = None) -> Any:
        path = self._raw.merkle_path_sync(field, to_runtime_value(leaf), index)
        return None if path is None else from_runtime_value(path)

    def exposes(self, secret: bytes | str | int) -> bool:
        if isinstance(secret, (bytes, bytearray)):
            return self._raw.exposes_bytes_sync(bytes(secret))
        if isinstance(secret, str):
            return self._raw.exposes_string_sync(secret)
        if isinstance(secret, int) and not isinstance(secret, bool):
            return self._raw.exposes_int_sync(str(secret))
        raise TypeError("secret must be bytes, str, or int")

    def set_witness(self, name: str, value: Any) -> Contract:
        """Override witness `name` to return `value` on subsequent calls."""
        self._raw.set_witness_sync(name, to_runtime_value(value))
        return self

    def set_witness_with_state(self, name: str, value: Any, next_state: Any) -> Contract:
        """Override witness `name` to return `value` and advance private state to `next_state`."""
        self._raw.set_witness_with_state_sync(
            name, to_runtime_value(value), to_runtime_value(next_state)
        )
        return self

    def set_witness_sequence(self, name: str, values: Iterable[Any]) -> Contract:
        """Queue a FIFO sequence of return values for witness `name`."""
        self._raw.set_witness_sequence_sync(name, [to_runtime_value(v) for v in values])
        return self

    def remove_witness(self, name: str) -> Contract:
        """Remove any dynamic override for witness `name`."""
        self._raw.remove_witness_sync(name)
        return self

    def clear_witnesses(self) -> Contract:
        """Clear all dynamic witness overrides on this contract."""
        self._raw.clear_witnesses_sync()
        return self

    def witness_calls(self) -> list[WitnessCallRecord]:
        """Return the recorded log of witness invocations for this contract."""
        return self._raw.witness_calls_sync()

    def clear_witness_log(self) -> None:
        """Clear the recorded witness invocation log for this contract."""
        self._raw.clear_witness_log_sync()

    def snapshot_witnesses(self) -> int:
        """Snapshot the current dynamic witness override table."""
        return int(self._raw.snapshot_witnesses_sync())

    def revert_witnesses(self, snapshot_id: int) -> None:
        """Revert dynamic witness overrides to a previously captured snapshot."""
        self._raw.revert_witnesses_sync(snapshot_id)

    @contextmanager
    def witness(
        self,
        overrides: Mapping[str, Any] | None = None,
        /,
        **kwargs: Any,
    ) -> Iterator[Contract]:
        """Temporarily override witnesses for the duration of a `with` block; always reverts on exit."""
        merged: dict[str, Any] = {}
        if overrides is not None:
            if not isinstance(overrides, Mapping):
                raise TypeError(f"witness overrides must be a mapping; got {type(overrides).__name__}")
            merged.update(overrides)
        merged.update(kwargs)
        snap = self._raw.snapshot_witnesses_sync()
        try:
            for w_name, w_val in merged.items():
                self._raw.set_witness_sync(w_name, to_runtime_value(w_val))
            yield self
        finally:
            self._raw.revert_witnesses_sync(snap)

    def static_audit(self) -> StaticAuditReportRecord:
        """Run the static MP001-MP005 privacy and soundness audit on this contract."""
        return self._raw.static_audit_sync()

    def audit(self) -> StaticAuditReportRecord:
        """Alias for `static_audit()`."""
        return self._raw.static_audit_sync()

    def assert_privacy_clean(self) -> StaticAuditReportRecord:
        """Run the static privacy audit and raise if any finding fails the threshold."""
        return self._raw.assert_privacy_clean_sync()

    def remove_verifier_key(self, circuit: str) -> LandedTx | None:
        return self._raw.remove_verifier_key_sync(circuit)

    def insert_verifier_key(self, circuit: str, verifier_key: bytes) -> LandedTx | None:
        return self._raw.insert_verifier_key_sync(circuit, verifier_key)

    def replace_authority(self, signing_key: bytes) -> LandedTx | None:
        return self._raw.replace_authority_sync(signing_key)


class Chain:
    """Synchronous simulator or network chain for Python tests and scripts."""

    def __init__(self, raw: _native.Chain) -> None:
        self._raw = raw
        self._active_batch: list[int | None] = [None]

    @property
    def raw(self) -> _native.Chain:
        return self._raw

    @property
    def kind(self) -> str:
        return self._raw.kind()

    @property
    def zkir_check_enabled(self) -> bool:
        """Whether live ZKIR v3.2 verification runs on every simulated call."""
        return bool(self._raw.zkir_check_enabled())

    @zkir_check_enabled.setter
    def zkir_check_enabled(self, enabled: bool) -> None:
        self._raw.set_zkir_check(bool(enabled))

    def set_zkir_check(self, enabled: bool) -> Chain:
        """Enable or disable live ZKIR v3.2 verification on simulated calls."""
        self._raw.set_zkir_check(bool(enabled))
        return self

    def zkir_check(self, enabled: bool = True) -> Chain:
        """Fluent alias for `set_zkir_check(enabled)`."""
        self._raw.set_zkir_check(bool(enabled))
        return self

    def deploy(
        self,
        contract: str | Artifact,
        *,
        as_: str | Account | None = None,
        args: Any = None,
        private_state: Any = None,
        witnesses: Witnesses | None = None,
    ) -> Contract:
        account_name = as_.name if isinstance(as_, Account) else as_
        has_opts = (
            account_name is not None
            or args is not None
            or private_state is not None
            or witnesses is not None
        )
        if isinstance(contract, Artifact):
            raw = (
                self._raw.deploy_artifact_with_sync(
                    contract, _deploy_options(account_name, args, private_state), witnesses
                )
                if has_opts
                else self._raw.deploy_artifact_sync(contract)
            )
        else:
            raw = (
                self._raw.deploy_with_sync(
                    contract, _deploy_options(account_name, args, private_state), witnesses
                )
                if has_opts
                else self._raw.deploy_sync(contract)
            )
        return Contract(raw, self._active_batch)

    def join(
        self,
        contract: str | Artifact,
        address: str,
        *,
        private_state: Any = None,
        witnesses: Witnesses | None = None,
    ) -> Contract:
        has_opts = private_state is not None or witnesses is not None
        ps = None if private_state is None else to_runtime_value(private_state)
        if isinstance(contract, Artifact):
            raw = (
                self._raw.join_artifact_with_sync(contract, address, ps, witnesses)
                if has_opts
                else self._raw.join_artifact_sync(contract, address)
            )
        else:
            raw = (
                self._raw.join_with_sync(contract, address, ps, witnesses)
                if has_opts
                else self._raw.join_sync(contract, address)
            )
        return Contract(raw, self._active_batch)

    def account(self, name: str) -> Account:
        return self._raw.account(name)

    def fund(
        self,
        holder: HolderRef | Account | Contract | ContractHandle | str,
        amount: int,
        token: str | None = None,
    ) -> None:
        self._raw.fund_sync(_holder_of(self._raw, holder), str(amount), token)

    def deal(
        self,
        holder: HolderRef | Account | Contract | ContractHandle | str,
        amount: int,
        token: str | None = None,
    ) -> None:
        """Set `holder`'s exact balance of `token` (NIGHT by default) to `amount`."""
        self._raw.deal_sync(_holder_of(self._raw, holder), str(amount), token)

    def balance(
        self,
        holder: HolderRef | Account | Contract | ContractHandle | str,
        token: str | None = None,
    ) -> int:
        return int(self._raw.balance_sync(_holder_of(self._raw, holder), token))

    def now(self) -> int:
        return int(self._raw.now_sync())

    def advance(self, seconds: int) -> None:
        self._raw.advance_sync(seconds)

    def warp(self, timestamp_secs: int) -> None:
        """Set the simulated block timestamp directly to `timestamp_secs`."""
        self._raw.warp_sync(int(timestamp_secs))

    def prank(self, account: str | Account) -> None:
        """Override the caller identity for the next call only."""
        self._raw.prank_sync(_account_of(self._raw, account))

    def start_prank(self, account: str | Account) -> None:
        """Override the caller identity for all subsequent calls until `stop_prank()`."""
        self._raw.start_prank_sync(_account_of(self._raw, account))

    def stop_prank(self) -> None:
        """Clear any active caller-identity override."""
        self._raw.stop_prank_sync()

    def snapshot(self) -> int:
        return int(self._raw.snapshot_sync())

    def revert(self, snapshot_id: int) -> None:
        self._raw.revert_sync(snapshot_id)

    def diff_since(self, snapshot_id: int) -> list[ContractStateDiffRecord]:
        """Compute structured per-contract ledger state diffs since `snapshot_id`."""
        return self._raw.diff_since_sync(snapshot_id)

    def profiler_summary(self) -> list[CircuitProfileRecord]:
        """Return per-circuit 5D execution & cost profile records."""
        return self._raw.profiler_summary_sync()

    def profiler_table(self) -> str:
        """Return a formatted Markdown table of per-circuit profiler metrics."""
        return self._raw.profiler_table_sync()

    def profiler_json(self) -> str:
        """Return profiler metrics serialized as JSON."""
        return self._raw.profiler_json_sync()

    def reset_profiler(self) -> None:
        """Reset all accumulated profiler metrics on this chain."""
        self._raw.reset_profiler_sync()

    def inspect_all_ledgers(self) -> list[LedgerContractSnapshotRecord]:
        """Inspect the public ledger fields of every deployed contract on this chain."""
        return self._raw.inspect_all_ledgers_sync()

    def invariants(self) -> InvariantSuite:
        """Create a declarative/fluent stateful invariant fuzzing suite bound to this chain."""
        return InvariantSuite(self)

    @contextmanager
    def batch(self) -> Iterator[int]:
        """Run calls inside an atomic batch; commits on clean exit, aborts on exception."""
        batch_id = self._raw.begin_batch_sync()
        prev = self._active_batch[0]
        self._active_batch[0] = batch_id
        try:
            yield batch_id
        except BaseException:
            self._active_batch[0] = prev
            self._raw.abort_batch_sync(batch_id)
            raise
        else:
            self._active_batch[0] = prev
            self._raw.commit_batch_sync(batch_id)

    @contextmanager
    def snapshot_scope(self) -> Iterator[int]:
        """Take a snapshot and automatically revert when exiting the `with` block."""
        snap = self._raw.snapshot_sync()
        try:
            yield snap
        finally:
            self._raw.revert_sync(snap)

    @contextmanager
    def prank_scope(self, account: str | Account) -> Iterator[Account]:
        """Act as `account` for the duration of the `with` block; always stops on exit."""
        acc = _account_of(self._raw, account)
        self._raw.start_prank_sync(acc)
        try:
            yield acc
        finally:
            self._raw.stop_prank_sync()


class AsyncContract:
    """Asynchronous handle to a deployed or joined contract on an [`AsyncChain`]."""

    def __init__(self, raw: _native.Contract, active_batch_ref: list[int | None] | None = None) -> None:
        self._raw = raw
        self._active_batch = active_batch_ref if active_batch_ref is not None else [None]

    @property
    def raw(self) -> _native.Contract:
        return self._raw

    @property
    def name(self) -> str:
        return self._raw.name()

    @property
    def address(self) -> str:
        return self._raw.address()

    @property
    def holder(self) -> HolderRef:
        return self._raw.holder()

    @property
    def account(self) -> Account:
        return self._raw.account()

    def as_(self, account: str | Account) -> AsyncContract:
        name = account.name if isinstance(account, Account) else account
        return AsyncContract(self._raw.as_account(name), self._active_batch)

    def as_account(self, account: str | Account) -> AsyncContract:
        return self.as_(account)

    async def call(self, circuit: str, *args: Any) -> Any:
        rv_args = [to_runtime_value(a) for a in args]
        batch_id = self._active_batch[0]
        if batch_id is not None:
            receipt = await self._raw.call_in_batch(batch_id, circuit, rv_args)
            return from_runtime_value(receipt.result())
        return from_runtime_value(await self._raw.call(circuit, rv_args))

    async def tx(self, circuit: str, *args: Any) -> Receipt:
        rv_args = [to_runtime_value(a) for a in args]
        batch_id = self._active_batch[0]
        if batch_id is not None:
            return Receipt(await self._raw.call_in_batch(batch_id, circuit, rv_args))
        return Receipt(await self._raw.tx(circuit, rv_args))

    async def tx_with_diff(self, circuit: str, *args: Any) -> CallWithDiffResult:
        """Call `circuit` and return both the `Receipt` and per-contract ledger state diffs."""
        rv_args = [to_runtime_value(a) for a in args]
        res = await self._raw.call_with_diff(circuit, rv_args)
        return CallWithDiffResult(receipt=Receipt(res.receipt), diffs=res.diffs)

    async def call_with_diff(self, circuit: str, *args: Any) -> CallWithDiffResult:
        """Call `circuit` and return both the `Receipt` and per-contract ledger state diffs."""
        return await self.tx_with_diff(circuit, *args)

    async def prove(self, circuit: str, *args: Any) -> bytes:
        """Generate an unbalanced, ZK-proven `ProvenTx` payload without submitting."""
        rv_args = [to_runtime_value(a) for a in args]
        return bytes(await self._raw.prove(circuit, rv_args))

    async def merkle_path(self, field: str, leaf: Any, index: int | None = None) -> Any:
        path = await self._raw.merkle_path(field, to_runtime_value(leaf), index)
        return None if path is None else from_runtime_value(path)

    async def read(self, field: str) -> Any:
        return from_runtime_value(await self._raw.read(field))

    async def state(self) -> dict[str, Any]:
        return from_runtime_value(await self._raw.state())

    async def private_state(self) -> Any:
        return from_runtime_value(await self._raw.private_state())

    async def public_state(self) -> bytes:
        return bytes(await self._raw.public_state())

    async def exposes(self, secret: bytes | str | int) -> bool:
        if isinstance(secret, (bytes, bytearray)):
            return await self._raw.exposes_bytes(bytes(secret))
        if isinstance(secret, str):
            return await self._raw.exposes_string(secret)
        if isinstance(secret, int) and not isinstance(secret, bool):
            return await self._raw.exposes_int(str(secret))
        raise TypeError("secret must be bytes, str, or int")

    async def set_witness(self, name: str, value: Any) -> AsyncContract:
        await self._raw.set_witness(name, to_runtime_value(value))
        return self

    async def set_witness_with_state(self, name: str, value: Any, next_state: Any) -> AsyncContract:
        await self._raw.set_witness_with_state(
            name, to_runtime_value(value), to_runtime_value(next_state)
        )
        return self

    async def set_witness_sequence(self, name: str, values: Iterable[Any]) -> AsyncContract:
        await self._raw.set_witness_sequence(name, [to_runtime_value(v) for v in values])
        return self

    async def remove_witness(self, name: str) -> AsyncContract:
        await self._raw.remove_witness(name)
        return self

    async def clear_witnesses(self) -> AsyncContract:
        await self._raw.clear_witnesses()
        return self

    async def witness_calls(self) -> list[WitnessCallRecord]:
        return await self._raw.witness_calls()

    async def clear_witness_log(self) -> None:
        await self._raw.clear_witness_log()

    async def snapshot_witnesses(self) -> int:
        return int(await self._raw.snapshot_witnesses())

    async def revert_witnesses(self, snapshot_id: int) -> None:
        await self._raw.revert_witnesses(snapshot_id)

    @asynccontextmanager
    async def witness(
        self,
        overrides: Mapping[str, Any] | None = None,
        /,
        **kwargs: Any,
    ) -> AsyncIterator[AsyncContract]:
        """Temporarily override witnesses for an `async with` block; always reverts on exit."""
        merged: dict[str, Any] = {}
        if overrides is not None:
            if not isinstance(overrides, Mapping):
                raise TypeError(f"witness overrides must be a mapping; got {type(overrides).__name__}")
            merged.update(overrides)
        merged.update(kwargs)
        snap = await self._raw.snapshot_witnesses()
        try:
            for w_name, w_val in merged.items():
                await self._raw.set_witness(w_name, to_runtime_value(w_val))
            yield self
        finally:
            await self._raw.revert_witnesses(snap)

    async def static_audit(self) -> StaticAuditReportRecord:
        return await self._raw.static_audit()

    async def audit(self) -> StaticAuditReportRecord:
        return await self._raw.static_audit()

    async def assert_privacy_clean(self) -> StaticAuditReportRecord:
        return await self._raw.assert_privacy_clean()


class AsyncChain:
    """Asynchronous simulator or network chain for `asyncio` applications."""

    def __init__(self, raw: _native.Chain) -> None:
        self._raw = raw
        self._active_batch: list[int | None] = [None]

    @property
    def raw(self) -> _native.Chain:
        return self._raw

    @property
    def kind(self) -> str:
        return self._raw.kind()

    @property
    def zkir_check_enabled(self) -> bool:
        """Whether live ZKIR v3.2 verification runs on every simulated call."""
        return bool(self._raw.zkir_check_enabled())

    @zkir_check_enabled.setter
    def zkir_check_enabled(self, enabled: bool) -> None:
        self._raw.set_zkir_check(bool(enabled))

    def set_zkir_check(self, enabled: bool) -> AsyncChain:
        """Enable or disable live ZKIR v3.2 verification on simulated calls."""
        self._raw.set_zkir_check(bool(enabled))
        return self

    def zkir_check(self, enabled: bool = True) -> AsyncChain:
        """Fluent alias for `set_zkir_check(enabled)`."""
        self._raw.set_zkir_check(bool(enabled))
        return self

    async def deploy(
        self,
        contract: str | Artifact,
        *,
        as_: str | Account | None = None,
        args: Any = None,
        private_state: Any = None,
        witnesses: Witnesses | None = None,
    ) -> AsyncContract:
        account_name = as_.name if isinstance(as_, Account) else as_
        has_opts = (
            account_name is not None
            or args is not None
            or private_state is not None
            or witnesses is not None
        )
        if isinstance(contract, Artifact):
            raw = (
                await self._raw.deploy_artifact_with(
                    contract, _deploy_options(account_name, args, private_state), witnesses
                )
                if has_opts
                else await self._raw.deploy_artifact(contract)
            )
        else:
            raw = (
                await self._raw.deploy_with(
                    contract, _deploy_options(account_name, args, private_state), witnesses
                )
                if has_opts
                else await self._raw.deploy(contract)
            )
        return AsyncContract(raw, self._active_batch)

    async def join(
        self,
        contract: str | Artifact,
        address: str,
        *,
        private_state: Any = None,
        witnesses: Witnesses | None = None,
    ) -> AsyncContract:
        has_opts = private_state is not None or witnesses is not None
        ps = None if private_state is None else to_runtime_value(private_state)
        if isinstance(contract, Artifact):
            raw = (
                await self._raw.join_artifact_with(contract, address, ps, witnesses)
                if has_opts
                else await self._raw.join_artifact(contract, address)
            )
        else:
            raw = (
                await self._raw.join_with(contract, address, ps, witnesses)
                if has_opts
                else await self._raw.join(contract, address)
            )
        return AsyncContract(raw, self._active_batch)

    def account(self, name: str) -> Account:
        return self._raw.account(name)

    async def fund(
        self,
        holder: HolderRef | Account | AsyncContract | ContractHandle | str,
        amount: int,
        token: str | None = None,
    ) -> None:
        await self._raw.fund(_holder_of(self._raw, holder), str(amount), token)

    async def deal(
        self,
        holder: HolderRef | Account | AsyncContract | ContractHandle | str,
        amount: int,
        token: str | None = None,
    ) -> None:
        """Set `holder`'s exact balance of `token` (NIGHT by default) to `amount`."""
        await self._raw.deal(_holder_of(self._raw, holder), str(amount), token)

    async def balance(
        self,
        holder: HolderRef | Account | AsyncContract | ContractHandle | str,
        token: str | None = None,
    ) -> int:
        return int(await self._raw.balance(_holder_of(self._raw, holder), token))

    async def now(self) -> int:
        return int(await self._raw.now())

    async def advance(self, seconds: int) -> None:
        await self._raw.advance(seconds)

    async def warp(self, timestamp_secs: int) -> None:
        """Set the simulated block timestamp directly to `timestamp_secs`."""
        await self._raw.warp(int(timestamp_secs))

    async def prank(self, account: str | Account) -> None:
        """Override the caller identity for the next call only."""
        await self._raw.prank(_account_of(self._raw, account))

    async def start_prank(self, account: str | Account) -> None:
        """Override the caller identity for all subsequent calls until `stop_prank()`."""
        await self._raw.start_prank(_account_of(self._raw, account))

    async def stop_prank(self) -> None:
        """Clear any active caller-identity override."""
        await self._raw.stop_prank()

    async def snapshot(self) -> int:
        return int(await self._raw.snapshot())

    async def revert(self, snapshot_id: int) -> None:
        await self._raw.revert(snapshot_id)

    async def diff_since(self, snapshot_id: int) -> list[ContractStateDiffRecord]:
        return await self._raw.diff_since(snapshot_id)

    async def profiler_summary(self) -> list[CircuitProfileRecord]:
        return await self._raw.profiler_summary()

    async def profiler_table(self) -> str:
        return await self._raw.profiler_table()

    async def profiler_json(self) -> str:
        return await self._raw.profiler_json()

    async def reset_profiler(self) -> None:
        await self._raw.reset_profiler()

    async def inspect_all_ledgers(self) -> list[LedgerContractSnapshotRecord]:
        return await self._raw.inspect_all_ledgers()

    def invariants(self) -> AsyncInvariantSuite:
        """Create a declarative/fluent async stateful invariant fuzzing suite bound to this chain."""
        return AsyncInvariantSuite(self)

    @asynccontextmanager
    async def batch(self) -> AsyncIterator[int]:
        batch_id = await self._raw.begin_batch()
        prev = self._active_batch[0]
        self._active_batch[0] = batch_id
        try:
            yield batch_id
        except BaseException:
            self._active_batch[0] = prev
            await self._raw.abort_batch(batch_id)
            raise
        else:
            self._active_batch[0] = prev
            await self._raw.commit_batch(batch_id)

    @asynccontextmanager
    async def snapshot_scope(self) -> AsyncIterator[int]:
        snap = await self._raw.snapshot()
        try:
            yield snap
        finally:
            await self._raw.revert(snap)

    @asynccontextmanager
    async def prank_scope(self, account: str | Account) -> AsyncIterator[Account]:
        """Act as `account` for the duration of the `async with` block; always stops on exit."""
        acc = _account_of(self._raw, account)
        await self._raw.start_prank(acc)
        try:
            yield acc
        finally:
            await self._raw.stop_prank()


def _invoke_action_fn(fn: Callable[..., Any], step_seed: int, step_index: int) -> Any:
    sig = inspect.signature(fn)
    positional = [
        p
        for p in sig.parameters.values()
        if p.kind in (inspect.Parameter.POSITIONAL_ONLY, inspect.Parameter.POSITIONAL_OR_KEYWORD)
    ]
    has_varargs = any(p.kind == inspect.Parameter.VAR_POSITIONAL for p in sig.parameters.values())
    if has_varargs or len(positional) == 1:
        return fn(step_seed)
    if len(positional) == 0:
        return fn()
    return fn(step_seed, step_index)


class InvariantSuite:
    """Declarative and fluent stateful invariant fuzzing suite over a synchronous [`Chain`]."""

    def __init__(self, chain: Chain) -> None:
        self._chain = chain
        self._actions: list[tuple[str, int, Callable[..., Any]]] = []
        self._invariants: list[tuple[str, Callable[[], Any]]] = []

    def add_action(
        self,
        name: str,
        fn: Callable[..., Any],
        *,
        weight: int = 1,
    ) -> InvariantSuite:
        """Register an action callback with an optional selection `weight` (>= 1)."""
        if weight < 1:
            raise ValueError(f"action weight must be >= 1; got {weight}")
        self._actions.append((name, int(weight), fn))
        return self

    def action(
        self,
        fn_or_name: Callable[..., Any] | str | None = None,
        *,
        weight: int = 1,
        name: str | None = None,
    ) -> Any:
        """Decorator registering an invariant action.

        Supports `@suite.action`, `@suite.action(weight=4)`,
        `@suite.action(name="deposit", weight=4)`, and `@suite.action("deposit", weight=4)`.
        """
        if callable(fn_or_name):
            self.add_action(name or fn_or_name.__name__, fn_or_name, weight=weight)
            return fn_or_name
        explicit_name = fn_or_name if isinstance(fn_or_name, str) else name

        def decorator(fn: Callable[..., Any]) -> Callable[..., Any]:
            self.add_action(explicit_name or fn.__name__, fn, weight=weight)
            return fn

        return decorator

    def add_invariant(self, name: str, fn: Callable[[], Any]) -> InvariantSuite:
        """Register an invariant predicate/assertion checked after every successful step."""
        self._invariants.append((name, fn))
        return self

    def invariant(
        self,
        fn_or_name: Callable[[], Any] | str | None = None,
        *,
        name: str | None = None,
    ) -> Any:
        """Decorator registering an invariant check.

        Supports `@suite.invariant`, `@suite.invariant(name="...")`, and `@suite.invariant("...")`.
        """
        if callable(fn_or_name):
            self.add_invariant(name or fn_or_name.__name__, fn_or_name)
            return fn_or_name
        explicit_name = fn_or_name if isinstance(fn_or_name, str) else name

        def decorator(fn: Callable[[], Any]) -> Callable[[], Any]:
            self.add_invariant(explicit_name or fn.__name__, fn)
            return fn

        return decorator

    def run(
        self,
        *,
        runs: int = 32,
        depth: int = 16,
        seed: int = 0x5EED,
        max_shrink_steps: int = 64,
    ) -> InvariantReportDto:
        """Execute the stateful invariant fuzzing campaign and return its report."""
        specs = [
            InvariantActionSpec(name=a_name, weight=weight)
            for a_name, weight, _ in self._actions
        ]
        inv_names = [i_name for i_name, _ in self._invariants]
        cfg = InvariantConfigRecord(
            runs=int(runs),
            depth=int(depth),
            seed=int(seed),
            max_shrink_steps=int(max_shrink_steps),
        )
        session = self._chain.raw.begin_invariants(specs, inv_names, cfg)
        while True:
            step = session.next_step_sync()
            if step.is_RUN_ACTION():
                _, _, fn = self._actions[step.action_index]
                try:
                    res = _invoke_action_fn(fn, step.step_seed, step.step_index)
                except Exception as exc:
                    session.submit_action_sync(False, str(exc))
                else:
                    detail = "" if res is None else str(res)
                    session.submit_action_sync(True, detail)
            elif step.is_CHECK_INVARIANT():
                inv_name, fn = self._invariants[step.invariant_index]
                try:
                    res = fn()
                except Exception as exc:
                    msg = str(exc) or type(exc).__name__
                    session.submit_invariant_sync(msg)
                else:
                    if res is False:
                        session.submit_invariant_sync(f"invariant `{inv_name}` returned False")
                    else:
                        session.submit_invariant_sync(None)
            elif step.is_FINISHED():
                return step.report
            else:  # pragma: no cover
                raise RuntimeError(f"unexpected InvariantStep variant: {step!r}")

    def assert_holds(
        self,
        *,
        runs: int = 32,
        depth: int = 16,
        seed: int = 0x5EED,
        max_shrink_steps: int = 64,
    ) -> InvariantReportDto:
        """Run the invariant campaign and raise `AssertionError` if any invariant fails."""
        return assert_invariants_hold(
            self.run(runs=runs, depth=depth, seed=seed, max_shrink_steps=max_shrink_steps)
        )


class AsyncInvariantSuite:
    """Declarative and fluent stateful invariant fuzzing suite over an [`AsyncChain`]."""

    def __init__(self, chain: AsyncChain) -> None:
        self._chain = chain
        self._actions: list[tuple[str, int, Callable[..., Any]]] = []
        self._invariants: list[tuple[str, Callable[[], Any]]] = []

    def add_action(
        self,
        name: str,
        fn: Callable[..., Any],
        *,
        weight: int = 1,
    ) -> AsyncInvariantSuite:
        """Register a sync or async action callback with an optional selection `weight` (>= 1)."""
        if weight < 1:
            raise ValueError(f"action weight must be >= 1; got {weight}")
        self._actions.append((name, int(weight), fn))
        return self

    def action(
        self,
        fn_or_name: Callable[..., Any] | str | None = None,
        *,
        weight: int = 1,
        name: str | None = None,
    ) -> Any:
        """Decorator registering a sync or async invariant action."""
        if callable(fn_or_name):
            self.add_action(name or fn_or_name.__name__, fn_or_name, weight=weight)
            return fn_or_name
        explicit_name = fn_or_name if isinstance(fn_or_name, str) else name

        def decorator(fn: Callable[..., Any]) -> Callable[..., Any]:
            self.add_action(explicit_name or fn.__name__, fn, weight=weight)
            return fn

        return decorator

    def add_invariant(self, name: str, fn: Callable[[], Any]) -> AsyncInvariantSuite:
        """Register a sync or async invariant check."""
        self._invariants.append((name, fn))
        return self

    def invariant(
        self,
        fn_or_name: Callable[[], Any] | str | None = None,
        *,
        name: str | None = None,
    ) -> Any:
        """Decorator registering a sync or async invariant check."""
        if callable(fn_or_name):
            self.add_invariant(name or fn_or_name.__name__, fn_or_name)
            return fn_or_name
        explicit_name = fn_or_name if isinstance(fn_or_name, str) else name

        def decorator(fn: Callable[[], Any]) -> Callable[[], Any]:
            self.add_invariant(explicit_name or fn.__name__, fn)
            return fn

        return decorator

    async def run(
        self,
        *,
        runs: int = 32,
        depth: int = 16,
        seed: int = 0x5EED,
        max_shrink_steps: int = 64,
    ) -> InvariantReportDto:
        """Execute the async stateful invariant fuzzing campaign and return its report."""
        specs = [
            InvariantActionSpec(name=a_name, weight=weight)
            for a_name, weight, _ in self._actions
        ]
        inv_names = [i_name for i_name, _ in self._invariants]
        cfg = InvariantConfigRecord(
            runs=int(runs),
            depth=int(depth),
            seed=int(seed),
            max_shrink_steps=int(max_shrink_steps),
        )
        session = self._chain.raw.begin_invariants(specs, inv_names, cfg)
        while True:
            step = await session.next_step()
            if step.is_RUN_ACTION():
                _, _, fn = self._actions[step.action_index]
                try:
                    res = _invoke_action_fn(fn, step.step_seed, step.step_index)
                    if inspect.isawaitable(res):
                        res = await res
                except Exception as exc:
                    await session.submit_action(False, str(exc))
                else:
                    detail = "" if res is None else str(res)
                    await session.submit_action(True, detail)
            elif step.is_CHECK_INVARIANT():
                inv_name, fn = self._invariants[step.invariant_index]
                try:
                    res = fn()
                    if inspect.isawaitable(res):
                        res = await res
                except Exception as exc:
                    msg = str(exc) or type(exc).__name__
                    await session.submit_invariant(msg)
                else:
                    if res is False:
                        await session.submit_invariant(f"invariant `{inv_name}` returned False")
                    else:
                        await session.submit_invariant(None)
            elif step.is_FINISHED():
                return step.report
            else:  # pragma: no cover
                raise RuntimeError(f"unexpected InvariantStep variant: {step!r}")

    async def assert_holds(
        self,
        *,
        runs: int = 32,
        depth: int = 16,
        seed: int = 0x5EED,
        max_shrink_steps: int = 64,
    ) -> InvariantReportDto:
        """Run the async invariant campaign and raise `AssertionError` if any invariant fails."""
        return assert_invariants_hold(
            await self.run(runs=runs, depth=depth, seed=seed, max_shrink_steps=max_shrink_steps)
        )


def assert_privacy_clean(
    target: Artifact | Contract | ContractHandle | StaticAuditReportRecord,
) -> StaticAuditReportRecord:
    """Assert that a static privacy audit report, artifact, or contract has no failing findings."""
    if isinstance(target, StaticAuditReportRecord):
        report = target
    elif isinstance(target, (Artifact, Contract, ContractHandle)):
        report = target.static_audit()
    else:
        raise TypeError(
            "expected StaticAuditReportRecord, Artifact, Contract, or ContractHandle; "
            f"got {type(target).__name__}"
        )
    if not report.clean:
        raise AssertionError(
            f"privacy audit failed for `{report.contract_name}`:\n{report.pretty}"
        )
    return report


def assert_invariants_hold(report: InvariantReportDto) -> InvariantReportDto:
    """Assert that an invariant fuzzing campaign report passed."""
    if not isinstance(report, InvariantReportDto):
        raise TypeError(f"expected InvariantReportDto; got {type(report).__name__}")
    if not report.passed:
        raise AssertionError(report.pretty or "invariant campaign failed")
    return report


async def iter_stream(stream: Any) -> AsyncIterator[Any]:
    """Adapt any UniFFI subscription stream (`next()` -> `Optional[T]`) into an `async for` iterator."""
    while True:
        item = await stream.next()
        if item is None:
            break
        yield item


def simulator(project_root: str | None = None, *, zkir_check: bool = False) -> Chain:
    """Open a fresh in-process simulator (synchronous)."""
    raw = _native.simulator_at(project_root) if project_root else _native.simulator()
    chain = Chain(raw)
    if zkir_check:
        chain.set_zkir_check(True)
    return chain


def connect(
    network: str | None = None,
    wallet: str | None = None,
    *,
    project_root: str | None = None,
) -> Chain:
    """Connect synchronously to a configured network."""
    raw = (
        _native.connect_at_sync(project_root, network, wallet)
        if project_root
        else _native.connect_sync(network, wallet)
    )
    return Chain(raw)


def chain_from_env() -> Chain:
    """Open the chain selected by `MOONPROOF_CHAIN` (simulator by default)."""
    return Chain(_native.chain_from_env_sync())


def async_simulator(project_root: str | None = None, *, zkir_check: bool = False) -> AsyncChain:
    """Open a fresh in-process simulator with an `asyncio` API."""
    raw = _native.simulator_at(project_root) if project_root else _native.simulator()
    chain = AsyncChain(raw)
    if zkir_check:
        chain.set_zkir_check(True)
    return chain


async def async_connect(
    network: str | None = None,
    wallet: str | None = None,
    *,
    project_root: str | None = None,
) -> AsyncChain:
    """Connect asynchronously to a configured network."""
    raw = (
        await _native.connect_at(project_root, network, wallet)
        if project_root
        else await _native.connect(network, wallet)
    )
    return AsyncChain(raw)


async def async_chain_from_env() -> AsyncChain:
    """Open the chain selected by `MOONPROOF_CHAIN` with an `asyncio` API."""
    return AsyncChain(await _native.chain_from_env())


def load(path: str) -> Artifact:
    """Load a compiled contract artifact from disk (`.compact`, `managed/<name>/`, or `runtime-ir.cbor`)."""
    return _native.load_artifact(path)


class WitnessMap(Witnesses):
    """Declarative dict/callable-backed `Witnesses` implementation with automatic Python coercion."""

    def __init__(self, handlers: dict[str, Any] | None = None) -> None:
        self._handlers: dict[str, Any] = dict(handlers or {})

    def on(self, name: str, fn: Any) -> WitnessMap:
        """Register a witness handler (callable taking `()` or `(args,)` or `(args, private_state)`)."""
        self._handlers[name] = fn
        return self

    def invoke(
        self,
        witness_name: str,
        args: RuntimeValue,
        private_state: RuntimeValue,
    ) -> _native.WitnessInvocation:
        if witness_name not in self._handlers:
            raise _native.ContractRuntimeError.Runtime(details=f"unexpected witness `{witness_name}`")
        fn = self._handlers[witness_name]
        if callable(fn):
            import inspect

            sig = inspect.signature(fn)
            arity = len(sig.parameters)
            if arity == 0:
                res = fn()
            elif arity == 1:
                res = fn(from_runtime_value(args))
            else:
                res = fn(from_runtime_value(args), from_runtime_value(private_state))
        else:
            res = fn
        if isinstance(res, _native.WitnessInvocation):
            return res
        if isinstance(res, _native.CompactMerklePathProof):
            return _native.WitnessInvocation(observed=res.runtime_value, next_private_state=private_state)
        return _native.WitnessInvocation(observed=to_runtime_value(res), next_private_state=private_state)


def witnesses(handlers: dict[str, Any]) -> WitnessMap:
    """Build a declarative `WitnessMap` from a `{witness_name: callable_or_value}` mapping."""
    return WitnessMap(handlers)


def compact_merkle_path(depth: int, leaves: list[bytes], leaf_index: int) -> _native.CompactMerklePathProof:
    """Build an off-chain Compact `MerkleTreePath<depth, Bytes<32>>` proof."""
    return _native.compact_merkle_tree_path_bytes32(depth, leaves, leaf_index)


def connect_endpoint(
    indexer_uri: str,
    node_ws_url: str,
    *,
    network_id: str = "undeployed",
    proof_server_url: str | None = None,
    wallet_mnemonic: str | None = None,
    wallet_seed_hex: str | None = None,
) -> Chain:
    """Connect synchronously to a live Midnight network without `moonproof.toml`."""
    cfg = _native.NetworkEndpointConfig(
        indexer_uri=indexer_uri,
        node_ws_url=node_ws_url,
        network_id=network_id,
        proof_server_url=proof_server_url,
        wallet_mnemonic=wallet_mnemonic,
        wallet_seed_hex=wallet_seed_hex,
    )
    return Chain(_native.connect_endpoint_sync(cfg))


async def async_connect_endpoint(
    indexer_uri: str,
    node_ws_url: str,
    *,
    network_id: str = "undeployed",
    proof_server_url: str | None = None,
    wallet_mnemonic: str | None = None,
    wallet_seed_hex: str | None = None,
) -> AsyncChain:
    """Connect asynchronously to a live Midnight network without `moonproof.toml`."""
    cfg = _native.NetworkEndpointConfig(
        indexer_uri=indexer_uri,
        node_ws_url=node_ws_url,
        network_id=network_id,
        proof_server_url=proof_server_url,
        wallet_mnemonic=wallet_mnemonic,
        wallet_seed_hex=wallet_seed_hex,
    )
    return AsyncChain(await _native.connect_endpoint(cfg))


class CompactCrypto:
    """Compact off-chain cryptography and encoding helpers matching Compact builtins."""

    @staticmethod
    def pad32(label: str) -> bytes:
        return bytes(_native.compact_pad32(label))

    @staticmethod
    def field_bytes32(value: int) -> bytes:
        return bytes(_native.compact_field_bytes32(value))

    @staticmethod
    def persistent_hash(chunks: list[bytes]) -> bytes:
        return bytes(_native.compact_persistent_hash([bytes(c) for c in chunks]))

    @staticmethod
    def degrade_to_transient(bytes32: bytes) -> bytes:
        return bytes(_native.compact_degrade_to_transient(bytes(bytes32)))

    @staticmethod
    def transient_hash(fields: list[bytes]) -> bytes:
        return bytes(_native.compact_transient_hash([bytes(f) for f in fields]))

    @staticmethod
    def leaf_hash(leaf: bytes) -> bytes:
        return bytes(_native.compact_leaf_hash_bytes32(bytes(leaf)))

    @staticmethod
    def merkle_path(depth: int, leaves: list[bytes], leaf_index: int) -> _native.CompactMerklePathProof:
        return _native.compact_merkle_tree_path_bytes32(depth, [bytes(l) for l in leaves], leaf_index)

    @staticmethod
    def owner_either_coin_pk(coin_public_key: bytes) -> RuntimeValue:
        return _native.compact_owner_either_coin_pk(bytes(coin_public_key))

    @staticmethod
    def owner_either_contract(contract_address: bytes) -> RuntimeValue:
        return _native.compact_owner_either_contract(bytes(contract_address))


def inspect_proven_tx(tx: str | bytes) -> _native.TxInspection:
    """Decode and structurally inspect a hex- or byte-encoded `ProvenTx`."""
    if isinstance(tx, (bytes, bytearray, memoryview)):
        return _native.inspect_proven_tx_bytes(bytes(tx))
    return _native.inspect_proven_tx_hex(tx)


@dataclass
class CircuitContext:
    contract_address_bytes: bytes
    contract_state_bytes: bytes
    private_state: Any
    coin_public_key_bytes: bytes
    current_time_secs: int
    ledger_parameters_bytes: Optional[bytes] = None


@dataclass
class CircuitResults:
    result: Any
    context: CircuitContext
    input_bytes: bytes
    output_bytes: bytes


@dataclass
class ConstructorContext:
    initial_private_state: Any
    coin_public_key_bytes: bytes
    signing_key_bytes: Optional[bytes] = None


@dataclass
class ConstructorResult:
    initial_contract_state_bytes: bytes
    initial_private_state: Any


async def run_initialize(
    executable: Any,
    ctx: ConstructorContext,
    args: RuntimeValue,
) -> ConstructorResult:
    record = _native.ConstructorContextRecord(
        initial_private_state=to_runtime_value(ctx.initial_private_state),
        coin_public_key_bytes=ctx.coin_public_key_bytes,
        signing_key_bytes=ctx.signing_key_bytes,
    )
    res = await executable.initialize(record, args)
    return ConstructorResult(
        initial_contract_state_bytes=res.initial_contract_state_bytes,
        initial_private_state=from_runtime_value(res.initial_private_state),
    )


async def run_circuit(
    executable: Any,
    circuit_name: str,
    ctx: CircuitContext,
    args: RuntimeValue,
) -> CircuitResults:
    record = _native.CircuitCallContextRecord(
        contract_address_bytes=ctx.contract_address_bytes,
        private_state=to_runtime_value(ctx.private_state),
        coin_public_key_bytes=ctx.coin_public_key_bytes,
        current_time_secs=int(ctx.current_time_secs),
        ledger_parameters_bytes=ctx.ledger_parameters_bytes,
    )
    res = await executable.execute_circuit(circuit_name, record, ctx.contract_state_bytes, args)
    next_ctx = CircuitContext(
        contract_address_bytes=ctx.contract_address_bytes,
        contract_state_bytes=res.next_contract_state_bytes,
        private_state=from_runtime_value(res.next_private_state),
        coin_public_key_bytes=ctx.coin_public_key_bytes,
        current_time_secs=ctx.current_time_secs,
        ledger_parameters_bytes=ctx.ledger_parameters_bytes,
    )
    return CircuitResults(
        result=res.result,
        context=next_ctx,
        input_bytes=res.input_bytes,
        output_bytes=res.output_bytes,
    )


class ContractHandle:
    """Shared base class for codegen-emitted typed contract handles."""

    def __init__(self, contract: Contract) -> None:
        self._contract: Contract = contract

    @property
    def contract(self) -> Contract:
        return self._contract

    @property
    def address(self) -> str:
        return self._contract.address

    @property
    def name(self) -> str:
        return self._contract.name

    @property
    def holder(self) -> HolderRef:
        return self._contract.holder

    @property
    def account(self) -> Account:
        return self._contract.account

    def state(self) -> dict[str, Any]:
        return self._contract.state()

    def private_state(self) -> Any:
        return self._contract.private_state()

    def public_state(self) -> bytes:
        return self._contract.public_state()

    def set_witness(self, name: str, value: Any) -> ContractHandle:
        self._contract.set_witness(name, value)
        return self

    def set_witness_with_state(self, name: str, value: Any, next_state: Any) -> ContractHandle:
        self._contract.set_witness_with_state(name, value, next_state)
        return self

    def set_witness_sequence(self, name: str, values: Iterable[Any]) -> ContractHandle:
        self._contract.set_witness_sequence(name, values)
        return self

    def remove_witness(self, name: str) -> ContractHandle:
        self._contract.remove_witness(name)
        return self

    def clear_witnesses(self) -> ContractHandle:
        self._contract.clear_witnesses()
        return self

    def witness_calls(self) -> list[WitnessCallRecord]:
        return self._contract.witness_calls()

    def clear_witness_log(self) -> None:
        self._contract.clear_witness_log()

    def snapshot_witnesses(self) -> int:
        return self._contract.snapshot_witnesses()

    def revert_witnesses(self, snapshot_id: int) -> None:
        self._contract.revert_witnesses(snapshot_id)

    @contextmanager
    def witness(
        self,
        overrides: Mapping[str, Any] | None = None,
        /,
        **kwargs: Any,
    ) -> Iterator[ContractHandle]:
        with self._contract.witness(overrides, **kwargs):
            yield self

    def tx_with_diff(self, circuit: str, *args: Any) -> CallWithDiffResult:
        return self._contract.tx_with_diff(circuit, *args)

    def call_with_diff(self, circuit: str, *args: Any) -> CallWithDiffResult:
        return self._contract.call_with_diff(circuit, *args)

    def static_audit(self) -> StaticAuditReportRecord:
        return self._contract.static_audit()

    def audit(self) -> StaticAuditReportRecord:
        return self._contract.audit()

    def assert_privacy_clean(self) -> StaticAuditReportRecord:
        return self._contract.assert_privacy_clean()
