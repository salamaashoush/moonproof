//! Emit a fixture contract's generated facade to a directory.
//!
//! Used by the cross-binding contract harnesses (`tests/contract/<lang>/`)
//! to exercise the codegen-emitted facade through the shared scenario
//! suite instead of hand-written FFI calls:
//!
//! ```sh
//! cargo run -p moonproof-codegen --example emit -- counter python target/generated-facades/python
//! ```

use std::path::PathBuf;

use moonproof_codegen::{emit, Lang};
use moonproof_codegen_core::load_typed_contract_ir;

fn main() {
    let mut args = std::env::args().skip(1);
    let (Some(fixture), Some(lang), Some(out_dir)) = (args.next(), args.next(), args.next())
    else {
        eprintln!("usage: emit <fixture> <lang> <out-dir>");
        std::process::exit(2);
    };

    let lang = match lang.as_str() {
        "rust" => Lang::Rust,
        "ts" => Lang::Ts,
        "python" => Lang::Python,
        "kotlin" => Lang::Kotlin,
        "swift" => Lang::Swift,
        "go" => Lang::Go,
        "csharp" => Lang::Csharp,
        "ruby" => Lang::Ruby,
        other => {
            eprintln!("unknown lang `{other}`");
            std::process::exit(2);
        }
    };

    let mut fixture_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    fixture_dir.pop();
    fixture_dir.push("test-fixtures/contracts");
    fixture_dir.push(&fixture);

    let typed = load_typed_contract_ir(&fixture, &fixture_dir)
        .unwrap_or_else(|e| panic!("load {fixture}: {e}"));
    let out = emit(&typed, lang).unwrap_or_else(|e| panic!("emit {fixture}: {e}"));

    let out_dir = PathBuf::from(out_dir);
    std::fs::create_dir_all(&out_dir).expect("create out dir");
    let source_path = out_dir.join(&out.source_filename);
    std::fs::write(&source_path, &out.source).expect("write source");
    std::fs::write(out_dir.join(&out.runtime_ir_filename), &out.runtime_ir_cbor)
        .expect("write cbor");
    println!("{}", source_path.display());
}
