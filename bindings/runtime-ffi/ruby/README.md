# moonproof-runtime-ffi (Ruby) — UPSTREAM-BLOCKED

UniFFI 0.31's Ruby bindgen rejects callback interfaces, and
`crates/runtime-ffi` exposes `Witnesses` as a callback. The bindgen
exits with an error before any `.rb` is written, so this directory
is intentionally empty.

Tracking: <https://github.com/mozilla/uniffi-rs/issues/3010>.

`scripts/generate-runtime-ffi-bindings.sh` skips Ruby with a
visible log line. Re-enable by adding a `gen_ruby` function once
upstream lands callback-interface support and updating the script.

The codegen-emitted `managed/<name>/contract/<name>.rb` does
`require "moonproof_runtime_ffi"`, so Ruby dapps will fail at
require-time until this binding exists.
