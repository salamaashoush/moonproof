# moonproof-ffi (Python)

UniFFI bindings for [`moonproof-runtime`](../../../crates/runtime).
Mirrors `@moonproof/runtime` (the napi/wasm bridge) for Python hosts.

Consumed by codegen-emitted contract clients via:

```python
from moonproof import (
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
    "moonproof @ git+ssh://git@github.com/salamaashoush/moonproof.git#subdirectory=bindings/ffi/python",
]
```

`pip install -e .` (or any pip-driven install) clones the moonproof
repo, descends into this subdirectory, and installs the package
with the bundled `linux-x86_64` cdylib.

The `libmoonproof_ffi.so` sits next to `_native.py`; the
UniFFI-emitted loader resolves it via `__file__` so no
`LD_LIBRARY_PATH` is required at runtime.

## Regenerating

```sh
bash scripts/generate-ffi-packages.sh
```

Rebuilds the cdylib, runs `uniffi-bindgen`, and rewrites
`moonproof/_native.py` + the cdylib. Both are
checked in: scaffolds consume the package directly from the
remote, so the generated artifacts must be in the git tree.

## Platforms

`linux-x86_64` only at the moment. Other targets need
`scripts/generate-ffi-packages.sh` to grow a cross-build
matrix.
