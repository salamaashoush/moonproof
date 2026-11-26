//! Running TypeScript and JavaScript on Bun or Node with the `moonproof`
//! module: the native addon the project depends on, or the one shipped
//! beside this binary. A script, the console and a test run all go
//! through here.
//!
//! The bare specifier `moonproof` resolves to the addon through a loader
//! written once per version: a Bun runtime plugin (`--preload`) or a Node
//! resolve hook (`--import`).

use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{anyhow, bail, Context as _, Result};

/// A JavaScript runtime to run on.
#[derive(Debug, Clone)]
pub enum Runtime {
    Bun(PathBuf),
    Node(PathBuf),
}

impl Runtime {
    /// The runtime named by `choice` (`bun` or `node`), else by
    /// `MOONPROOF_JS_RUNTIME`, else Bun when it is installed, else Node.
    ///
    /// # Errors
    ///
    /// When the runtime asked for, or either runtime, is not on `PATH`.
    pub fn find(choice: Option<&str>) -> Result<Self> {
        let choice = choice
            .map(str::to_owned)
            .or_else(|| std::env::var("MOONPROOF_JS_RUNTIME").ok().filter(|v| !v.is_empty()));
        match choice.as_deref() {
            Some("bun") => on_path("bun").map(Self::Bun).ok_or_else(|| anyhow!("`bun` is not on PATH")),
            Some("node") => on_path("node").map(Self::Node).ok_or_else(|| anyhow!("`node` is not on PATH")),
            Some(other) => bail!("unknown JavaScript runtime `{other}` (expected bun or node)"),
            None => on_path("bun")
                .map(Self::Bun)
                .or_else(|| on_path("node").map(Self::Node))
                .ok_or_else(|| anyhow!("running TypeScript needs Bun or Node on PATH: install Bun from https://bun.com")),
        }
    }

    /// A command running `file` with `args`, the `moonproof` module bound.
    ///
    /// # Errors
    ///
    /// When the module is not found or its loader cannot be written.
    pub fn script(&self, file: &Path, args: &[String]) -> Result<Command> {
        let loader = Loader::write(&module()?)?;
        let mut command = match self {
            Self::Bun(bun) => {
                let mut c = Command::new(bun);
                c.arg("--no-install").arg("--preload").arg(&loader.bun);
                c
            },
            Self::Node(node) => {
                let mut c = Command::new(node);
                c.arg("--import").arg(&loader.node);
                c
            },
        };
        command.arg(file).args(args);
        Ok(command)
    }

    /// A command opening the console: a REPL with the `moonproof` module's
    /// exports as globals and its history kept in `history`. The wallet,
    /// when one is configured, is unlocked before the prompt takes the
    /// terminal, so a password prompt never competes with it.
    ///
    /// # Errors
    ///
    /// As [`Self::script`].
    pub fn console(&self, history: &Path) -> Result<Command> {
        let loader = Loader::write(&module()?)?;
        let mut command = self.script(&loader.console, &[])?;
        command.env("MOONPROOF_CONSOLE_HISTORY", history);
        Ok(command)
    }
}

fn on_path(binary: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path).map(|dir| dir.join(binary)).find(|candidate| candidate.is_file())
}

/// The `moonproof` module's entry: `MOONPROOF_NODE_MODULE`, else the
/// project's installed package, else the one shipped beside this binary.
///
/// # Errors
///
/// When none is found.
pub fn module() -> Result<PathBuf> {
    if let Some(explicit) = std::env::var_os("MOONPROOF_NODE_MODULE").filter(|v| !v.is_empty()) {
        return Ok(PathBuf::from(explicit));
    }
    let installed = std::env::current_dir()
        .ok()
        .into_iter()
        .flat_map(|cwd| cwd.ancestors().map(Path::to_path_buf).collect::<Vec<_>>())
        .map(|dir| dir.join("node_modules/@moonproof/node-contracts/index.js"));
    let shipped = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().and_then(Path::parent).map(|prefix| prefix.join("lib/moonproof/node/index.js")));
    installed
        .chain(shipped)
        .find(|candidate| candidate.is_file())
        .ok_or_else(|| {
            anyhow!(
                "the moonproof module was not found: add @moonproof/node-contracts to the project, \
                 or set MOONPROOF_NODE_MODULE to its index.js"
            )
        })
}

/// The loaders binding `moonproof` to a module, one per runtime.
struct Loader {
    bun: PathBuf,
    node: PathBuf,
    console: PathBuf,
}

impl Loader {
    /// Write the loaders for `module` into this version's cache directory.
    fn write(module: &Path) -> Result<Self> {
        let module = std::fs::canonicalize(module).with_context(|| format!("reading {}", module.display()))?;
        let quoted = serde_json::to_string(&module.display().to_string())?;
        let dir = dirs::cache_dir()
            .ok_or_else(|| anyhow!("no cache directory for the JavaScript loaders"))?
            .join("moonproof")
            .join("js")
            .join(env!("CARGO_PKG_VERSION"))
            .join(digest(&quoted));
        std::fs::create_dir_all(&dir).with_context(|| format!("creating {}", dir.display()))?;
        let bun = dir.join("bun-preload.js");
        std::fs::write(
            &bun,
            format!(
                "Bun.plugin({{ name: \"moonproof\", setup(build) {{ \
                 build.module(\"moonproof\", () => ({{ exports: require({quoted}), loader: \"object\" }})); }} }});\n"
            ),
        )?;
        let hook = dir.join("node-hook.mjs");
        std::fs::write(
            &hook,
            format!(
                "import {{ pathToFileURL }} from \"node:url\";\n\
                 const target = pathToFileURL({quoted}).href;\n\
                 export async function resolve(specifier, context, next) {{\n\
                 \x20 if (specifier === \"moonproof\") return {{ url: target, shortCircuit: true }};\n\
                 \x20 return next(specifier, context);\n\
                 }}\n"
            ),
        )?;
        let node = dir.join("node-register.mjs");
        std::fs::write(
            &node,
            "import { register } from \"node:module\";\nregister(new URL(\"./node-hook.mjs\", import.meta.url));\n",
        )?;
        let console = dir.join("console.mjs");
        std::fs::write(&console, CONSOLE)?;
        Ok(Self { bun, node, console })
    }
}

fn digest(text: &str) -> String {
    use sha2::Digest as _;
    hex::encode(&sha2::Sha256::digest(text.as_bytes())[..8])
}

/// The console's entry: unlock, then a REPL over the module's exports.
const CONSOLE: &str = r#"import repl from "node:repl";
import * as moonproof from "moonproof";

try {
  await moonproof.wallet.unlock();
} catch (error) {
  console.error(`wallet: ${error.message}`);
}
console.log("the moonproof module is bound: simulator(), connect(), load(), wallet, network, tx, rng, address, contracts");
const server = repl.start({ prompt: "moonproof> ", useGlobal: true, ignoreUndefined: true });
for (const [name, value] of Object.entries(moonproof)) {
  if (name !== "default") globalThis[name] = value;
}
const history = process.env.MOONPROOF_CONSOLE_HISTORY;
if (history && typeof server.setupHistory === "function") {
  server.setupHistory(history, (error) => {
    if (error) console.error(`history: ${error.message}`);
  });
}
server.on("exit", () => process.exit(0));
"#;
