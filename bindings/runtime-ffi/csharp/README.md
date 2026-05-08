# moonproof-runtime-ffi (C# / .NET) — UPSTREAM-BLOCKED

`uniffi-bindgen-cs` (NordSecurity) caps at UniFFI 0.29.4;
`crates/runtime-ffi` compiles against UniFFI 0.31. The bindgen
generates output but the runtime version check fails on the first
FFI call:

    uniffi.moonproof_runtime_ffi: uniffi bindings expected version `29`,
    library returned `30`

Same gap that already blocks `bindings/dotnet/` for sdk-ffi.

`scripts/generate-runtime-ffi-bindings.sh` skips C# with a visible
log line. Re-enable once NordSecurity ships UniFFI 0.31 support.

The codegen-emitted `managed/<name>/contract/<name>.cs` imports
`uniffi.moonproof_runtime_ffi`, so .NET dapps will fail at runtime
until this binding exists.
