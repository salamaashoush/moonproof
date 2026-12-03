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

from collections.abc import AsyncIterator, Iterator
from contextlib import asynccontextmanager, contextmanager
from dataclasses import asdict, dataclass, fields, is_dataclass
from typing import Any, Optional, Union

from . import _native
from ._native import (
    Account,
    Artifact,
    BalanceChange,
    CallEffects,
    ContractEvent,
    DeployOptions,
    HolderRef,
    LandedTx,
    Receipt,
    RuntimeValue,
    RuntimeValueEntry,
    TestkitError,
    Witnesses,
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


def _holder_of(chain: _native.Chain, target: HolderRef | Account | Contract | AsyncContract | str) -> HolderRef:
    if isinstance(target, HolderRef):
        return target
    if isinstance(target, (Contract, AsyncContract)):
        return target.holder
    if isinstance(target, Account):
        return HolderRef.USER(address=target.user_address_hex)
    if isinstance(target, str):
        return chain.holder_for_account(target)
    raise TypeError(f"expected HolderRef, Account, Contract, or account name; got {type(target).__name__}")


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
            return self._raw.call_in_batch_sync(batch_id, circuit, rv_args)
        return self._raw.tx_sync(circuit, rv_args)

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
        holder: HolderRef | Account | Contract | str,
        amount: int,
        token: str | None = None,
    ) -> None:
        self._raw.fund_sync(_holder_of(self._raw, holder), str(amount), token)

    def balance(
        self,
        holder: HolderRef | Account | Contract | str,
        token: str | None = None,
    ) -> int:
        return int(self._raw.balance_sync(_holder_of(self._raw, holder), token))

    def now(self) -> int:
        return int(self._raw.now_sync())

    def advance(self, seconds: int) -> None:
        self._raw.advance_sync(seconds)

    def snapshot(self) -> int:
        return int(self._raw.snapshot_sync())

    def revert(self, snapshot_id: int) -> None:
        self._raw.revert_sync(snapshot_id)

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
            return await self._raw.call_in_batch(batch_id, circuit, rv_args)
        return await self._raw.tx(circuit, rv_args)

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
        holder: HolderRef | Account | AsyncContract | str,
        amount: int,
        token: str | None = None,
    ) -> None:
        await self._raw.fund(_holder_of(self._raw, holder), str(amount), token)

    async def balance(
        self,
        holder: HolderRef | Account | AsyncContract | str,
        token: str | None = None,
    ) -> int:
        return int(await self._raw.balance(_holder_of(self._raw, holder), token))

    async def now(self) -> int:
        return int(await self._raw.now())

    async def advance(self, seconds: int) -> None:
        await self._raw.advance(seconds)

    async def snapshot(self) -> int:
        return int(await self._raw.snapshot())

    async def revert(self, snapshot_id: int) -> None:
        await self._raw.revert(snapshot_id)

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


async def iter_stream(stream: Any) -> AsyncIterator[Any]:
    """Adapt any UniFFI subscription stream (`next()` -> `Optional[T]`) into an `async for` iterator."""
    while True:
        item = await stream.next()
        if item is None:
            break
        yield item


def simulator(project_root: str | None = None) -> Chain:
    """Open a fresh in-process simulator (synchronous)."""
    raw = _native.simulator_at(project_root) if project_root else _native.simulator()
    return Chain(raw)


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


def async_simulator(project_root: str | None = None) -> AsyncChain:
    """Open a fresh in-process simulator with an `asyncio` API."""
    raw = _native.simulator_at(project_root) if project_root else _native.simulator()
    return AsyncChain(raw)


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

    def state(self) -> dict[str, Any]:
        return self._contract.state()

    def private_state(self) -> Any:
        return self._contract.private_state()

    def public_state(self) -> bytes:
        return self._contract.public_state()
