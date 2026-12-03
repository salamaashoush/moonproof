//! Decode a `contract.mpir` to pretty JSON on stdout.
//!
//!     cargo run -p moonproof-runtime-ir --example dump_ir -- <path/to/contract.mpir>

fn main() {
    let path = std::env::args()
        .nth(1)
        .expect("usage: dump_ir <contract.mpir>");
    let ir = moonproof_runtime_ir::from_path(&path).expect("decode cbor");
    println!("{}", serde_json::to_string_pretty(&ir).expect("to json"));
}
