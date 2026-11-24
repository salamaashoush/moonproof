# moonproof (Ruby)

UniFFI bindings of [`moonproof-ffi`](../../../crates/ffi) for Ruby.

```ruby
require "moonproof"
executable = Moonproof::IrExecutable.from_cbor_slice(cbor, witnesses)
```

## Install

```ruby
gem "moonproof", "X.Y.Z"
```

RubyGems carries one gem per platform: `x86_64-linux-gnu`,
`aarch64-linux-gnu`, `x86_64-darwin`, `arm64-darwin` and
`x64-mingw-ucrt`, each with that platform's cdylib in
`lib/moonproof/`. The generated module's `ffi_lib` is patched to load
it from there by `FFI.map_library_name`, so no `LD_LIBRARY_PATH` is
needed. There is no source gem, so an unsupported platform fails at
`bundle install`.

Foreign-implemented traits need `#[uniffi::export(with_foreign)]` on
the Rust side; UniFFI's Ruby bindgen rejects `callback_interface`
metadata. `Witnesses`, the one such trait, uses `with_foreign`.

## Local package

```sh
scripts/generate-ffi-packages.sh
```

```ruby
gem "moonproof", path: "/path/to/moonproof/bindings/ffi/ruby"
```

`moonproof.gemspec` is tracked; `lib/` is generated. The release
workflow sets `MOONPROOF_GEM_PLATFORM` to build each platform gem.
