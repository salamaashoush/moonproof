# moonproof (Python)

UniFFI bindings of [`moonproof-ffi`](../../../crates/ffi) for Python.

```python
from moonproof import ContractStateHandle, IrExecutable, RuntimeValue
```

## Install

```sh
pip install moonproof==X.Y.Z
```

Wheels are published for linux x86_64 and aarch64 (manylinux_2_28),
macOS x86_64 and arm64 (11.0+) and windows x86_64, each with the
platform's `libmoonproof_ffi` inside the `moonproof` package. The
generated loader opens it from the package directory, so no
`LD_LIBRARY_PATH` is needed. Any Python 3.10 or newer works: the
binding uses `ctypes`, not the CPython ABI.

## Local package

```sh
scripts/generate-ffi-packages.sh
pip install bindings/ffi/python
```

The generated files (`moonproof/_native.py`, `moonproof/__init__.py`
and the cdylib) are gitignored.
