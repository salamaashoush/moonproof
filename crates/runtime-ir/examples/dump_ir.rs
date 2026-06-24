//! Decode a `runtime-ir.cbor` to pretty JSON on stdout.
//!
//!     cargo run -p moonproof-runtime-ir --example dump_ir -- <path/to/runtime-ir.cbor>

fn main() {
    let path = std::env::args()
        .nth(1)
        .expect("usage: dump_ir <runtime-ir.cbor>");
    let ir = moonproof_runtime_ir::from_path(&path).expect("decode cbor");
    println!("{}", serde_json::to_string_pretty(&ir).expect("to json"));
}
