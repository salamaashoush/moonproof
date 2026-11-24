//! Emit-and-compile gate for the TypeScript codegen output.
//!
//! For each fixture: emit the TS source, drop it in a scratch project
//! that depends on `@moonproof/runtime` via `file:` link, and run
//! `tsc --noEmit` with strict flags. Catches any drift between the
//! generated TS shape and the napi-rs-emitted `index.d.ts` (the
//! type-source surface generated code consumes).
//!
//! Gated `#[ignore]` because it needs:
//! - `bun` on PATH
//! - `tsc` (resolved via bunx)
//! - the napi build artifacts at `packages/runtime/index.d.ts`
//!
//! Run via `cargo test -p moonproof-codegen --test ts_emit_compiles -- --ignored`.

use std::path::PathBuf;
use std::process::Command;

use moonproof_codegen::{Lang, emit};
use moonproof_codegen_core::load_typed_contract_ir;

fn workspace_root() -> PathBuf {
    let mut p = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    p.pop();
    p.pop();
    p
}

fn fixture_dir(name: &str) -> PathBuf {
    let mut p = workspace_root();
    p.push("crates/test-fixtures/contracts");
    p.push(name);
    p
}

fn require_runtime_build() -> bool {
    let mut p = workspace_root();
    p.push("packages/runtime/index.d.ts");
    let exists = p.exists();
    if !exists {
        eprintln!(
            "skipping ts_emit_compiles: packages/runtime/index.d.ts missing — \
             run `cd packages/runtime && bun run build` first."
        );
    }
    exists
}

#[test]
#[ignore = "needs napi build of @moonproof/runtime + bun on PATH"]
fn every_fixture_emits_typescript_that_compiles() {
    if !require_runtime_build() {
        return;
    }

    let scratch = tempfile::tempdir().expect("tempdir");
    let scratch_dir = scratch.path();
    let runtime_path = workspace_root().join("packages/runtime");

    // Scratch package.json — links @moonproof/runtime to the freshly
    // built artifacts in packages/runtime/.
    let pkg_json = format!(
        r#"{{
  "name": "ts-emit-check",
  "version": "0.0.0",
  "private": true,
  "type": "module",
  "dependencies": {{
    "@moonproof/runtime": "file:{rt}"
  }},
  "devDependencies": {{
    "typescript": "^5.9.3",
    "@types/node": "^20"
  }}
}}
"#,
        rt = runtime_path.display()
    );
    std::fs::write(scratch_dir.join("package.json"), pkg_json).unwrap();

    let tsconfig = r#"{
  "compilerOptions": {
    "target": "es2022",
    "module": "esnext",
    "moduleResolution": "bundler",
    "strict": true,
    "noEmit": true,
    "skipLibCheck": false,
    "esModuleInterop": true,
    "lib": ["es2022"],
    "types": ["node"]
  },
  "include": ["./*.ts"]
}
"#;
    std::fs::write(scratch_dir.join("tsconfig.json"), tsconfig).unwrap();

    for name in ["counter", "mint", "vault", "registry", "curve_points"] {
        let typed = load_typed_contract_ir(name, &fixture_dir(name)).unwrap();
        let out = emit(&typed, Lang::Ts).unwrap();
        std::fs::write(scratch_dir.join(format!("{name}.ts")), &out.source).unwrap();
    }

    // bun install — pulls @moonproof/runtime via file:.
    let install = Command::new("bun")
        .arg("install")
        .current_dir(scratch_dir)
        .output()
        .expect("bun install");
    assert!(
        install.status.success(),
        "bun install failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&install.stdout),
        String::from_utf8_lossy(&install.stderr),
    );

    // bunx tsc — strict + noEmit type check across every fixture's
    // generated TS file.
    let tsc = Command::new("bunx")
        .args(["tsc", "--noEmit"])
        .current_dir(scratch_dir)
        .output()
        .expect("bunx tsc");
    assert!(
        tsc.status.success(),
        "tsc rejected the emitted TypeScript:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&tsc.stdout),
        String::from_utf8_lossy(&tsc.stderr),
    );
}
