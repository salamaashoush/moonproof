# moonproof-runtime-ffi (Python)

UniFFI bindings for [`moonproof-runtime`](../../../crates/runtime).
Mirrors `@moonproof/runtime` (the napi/wasm bridge) for Python hosts.

Consumed by codegen-emitted contract clients via:

```python
from moonproof_runtime_ffi import (
    ContractStateHandle, IrExecutable, LedgerSchemasHandle,
    MerkleTreeSnapshot, RuntimeValue, Witnesses,
    # ...
)
```

## Install

From a scaffolded user dapp's `pyproject.toml`:

```toml
[project]
dependencies = [
    "moonproof_runtime_ffi @ git+ssh://git@github.com/salamaashoush/moonproof.git#subdirectory=bindings/runtime-ffi/python",
]
```

`pip install -e .` (or any pip-driven install) clones the moonproof
repo, descends into this subdirectory, and installs the package
with the bundled `linux-x86_64` cdylib.

The `libmoonproof_runtime_ffi.so` sits next to `_native.py`; the
UniFFI-emitted loader resolves it via `__file__` so no
`LD_LIBRARY_PATH` is required at runtime.

## Regenerating

```sh
bash scripts/generate-runtime-ffi-bindings.sh
```

Rebuilds the cdylib, runs `uniffi-bindgen`, and rewrites
`moonproof_runtime_ffi/_native.py` + the cdylib. Both are
checked in: scaffolds consume the package directly from the
remote, so the generated artifacts must be in the git tree.

## Platforms

`linux-x86_64` only at the moment. Other targets need
`scripts/generate-runtime-ffi-bindings.sh` to grow a cross-build
matrix.
