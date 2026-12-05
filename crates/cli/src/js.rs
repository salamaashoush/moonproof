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
        let choice = choice.map(str::to_owned).or_else(|| {
            std::env::var("MOONPROOF_JS_RUNTIME")
                .ok()
                .filter(|v| !v.is_empty())
        });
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
            }
            Self::Node(node) => {
                let mut c = Command::new(node);
                c.arg("--import").arg(&loader.node);
                c
            }
        };
        command.arg(file).args(args);
        Ok(command)
    }

    /// A command running the project's tests with the runtime's own
    /// runner (`bun test`, or vitest under Node), `moonproof` and
    /// `moonproof/test` bound, the run described by `run`.
    ///
    /// # Errors
    ///
    /// When the module is not found, or under Node when vitest is not
    /// installed.
    pub fn test(&self, run: &TestRun) -> Result<Command> {
        let loader = Loader::write(&module()?)?;
        let network = run.chain != "simulator";
        let mut command = match self {
            Self::Bun(bun) => {
                let mut c = Command::new(bun);
                c.arg("test").arg("--preload").arg(&loader.bun);
                match (network, run.workers) {
                    (true, _) | (false, Some(1)) => {}
                    (false, Some(n)) => {
                        c.arg(format!("--parallel={n}"));
                    }
                    (false, None) => {
                        c.arg("--parallel");
                    }
                }
                if let Some(pattern) = &run.name_pattern {
                    c.arg("--test-name-pattern").arg(pattern);
                }
                if let Some(retries) = run.retries {
                    c.arg(format!("--retry={retries}"));
                }
                if let Some(timeout) = run.timeout_ms {
                    c.arg(format!("--timeout={timeout}"));
                }
                if let Some(shard) = &run.shard {
                    c.arg(format!("--shard={shard}"));
                }
                if run.update_snapshots {
                    c.arg("--update-snapshots");
                }
                c
            }
            Self::Node(_) => {
                let vitest = std::env::current_dir()
                    .ok()
                    .into_iter()
                    .flat_map(|cwd| cwd.ancestors().map(Path::to_path_buf).collect::<Vec<_>>())
                    .map(|dir| dir.join("node_modules/.bin/vitest"))
                    .find(|candidate| candidate.is_file())
                    .ok_or_else(|| {
                        anyhow!("testing on Node runs vitest: add it to the project (`npm i -D vitest`), or test on Bun")
                    })?;
                let mut c = Command::new(vitest);
                // Vitest resolves test imports through Vite, not Node's
                // loader hooks: its config binds the specifiers.
                c.arg("run").arg("--config").arg(&loader.vitest);
                if network || run.workers == Some(1) {
                    c.arg("--no-file-parallelism");
                } else if let Some(n) = run.workers {
                    c.arg(format!("--maxWorkers={n}"));
                }
                if let Some(pattern) = &run.name_pattern {
                    c.arg("--testNamePattern").arg(pattern);
                }
                if let Some(retries) = run.retries {
                    c.arg(format!("--retry={retries}"));
                }
                if let Some(timeout) = run.timeout_ms {
                    c.arg(format!("--testTimeout={timeout}"));
                }
                if let Some(shard) = &run.shard {
                    c.arg(format!("--shard={shard}"));
                }
                if run.update_snapshots {
                    c.arg("--update");
                }
                c
            }
        };
        command.args(&run.passthrough).args(&run.paths);
        command
            .env("MOONPROOF_TEST", "1")
            .env("MOONPROOF_TEST_CHAIN", &run.chain);
        if let Some(wallet) = &run.wallet {
            command.env("MOONPROOF_WALLET", wallet);
        }
        if let Some(dir) = &run.coverage_dir {
            command.env("MOONPROOF_COVERAGE_DIR", dir);
        }
        if let Some(trace) = &run.trace {
            command.env("MOONPROOF_TRACE", trace);
        }
        if let Some(audit) = &run.privacy_audit {
            command.env("MOONPROOF_PRIVACY_AUDIT", audit);
        }
        if let Some(dir) = &run.audit_dir {
            command.env("MOONPROOF_AUDIT_OUT", dir);
        }
        if let Some(allow) = &run.audit_allow {
            command.env("MOONPROOF_AUDIT_ALLOW", allow);
        }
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

pub(crate) fn on_path(binary: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|dir| dir.join(binary))
        .find(|candidate| candidate.is_file())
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
        .map(|dir| dir.join("node_modules/@moonproof/node/index.js"));
    let shipped = std::env::current_exe().ok().and_then(|exe| {
        exe.parent()
            .and_then(Path::parent)
            .map(|prefix| prefix.join("lib/moonproof/node/index.js"))
    });
    let dev_checkout = std::env::current_exe().ok().and_then(|exe| {
        exe.parent()
            .and_then(Path::parent)
            .and_then(Path::parent)
            .map(|repo| repo.join("packages/node/index.js"))
    });
    installed
        .chain(shipped)
        .chain(dev_checkout)
        .find(|candidate| candidate.is_file())
        .ok_or_else(|| {
            anyhow!(
                "the moonproof module was not found: add @moonproof/node to the project, \
                 or set MOONPROOF_NODE_MODULE to its index.js"
            )
        })
}

