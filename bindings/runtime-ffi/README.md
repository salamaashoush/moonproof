# bindings/runtime-ffi/

Committed UniFFI bindings for [`moonproof-runtime`](../../crates/runtime)
across host languages. Each subdirectory is a self-contained package
consumable from a scaffolded user dapp via the language's package
manager.

| Language | Layout | Status |
|---|---|---|
| Python  | `python/` (pip-installable, `pyproject.toml`) | OK |
| Kotlin  | `kotlin/` (Gradle composite-build) | OK |
| Swift   | `swift/` (`Package.swift`) | OK |
| Go      | `go/` (`go.mod` + cgo) | OK |
| Ruby    | `ruby/` | upstream-blocked |
| C#      | `csharp/` | upstream-blocked |

## Why are the artifacts checked in?

Unlike `bindings/<lang>/` (the older sdk-ffi directories — output
gitignored, regenerated on every build), runtime-ffi is consumed by
scaffolded user dapps. The dapp's package manager pulls the binding
from `git+ssh://git@github.com/salamaashoush/moonproof.git#subdirectory=bindings/runtime-ffi/<lang>`,
so the generated module + linux-x86_64 cdylib must be in the git
tree.

## Regenerating

```sh
bash scripts/generate-runtime-ffi-bindings.sh
```

Rebuilds the cdylib + reruns each bindgen + restages files under
the per-language layout.

## Platforms

`linux-x86_64` only at the moment. Other targets will need the
script to grow a cross-build matrix and the per-language packages
to ship multiple cdylibs (one per platform-tuple).

## Upstream-blocked languages

Ruby and C# bindgens have known UniFFI compatibility gaps that
prevent the generation step from producing usable output. See the
respective READMEs (`ruby/README.md`, `csharp/README.md`) for the
upstream tracking issues.
