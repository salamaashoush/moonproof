//! `moonproof init <name>` — scaffold a new project directory.
//!
//! v1 ships working templates for `--language rust` and
//! `--language typescript`; the remaining languages refuse with a
//! clear pointer to the upstream FFI work that will land them.

use std::fs;
use std::path::Path;

use anyhow::{Context, Result};

use crate::cli::{InitArgs, Language};

pub fn run(args: InitArgs) -> Result<()> {
    let dir = std::path::PathBuf::from(&args.name);
    if dir.exists() {
        anyhow::bail!(
            "{} already exists; pick a different name or remove the directory first",
            dir.display()
        );
    }
    match args.language {
        Language::Rust => scaffold_rust(&dir, &args.name)?,
        Language::Typescript => scaffold_typescript(&dir, &args.name)?,
        Language::Python | Language::Go | Language::Kotlin | Language::Swift | Language::Csharp => {
            anyhow::bail!(
                "language template `{:?}` is not yet shipping; use --language rust or \
                 --language typescript today, or track readiness via `moonproof doctor \
                 --deep languages`",
                args.language
            )
        }
    }
    println!("scaffolded {} at {}", args.name, dir.display());
    println!("next steps:");
    println!("  cd {}", args.name);
    println!("  moonproof dev start");
    println!("  moonproof wallet new dev");
    Ok(())
}

fn scaffold_rust(dir: &Path, name: &str) -> Result<()> {
    fs::create_dir_all(dir.join("contracts"))?;
    fs::create_dir_all(dir.join("src"))?;
    fs::create_dir_all(dir.join(".moonproof"))?;
    fs::write(dir.join(".moonproof/.keep"), "")?;
    write_moonproof_toml(dir, name, "rust")?;
    write_gitignore(dir, false)?;
    fs::write(
        dir.join("Cargo.toml"),
        format!(
            "[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n\
             [dependencies]\n# moonproof-app-sdk = \"0.1\"   # added by RFC 0003\n",
        ),
    )?;
    fs::write(
        dir.join("src/main.rs"),
        "fn main() {\n    println!(\"hello from moonproof\");\n}\n",
    )?;
    fs::write(
        dir.join("contracts/counter.compact"),
        sample_counter_compact(),
    )?;
    fs::write(dir.join("README.md"), readme(name, "Rust"))?;
    Ok(())
}

fn scaffold_typescript(dir: &Path, name: &str) -> Result<()> {
    fs::create_dir_all(dir.join("contracts"))?;
    fs::create_dir_all(dir.join("src"))?;
    fs::create_dir_all(dir.join(".moonproof"))?;
    fs::write(dir.join(".moonproof/.keep"), "")?;
    write_moonproof_toml(dir, name, "typescript")?;
    write_gitignore(dir, true)?;
    fs::write(
        dir.join("package.json"),
        format!(
            "{{\n  \"name\": \"{name}\",\n  \"version\": \"0.1.0\",\n  \"private\": true,\n  \
             \"dependencies\": {{}}\n}}\n",
        ),
    )?;
    fs::write(
        dir.join("tsconfig.json"),
        "{\n  \"compilerOptions\": {\n    \"target\": \"es2022\",\n    \"module\": \"node16\",\n    \
         \"strict\": true\n  }\n}\n"
            .to_owned(),
    )?;
    fs::write(
        dir.join("src/index.ts"),
        "console.log('hello from moonproof');\n",
    )?;
    fs::write(
        dir.join("contracts/counter.compact"),
        sample_counter_compact(),
    )?;
    fs::write(dir.join("README.md"), readme(name, "TypeScript"))?;
    Ok(())
}

fn write_moonproof_toml(dir: &Path, name: &str, language: &str) -> Result<()> {
    let body = format!(
        "[project]\n\
         name = \"{name}\"\n\
         language = \"{language}\"\n\
         \n\
         [networks.localdev]\n\
         node_ws = \"ws://127.0.0.1:9944\"\n\
         indexer_http = \"http://127.0.0.1:8088/api/v4/graphql\"\n\
         chain_kind = \"localdev\"\n\
         \n\
         [wallet]\n\
         default_keystore = \"dev\"\n\
         \n\
         [dev.accounts.alice]\n\
         mnemonic = \"abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon art\"\n\
         \n\
         [dev.accounts.bob]\n\
         mnemonic = \"zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo vote\"\n\
         \n\
         [contracts.counter]\n\
         source = \"contracts/counter.compact\"\n",
    );
    fs::write(dir.join("moonproof.toml"), body)
        .with_context(|| format!("writing moonproof.toml under {}", dir.display()))?;
    Ok(())
}

fn write_gitignore(dir: &Path, with_node: bool) -> Result<()> {
    let mut body = String::from(
        ".moonproof/\n\
         *.key\n\
         *.password\n\
         *mnemonic*\n\
         keystores/\n\
         target/\n",
    );
    if with_node {
        body.push_str("node_modules/\n");
    }
    fs::write(dir.join(".gitignore"), body)?;
    Ok(())
}

fn sample_counter_compact() -> &'static str {
    "// Minimal counter contract — replace with the real source.\n\
     export const init = (): { count: Uint<64> } => ({ count: 0 });\n\
     \n\
     export circuit increment(state: { count: Uint<64> }): { count: Uint<64> } {\n\
         return { count: state.count + 1 };\n\
     }\n"
}

fn readme(name: &str, language: &str) -> String {
    format!(
        "# {name}\n\n\
         {language} project scaffolded by `moonproof init`.\n\n\
         ## Quickstart\n\n\
         ```bash\n\
         moonproof dev start\n\
         moonproof wallet new dev\n\
         moonproof faucet --keystore dev\n\
         ```\n",
    )
}
