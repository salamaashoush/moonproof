fn main() {
    // ld64 defaults a dylib's install name to the absolute path it was
    // linked at, and every consumer that links against it (cgo, SwiftPM)
    // records that path, so the library is only found on the machine that
    // built it. @rpath defers the lookup to the consumer's rpath.
    if std::env::var("CARGO_CFG_TARGET_VENDOR").as_deref() == Ok("apple") {
        println!("cargo:rustc-cdylib-link-arg=-Wl,-install_name,@rpath/libmoonproof_ffi.dylib");
    }
}
