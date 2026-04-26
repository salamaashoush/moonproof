# .NET bindings for Moonproof

> **Status — BLOCKED upstream.**
> [`uniffi-bindgen-cs`](https://github.com/NordSecurity/uniffi-bindgen-cs)
> caps at UniFFI 0.29.4 while our crate compiles against UniFFI 0.31.
> The bindgen *generates* the .cs file successfully but the runtime
> version check fails on first call:
>
> ```
> uniffi.moonproof: uniffi bindings expected version `29`, library returned `30`
> ```
>
> The .NET binding will auto-unblock on the next NordSecurity release
> that catches up to UniFFI 0.31. Until then, the binding-generation
> step is exercised in CI but assertions are skipped.

Generated artifacts for the .NET host language. Source of truth lives
in [`crates/ffi-uniffi`](../../crates/ffi-uniffi); this directory only
holds generated output and host-language-only scaffolding.

Produced from [RFC 0001 — Multi-language FFI
bridges](../../docs/rfcs/0001-multi-language-ffi-bridges.md). The same
proc-macro-declared FFI surface drives every other binding (Python,
Kotlin, Swift, Go, …).

## Layout

```
bindings/dotnet/
├── libmoonproof_ffi.so       (cdylib copied next to the module)
└── moonproof_ffi.cs          (generated bindings — `using uniffi.moonproof`)
```

## Surface

The full FFI surface is enumerated in
[`crates/ffi-uniffi/README.md`](../../crates/ffi-uniffi/README.md).
.NET-specific notes (deferred until the bindgen unblocks):

- Async functions are `async Task<T>` — call from any `async`
  context.
- Errors map to typed exceptions (`uniffi.moonproof.<TypeName>Exception`).
- Callback interfaces become C# `interface`s; implementations must be
  thread-safe (UniFFI invokes them from worker threads).
- Decimal-string `u128` / `i128` / `i256` round-trip through .NET
  `BigInteger`.

## Regenerating

```sh
./scripts/generate-bindings.sh
```

## Tests

```sh
./tests/bindings/dotnet/run.sh
```

Currently exits 0 with a `BLOCKED upstream` note — see top of file.

## Distribution

NuGet packaging is on the per-binding distribution checklist in
[RFC 0001 §"Distribution"](../../docs/rfcs/0001-multi-language-ffi-bridges.md#distribution),
gated on the bindgen unblock above.

## License

MIT