/// The loaders binding `moonproof` to a module, one per runtime.
struct Loader {
    bun: PathBuf,
    node: PathBuf,
    console: PathBuf,
    vitest: PathBuf,
}

/// How a test run is asked to go: the options `moonproof test` passes to
/// the runtime's own runner.
#[derive(Debug, Default)]
pub struct TestRun {
    /// Where test files are found.
    pub paths: Vec<PathBuf>,
    /// Only tests whose name matches this regular expression.
    pub name_pattern: Option<String>,
    /// Worker processes; one when the chain is a network.
    pub workers: Option<u32>,
    pub retries: Option<u32>,
    pub timeout_ms: Option<u64>,
    /// `i/n`.
    pub shard: Option<String>,
    pub update_snapshots: bool,
    /// The chain tests run on: `simulator` or a network name.
    pub chain: String,
    pub wallet: Option<String>,
    /// Where each process writes its circuit coverage, when counted.
    pub coverage_dir: Option<PathBuf>,
    /// Execution trace level forwarded as `MOONPROOF_TRACE` (`calls` or `full`).
    pub trace: Option<String>,
    /// Privacy audit mode forwarded as `MOONPROOF_PRIVACY_AUDIT` (`report` or `fail`).
    pub privacy_audit: Option<String>,
    /// Where each process writes its privacy audit report, when enabled.
    pub audit_dir: Option<PathBuf>,
    /// Comma-separated privacy audit allowlist patterns (`MOONPROOF_AUDIT_ALLOW`).
    pub audit_allow: Option<String>,
    /// Extra arguments for the runner.
    pub passthrough: Vec<String>,
}

impl Loader {
    /// Write the loaders for `module` into this version's cache directory.
    fn write(module: &Path) -> Result<Self> {
        let module = std::fs::canonicalize(module)
            .with_context(|| format!("reading {}", module.display()))?;
        let quoted = serde_json::to_string(&module.display().to_string())?;
        let dir = dirs::cache_dir()
            .ok_or_else(|| anyhow!("no cache directory for the JavaScript loaders"))?
            .join("moonproof")
            .join("js")
            .join(env!("CARGO_PKG_VERSION"))
            .join(digest(&quoted));
        std::fs::create_dir_all(&dir).with_context(|| format!("creating {}", dir.display()))?;
        let package = module
            .parent()
            .ok_or_else(|| anyhow!("{} has no directory", module.display()))?;
        let test_bun = serde_json::to_string(&package.join("test-bun.mjs").display().to_string())?;
        let test_node =
            serde_json::to_string(&package.join("test-node.mjs").display().to_string())?;
        let bun = dir.join("bun-preload.js");
        std::fs::write(
            &bun,
            format!(
                "Bun.plugin({{ name: \"moonproof\", setup(build) {{\n\
                 \x20 build.module(\"moonproof\", () => ({{ exports: require({quoted}), loader: \"object\" }}));\n\
                 \x20 build.module(\"moonproof/test\", () => ({{ exports: require({test_bun}), loader: \"object\" }}));\n\
                 }} }});\n"
            ),
        )?;
        let hook = dir.join("node-hook.mjs");
        std::fs::write(
            &hook,
            format!(
                "import {{ pathToFileURL }} from \"node:url\";\n\
                 const targets = {{ moonproof: pathToFileURL({quoted}).href, \"moonproof/test\": pathToFileURL({test_node}).href }};\n\
                 export async function resolve(specifier, context, next) {{\n\
                 \x20 if (Object.hasOwn(targets, specifier)) return {{ url: targets[specifier], shortCircuit: true }};\n\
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
        let vitest = dir.join("vitest.config.mjs");
        std::fs::write(
            &vitest,
            format!(
                "export default {{\n\
                 \x20 root: process.cwd(),\n\
                 \x20 resolve: {{ alias: [\n\
                 \x20   {{ find: /^moonproof\\/test$/, replacement: {test_node} }},\n\
                 \x20   {{ find: /^moonproof$/, replacement: {quoted} }},\n\
                 \x20 ] }},\n\
                 }};\n"
            ),
        )?;
        Ok(Self {
            bun,
            node,
            console,
            vitest,
        })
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
