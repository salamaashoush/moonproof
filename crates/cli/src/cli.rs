//! `clap` definitions for every `moonproof` subcommand.
//!
//! This file owns the **shape** of the CLI surface: argument names,
//! types, mutual-exclusion groups, defaults. Behaviour lives in
//! [`crate::commands`].

use std::path::PathBuf;
use std::time::Duration;

use clap::builder::styling::{AnsiColor, Effects, Styles};
use clap::{ArgGroup, Args, Parser, Subcommand, ValueEnum};
use moonproof_compactc_runner::IrSource;

use crate::logging::LogFormat;
use crate::output::{ColorChoice, OutputMode};

const fn clap_styles() -> Styles {
    Styles::styled()
        .header(AnsiColor::BrightCyan.on_default().effects(Effects::BOLD))
        .usage(AnsiColor::BrightCyan.on_default().effects(Effects::BOLD))
        .literal(AnsiColor::Green.on_default().effects(Effects::BOLD))
        .placeholder(AnsiColor::Cyan.on_default())
        .valid(AnsiColor::Green.on_default().effects(Effects::BOLD))
        .invalid(AnsiColor::Yellow.on_default().effects(Effects::BOLD))
        .error(AnsiColor::Red.on_default().effects(Effects::BOLD))
}

const LONG_ABOUT: &str = "\
moonproof — single-binary toolchain for the Compact contract dev workflow on Midnight.

Command groups:
  Contracts & Quality:  init, build, test, check, fmt, fixup, audit, profile,
                        deploy, verify, contract, pkg, codegen, watch
  Runtime & Network:    dev, console, run, status, faucet, network, tx, inspect
  Wallets & Keys:       wallet
  Toolchain & Setup:    toolchain, lsp, mcp, agent, doctor, config, prove, completions, version

Run `moonproof <COMMAND> --help` for command-specific help.

Global output & automation:
  --json / --output json      Machine-readable JSON on stdout (diagnostics on stderr).
  MOONPROOF_OUTPUT            Default output mode: `human` or `json`.
  NO_COLOR                    Disable ANSI colors in human output.
  MOONPROOF_WALLET_PASSWORD   Read wallet passwords from env instead of TTY prompt.
  MOONPROOF_ASSUME_YES        Skip interactive confirmations (same as `--yes`).";

#[derive(Debug, Parser)]
#[command(
    name = "moonproof",
    bin_name = "moonproof",
    version,
    about = "Compact contract dev workflow CLI for Midnight",
    long_about = LONG_ABOUT,
    styles = clap_styles(),
    propagate_version = true,
    disable_help_subcommand = true,
)]
pub struct Cli {
    /// Increase log verbosity (-v = debug, -vv = trace + circuit call traces in `moonproof test`, -vvv = full IR execution traces).
    #[arg(short = 'v', long = "verbose", action = clap::ArgAction::Count, global = true)]
    pub verbose: u8,

    /// Decrease log verbosity (-q = warn, -qq = error).
    #[arg(short = 'q', long = "quiet", action = clap::ArgAction::Count, global = true)]
    pub quiet: u8,

    /// Output format for command results (`human` or `json`).
    #[arg(
        id = "output_mode",
        long = "output",
        value_enum,
        default_value_t = OutputMode::Human,
        env = "MOONPROOF_OUTPUT",
        global = true
    )]
    pub output: OutputMode,

    /// Shorthand for `--output json` (applies to every subcommand).
    #[arg(long = "json", global = true)]
    pub json: bool,

    /// When to use ANSI colors in human output (`auto`, `always`, `never`).
    #[arg(long = "color", value_enum, default_value_t = ColorChoice::Auto, global = true)]
    pub color: ColorChoice,

    /// Diagnostic log format on stderr.
    #[arg(long = "log-format", value_enum, default_value_t = LogFormat::Human, global = true)]
    pub log_format: LogFormat,

    /// Bypass the OS keychain for this invocation; never read a cached
    /// unlock and never store a new one.
    #[arg(long = "no-keychain", global = true)]
    pub no_keychain: bool,

    /// Skip every interactive confirmation prompt. Required for
    /// non-interactive automation against mainnet (where the wallet
    /// otherwise asks `[y/N]` before broadcasting). Also settable via
    /// the `MOONPROOF_ASSUME_YES=1` env var.
    #[arg(long = "yes", short = 'y', global = true)]
    pub assume_yes: bool,

    #[command(subcommand)]
    pub command: Command,
}

// clap subcommand enum — constructed once at startup, so the per-variant
// size gap (large arg structs) is irrelevant.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Subcommand)]
pub enum Command {
    /// Scaffold a new moonproof project.
    Init(InitArgs),
    /// Manage the local-dev container harness.
    Dev(DevArgs),
    /// Generate proofs locally or serve the Midnight HTTP proof-server.
    Prove(ProveArgs),
    /// Create and manage wallets, accounts, balances, and transfers.
    Wallet(WalletArgs),
    /// Manage network presets and the active default network.
    Network(NetworkArgs),
    /// Fund a wallet, account, or address (localdev genesis mint or testnet faucet).
    Faucet(FaucetArgs),
    /// Install and select pinned compactc toolchain versions.
    Toolchain(ToolchainArgs),
    /// Run diagnostic checks on the local environment.
    Doctor(DoctorArgs),
    /// Read, write, and inspect layered moonproof configuration.
    Config(ConfigArgs),
    /// Emit typed contract bindings for any supported language.
    Codegen(CodegenArgs),
    /// Manage, call, and read Compact contracts.
    Contract(ContractArgs),
    /// Compile contracts, regenerate bindings, and build the project.
    Build(BuildArgs),
    /// Validate moonproof.toml, contract dependency graph, and static privacy rules.
    Check(CheckArgs),
    /// Format Compact (`.compact`) contracts using native `format-compact`.
    Fmt(FmtArgs),
    /// Migrate and format Compact contracts using native `fixup-compact` with `COMPACT_PATH`.
    Fixup(FixupArgs),
    /// Start the compiler-backed Compact Language Server (LSP) over stdio.
    Lsp(LspArgs),
    /// Start the native Compact Model Context Protocol (MCP) server over stdio.
    Mcp(McpArgs),
    /// Scaffold AGENTS.md, .mcp.json, and Compact Agent Skills for AI coding agents.
    Agent(AgentArgs),
    /// Deploy contracts to the configured network.
    Deploy(DeployArgs),
    /// Run contract tests on the project's native test runner.
    Test(TestArgs),
    /// Re-run a command on file changes (defaults to `moonproof build && moonproof test`).
    Watch(WatchArgs),
    /// Verify a deployed contract's on-chain verifier keys match the local build.
    Verify(VerifyArgs),
    /// Profile circuit ZK constraints (k/rows), 5D block-budget usage, and DUST deploy fees.
    Profile(ProfileArgs),
    /// Run static IR taint and privacy auditing on compiled Compact contracts.
    Audit(AuditArgs),
    /// Manage Compact contract library dependencies via `COMPACT_PATH` and `moonproof.lock`.
    Pkg(PkgArgs),
    /// Balance, prove, submit, and look up transactions.
    Tx(TxArgs),
    /// Inspect Midnight artifacts such as proven transactions, addresses, and contracts.
    Inspect(InspectArgs),
    /// Show a unified dashboard of project contracts, deployments, network reachability, and wallets.
    Status(StatusArgs),
    /// Open an interactive Midnight REPL on Bun or Node with the `moonproof` module.
    Console(ConsoleArgs),
    /// Run a project script against the simulator or a configured network.
    Run(RunArgs),
    /// Generate shell completion scripts.
    Completions(CompletionsArgs),
    /// Print version, build, and toolchain identity.
    Version(VersionArgs),
}

// ---------- shared enums ----------

#[derive(Copy, Clone, Debug, PartialEq, Eq, ValueEnum)]
#[value(rename_all = "lowercase")]
pub enum Language {
    Rust,
    Typescript,
    Python,
    Go,
    Kotlin,
    Swift,
    Csharp,
    Ruby,
}

/// `Scope` lives in `moonproof_config::paths` so the wallet +
/// config helpers in `crates/session` can refer to the same type
/// without depending on the CLI crate. Re-exported here so existing
/// `crate::cli::Scope` callers keep resolving and clap continues to
/// drive the derive on this crate's argument structs.
pub use moonproof_config::paths::Scope;

#[derive(Copy, Clone, Debug, PartialEq, Eq, ValueEnum)]
#[value(rename_all = "lowercase")]
pub enum ScopeQuery {
    Project,
    User,
    Both,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, ValueEnum)]
#[value(rename_all = "lowercase")]
pub enum TableJson {
    Table,
    Json,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, ValueEnum)]
#[value(rename_all = "lowercase")]
pub enum PubkeyFormat {
    Bech32,
    Hex,
    Json,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, ValueEnum)]
#[value(rename_all = "lowercase")]
pub enum ConfigFormat {
    Table,
    Json,
    Toml,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, ValueEnum)]
#[value(rename_all = "lowercase")]
pub enum WalletRole {
    Night,
    Dust,
    Shielded,
    All,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, ValueEnum)]
#[value(rename_all = "kebab-case")]
pub enum WaitMode {
    Submitted,
    InBlock,
    Finalized,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, ValueEnum)]
#[value(rename_all = "lowercase")]
pub enum ImportSource {
    Mnemonic,
    SeedHex,
    File,
    Hardware,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, ValueEnum)]
#[value(rename_all = "lowercase")]
pub enum HardwareDevice {
    Ledger,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, ValueEnum)]
#[value(rename_all = "lowercase")]
pub enum DoctorArea {
    Harness,
    Keychain,
    Toolchain,
    Languages,
    All,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, ValueEnum)]
#[value(rename_all = "lowercase")]
pub enum ConfigPathScope {
    Project,
    User,
    Effective,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, ValueEnum)]
#[value(rename_all = "lowercase")]
pub enum CodegenLang {
    /// In-process Rust emitter targeting `moonproof_runtime` directly.
    Rust,
    /// TypeScript emitter targeting `@moonproof/runtime`.
    Ts,
    /// Python emitter targeting the `UniFFI` bindgen output of
    /// `moonproof-ffi`.
    Python,
    /// Kotlin emitter targeting `moonproof-ffi`.
    Kotlin,
    /// Swift emitter targeting `moonproof-ffi`.
    Swift,
    /// Go emitter targeting `moonproof-ffi` via `NordSecurity`'s
    /// `uniffi-bindgen-go`.
    Go,
    /// .NET / C# emitter targeting `moonproof-ffi` via
    /// `NordSecurity`'s `uniffi-bindgen-cs`.
    Csharp,
    /// Ruby emitter targeting `moonproof-ffi`.
    Ruby,
    /// Dart / Flutter emitter targeting `moonproof_sdk`.
    Dart,
}

impl CodegenLang {
    /// Stable string id used for `[codegen.plugins.<id>]` lookup and
    /// the bundled-plugin directory name (`packages/codegen-<id>`).
    #[must_use]
    pub fn as_id(&self) -> &'static str {
        match self {
            Self::Rust => "rust",
            Self::Ts => "ts",
            Self::Python => "python",
            Self::Kotlin => "kotlin",
            Self::Swift => "swift",
            Self::Go => "go",
            Self::Csharp => "csharp",
            Self::Ruby => "ruby",
            Self::Dart => "dart",
        }
    }
}

// ---------- contract ----------

#[derive(Debug, Args)]
pub struct ContractArgs {
    #[command(subcommand)]
    pub command: ContractCommand,
}

#[allow(clippy::large_enum_variant)] // clap subcommand enum, constructed once
#[derive(Debug, Subcommand)]
pub enum ContractCommand {
    /// Scaffold a new `.compact` source + register it in moonproof.toml.
    New(ContractNewArgs),
    /// Call a circuit on a deployed contract.
    Call(ContractCallArgs),
    /// Read a ledger field from a deployed contract.
    Read(ContractReadArgs),
    /// List contracts cached at `.moonproof/deployments/<network>.toml`.
    List(ContractListArgs),
    /// Export deployed contract addresses as `.env` lines, `export` lines, or JSON.
    Env(ContractEnvArgs),
}

#[derive(Debug, Args)]
pub struct ContractInspectArgs {
    /// Contract name (key in `[contracts.*]`).
    pub name: String,
    /// Network preset for the deployed-address lookup.
    #[arg(long)]
    pub network: Option<String>,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, ValueEnum)]
#[value(rename_all = "kebab-case")]
pub enum SubmitStage {
    /// Tagged `ProvenTx` — runs balance + submit + wait.
    Proven,
    /// Tagged `FinalizedTx` — submits as-is + waits.
    #[default]
    Finalized,
}

#[derive(Debug, Args)]
pub struct ContractCallArgs {
    /// Contract name (key in `[contracts.*]`).
    pub name: String,
    /// Circuit name (must be exported + provable).
    pub circuit: String,
    /// Positional circuit arguments.  Each value is parsed against
    /// the IR's `TypeDescriptor` for that position — Boolean accepts
    /// `true`/`false`/`1`/`0`, Uint accepts `100k` / `1.5M` /
    /// `0xff` / `1_000`, Bytes/Field accept hex (with or without a
    /// `0x` prefix), Vector accepts JSON arrays or comma-separated
    /// lists, Struct/Tuple accept JSON literals, Enum accepts the
    /// variant name.  Sentinels (`@wallet`, `@contract:<name>`,
    /// `@now`, `@nonce`, `@domain:<label>`, …) resolve at call time.
    pub args: Vec<String>,
    /// `--field <path>=<value>` — override or fill in a struct field
    /// (nested via `.`).  Repeatable.  Useful when the surrounding
    /// arg is a struct and only some fields need a sentinel.
    #[arg(long = "field", value_parser = parse_kv)]
    pub fields: Vec<(String, String)>,
    /// `--show-signature` — print the typed signature derived from
    /// the IR and exit without submitting a transaction.
    #[arg(long = "show-signature")]
    pub show_signature: bool,
    /// `--witness <name>=<value>` — supply a constant return value
    /// for the named witness.  Repeatable; covers
    /// "witness reads private state, doesn't mutate it".
    #[arg(long = "witness", value_parser = parse_kv)]
    pub witnesses: Vec<(String, String)>,
    /// `--witnesses-script <path>` — child-process witness backend
    /// speaking JSON-line stdio (one request per call on stdin, one
    /// response on stdout).  Any executable that can read/write JSON
    /// lines works (Python, Node, Bash, compiled Go, etc.).
    #[arg(long = "witnesses-script")]
    pub witnesses_script: Option<PathBuf>,
    /// `--private-state <json>` — initial private state passed into
    /// the call (default `null`).
    #[arg(long = "private-state")]
    pub private_state: Option<String>,
    /// `--coin <index>` — pick the live shielded coin at the given
    /// `mt_index`-tracked position; populates a
    /// `QualifiedShieldedCoinInfo`-shaped argument from the wallet's
    /// shielded state.
    #[arg(long = "coin")]
    pub coin: Option<u64>,
    /// `--coin-color <NIGHT|hex>` / `--coin-token <hex>` — token type
    /// for the coin descriptor.  Used both to filter `--coin` matches
    /// and to specify the deposit color for fresh `ShieldedCoinInfo`
    /// args.
    #[arg(long = "coin-color")]
    pub coin_color: Option<String>,
    /// Alias for `--coin-color`.
    #[arg(long = "coin-token", conflicts_with = "coin_color")]
    pub coin_token: Option<String>,
    /// `--coin-value <amount>` — value used when assembling a fresh
    /// `ShieldedCoinInfo` deposit descriptor.  Accepts the same
    /// `100k` / `1.5M` / `0xff` styles as Uint args.
    #[arg(long = "coin-value")]
    pub coin_value: Option<String>,
    /// `--include-spent` — allow `--coin <index>` to point at a
    /// known-spent coin; useful for testing rejection paths.
    #[arg(long = "include-spent")]
    pub include_spent: bool,
    /// `--recipient <bech32>` — bech32 shielded address used for
    /// circuits with a `ZswapCoinPublicKey`-shaped recipient
    /// argument.  Decodes to the underlying coin pubkey bytes.
    #[arg(long = "recipient")]
    pub recipient: Option<String>,
    /// Override the contract address (defaults to the deployment
    /// cache entry for this contract on `--network`).
    #[arg(long)]
    pub address: Option<String>,
    /// Network preset.
    #[arg(long)]
    pub network: Option<String>,
    /// Wallet name.
    #[arg(long = "wallet")]
    pub keystore: Option<String>,
    /// How long to wait for the call tx.
    /// Submission wait-stage. Defaults to the network-appropriate
    /// stage when omitted: `finalized` for fund-class networks
    /// (mainnet, preprod), `in-block` for everything else.
    #[arg(long, value_enum)]
    pub wait: Option<WaitMode>,
    /// Build the unproven transaction and stop. Does not prove,
    /// balance, or submit. Implies `--no-submit`. The output file gets
    /// the tagged-serialized `UnprovenTx` bytes — feed it to
    /// `moonproof prove tx --in <file>` (or any Midnight proof-server)
    /// to generate the proof externally.
    #[arg(long = "emit-unproven-tx")]
    pub emit_unproven_tx: Option<PathBuf>,
    /// Build + prove and stop before fee-balancing. Output is the
    /// tagged-serialized `ProvenTx`.
    #[arg(long = "emit-proven-tx")]
    pub emit_proven_tx: Option<PathBuf>,
    /// Build + prove + balance and stop before submission. Output is
    /// the tagged-serialized `FinalizedTx` — the exact bytes the node
    /// would have received. Useful for offline signing flows or
    /// handing the prepared tx to a separate node operator.
    #[arg(long = "emit-tx")]
    pub emit_tx: Option<PathBuf>,
    /// Skip submission to the chain. When combined with one of the
    /// `--emit-*` flags, the pipeline runs only as far as the chosen
    /// emit demands. Without an emit flag this still runs the full
    /// build + prove + balance pipeline (useful for timing).
    #[arg(long = "no-submit")]
    pub no_submit: bool,
}

#[derive(Debug, Args)]
pub struct ContractReadArgs {
    /// Contract name.
    pub name: String,
    /// Ledger field name.
    pub field: String,
    /// Override the contract address (defaults to deployment cache).
    #[arg(long)]
    pub address: Option<String>,
    /// Network preset.
    #[arg(long)]
    pub network: Option<String>,
}

#[derive(Debug, Args)]
pub struct ContractListArgs {
    /// Network preset (defaults to `default_network`).
    #[arg(long)]
    pub network: Option<String>,
}

#[derive(Debug, Args)]
pub struct ContractEnvArgs {
    /// Network preset (defaults to `default_network`).
    #[arg(long)]
    pub network: Option<String>,
    /// Prefix each line with `export ` for shell evaluation (`eval "$(moonproof contract env --export)"`).
    #[arg(long)]
    pub export: bool,
    /// Write the generated environment lines directly to a file (e.g. `.env.midnight`).
    #[arg(long)]
    pub write: Option<PathBuf>,
}

#[derive(Debug, Args)]
pub struct ContractNewArgs {
    /// Contract identifier — also the `[contracts.<name>]` key.
    pub name: String,
    /// Built-in template ID or path to a local file / HTTPS URL.
    #[arg(long = "template", default_value = "counter")]
    pub template: String,
    /// Skip the first compactc + codegen + `cargo check` pass.
    #[arg(long = "no-compile")]
    pub no_compile: bool,
}

// ---------- build ----------

#[derive(Debug, Args)]
pub struct BuildArgs {
    /// Restrict to one named contract from `[contracts.*]`.
    #[arg(long = "contract")]
    pub contract: Option<String>,
    /// Skip the codegen step.
    #[arg(long = "no-codegen")]
    pub no_codegen: bool,
    /// Skip the trailing `cargo build`.
    #[arg(long = "no-cargo")]
    pub no_cargo: bool,
    /// Where `runtime-ir.cbor` comes from: `auto` (default), `fork`
    /// (fork-compile the `.compact` source), or `lift` (lift the stock
    /// compactc output). Overrides `[toolchain] ir_source`.
    #[arg(long = "ir-source")]
    pub ir_source: Option<IrSource>,
}

// ---------- deploy ----------

#[derive(Debug, Args)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each bool is an independent clap `--flag`; folding them into an enum would change the CLI"
)]
pub struct DeployArgs {
    /// Names of the contracts to deploy.  When empty, every contract
    /// in `[contracts.*]` is considered.
    pub contracts: Vec<String>,
    /// Network preset name from `[networks.<name>]` (defaults to
    /// `default_network`).
    #[arg(long)]
    pub network: Option<String>,
    /// Wallet to use for the deployer signing keys.  Defaults to
    /// `[wallet] default_wallet`.
    #[arg(long = "wallet")]
    pub keystore: Option<String>,
    /// Re-deploy even when the local cache + on-chain state agree.
    /// Also overrides the reconciliation check: a diverged `plan_hash`
    /// in the journal aborts the deploy unless `--force` is passed.
    #[arg(long)]
    pub force: bool,
    /// How long to wait per submission.
    /// Submission wait-stage. Defaults to the network-appropriate
    /// stage when omitted: `finalized` for fund-class networks
    /// (mainnet, preprod), `in-block` for everything else.
    #[arg(long, value_enum)]
    pub wait: Option<WaitMode>,
    /// Skip the actual submission — print the plan only.
    #[arg(long = "dry-run", conflicts_with = "plan")]
    pub dry_run: bool,
    /// Emit the typed deploy plan as JSON (one object per contract).
    /// Stronger form of `--dry-run` aimed at CI gating: walks every
    /// per-contract input, computes `plan_hash` + `cache_state`, exits
    /// without touching the network.
    #[arg(long, conflicts_with = "dry_run")]
    pub plan: bool,
    /// Continue an interrupted multi-contract deploy. Skips contracts
    /// whose journal state is `completed`; retries `failed` and
    /// `in-flight`. Errors when a recorded `plan_hash` no longer
    /// matches the current build (suggesting `--force`).
    #[arg(long)]
    pub resume: bool,
    /// Deploy a contract too large for one transaction across several:
    /// the ledger + a subset of circuits in the deploy, then the
    /// remaining circuits via maintenance transactions. Without this
    /// flag, a deploy that would exceed the per-transaction limits (the
    /// ledger's byte limit, and the node's share of the block limits as
    /// the ledger's cost model prices it) is rejected up front with a
    /// hint to re-run with `--incremental`.
    #[arg(long)]
    pub incremental: bool,
    /// A per-transaction byte cap tighter than the ledger's and the
    /// node's, which always apply: the incremental planner packs under
    /// it, and a single-shot deploy over it gets the oversize hint.
    #[arg(long = "max-tx-bytes")]
    pub max_tx_bytes: Option<usize>,
    /// Compile each target's `.compact` source before deploying (the
    /// `compactc` step of `moonproof build`), refreshing
    /// `runtime-ir.cbor` + `keys/` when stale. Uses whatever compactc is
    /// reachable: the runtime-ir fork emits `runtime-ir.cbor` directly,
    /// the upstream compactc's output is lifted. See `--ir-source`.
    #[arg(long)]
    pub build: bool,
    /// With `--build`, where `runtime-ir.cbor` comes from: `auto`
    /// (default), `fork` (fork-compile the `.compact` source), or `lift`
    /// (lift the stock compactc output). Overrides `[toolchain] ir_source`.
    #[arg(long = "ir-source")]
    pub ir_source: Option<IrSource>,
}

// ---------- warm ----------

#[derive(Debug, Args)]
pub struct WarmArgs {
    /// Names of contracts to warm. Empty → every contract in
    /// `[contracts.*]`.
    pub contracts: Vec<String>,
}

// ---------- tx ----------

#[derive(Debug, Args)]
pub struct TxArgs {
    #[command(subcommand)]
    pub command: TxCommand,
}

#[derive(Debug, Subcommand)]
pub enum TxCommand {
    /// Fetch + decode a finalized transaction by its hash.
    Status(TxStatusArgs),
    /// Add a dust-fee spend to an unproven transaction. Input is a
    /// tagged-serialized unproven tx (hex); output is the balanced
    /// unproven tx (hex), ready for `tx prove`.
    Balance(TxBalanceArgs),
    /// Prove every preimage of an unproven transaction. Input is the
    /// balanced unproven tx (hex); output is the sealed tx (hex),
    /// ready for `tx submit`. Routes through the network's HTTP
    /// proof-server when one is configured, otherwise proves in-process.
    Prove(TxProveArgs),
    /// Submit a finalized or proven transaction (`--stage finalized|proven`)
    /// to the node and wait for the requested stage.
    Submit(TxSubmitArgs),
    /// Balance, sign, prove, and submit an unproven transaction in one
    /// pass. Input is the unproven tx (hex); output is the tx hash.
    Send(TxSendArgs),
}

#[derive(Debug, Args)]
pub struct InspectArgs {
    #[command(subcommand)]
    pub command: InspectCommand,
}

#[derive(Debug, Subcommand)]
pub enum InspectCommand {
    /// Decode and inspect a tagged-serialized `ProvenTx` (hex, file, or stdin).
    Tx(TxInspectArgs),
    /// Decode and classify a Midnight Bech32m address or 32-byte hex address.
    Address(InspectAddressArgs),
    /// Inspect a project contract's IR schema, circuits, digests, and deployed address.
    Contract(ContractInspectArgs),
}

#[derive(Debug, Args)]
pub struct InspectAddressArgs {
    /// Midnight Bech32m address (`mn_addr_...`, `mn_shield-addr_...`, ...) or hex string.
    pub address: String,
    /// Network preset used when matching hex addresses against `.moonproof/deployments/<net>.toml`.
    #[arg(long)]
    pub network: Option<String>,
}

#[derive(Debug, Args)]
pub struct StatusArgs {
    /// Network preset (defaults to `default_network`).
    #[arg(long)]
    pub network: Option<String>,
    /// Skip live HTTP reachability probes against indexer and proof server.
    #[arg(long)]
    pub offline: bool,
}

#[derive(Debug, Args)]
pub struct TxInspectArgs {
    /// Hex-encoded `ProvenTx` payload (with or without `0x`), path to a file
    /// containing hex or raw bytes, or `-` to read from stdin.
    pub tx: Option<String>,
    /// Read the `ProvenTx` payload from a file (hex text or raw tagged bytes).
    #[arg(long)]
    pub file: Option<PathBuf>,
}

#[derive(Debug, Args)]
pub struct TxStatusArgs {
    /// Transaction hash (32-byte) or identifier (33-byte), hex-encoded.
    /// Accepts an optional `0x` prefix; both lookups are tried, like
    /// the block explorer. Pass `-` to read the value from stdin.
    #[arg(value_name = "HASH_OR_ID")]
    pub hash: String,
    /// Network preset name; defaults to `default_network`.
    #[arg(long)]
    pub network: Option<String>,
    /// Poll the indexer until the transaction is indexed (or
    /// `--timeout` elapses) instead of failing immediately. Handles
    /// indexer lag right after a submission. (`--wait` elsewhere means
    /// a submission stage; status polls, hence `--watch`.)
    #[arg(long)]
    pub watch: bool,
    /// Poll budget for `--watch` (e.g. `30s`, `2m`). Default `2m`.
    #[arg(long, value_parser = parse_humantime, default_value = "2m")]
    pub timeout: Duration,
}

#[derive(Debug, Args)]
pub struct TxBalanceArgs {
    /// Tagged-serialized unproven transaction, hex-encoded. Omit to
    /// read from `--file` or stdin.
    pub tx: Option<String>,
    /// Read the hex transaction from a file (`-` for stdin) instead of
    /// the positional argument.
    #[arg(long, conflicts_with = "tx")]
    pub file: Option<String>,
    /// Write the resulting hex to a file (`-` for stdout) instead of
    /// stdout.
    #[arg(long)]
    pub out: Option<String>,
    /// Wallet name; defaults to `[wallet] default_wallet`.
    #[arg(long = "wallet")]
    pub keystore: Option<String>,
    /// Network preset name; defaults to `default_network`.
    #[arg(long)]
    pub network: Option<String>,
}

#[derive(Debug, Args)]
pub struct TxProveArgs {
    /// Tagged-serialized unproven transaction, hex-encoded. Omit to
    /// read from `--file` or stdin.
    pub tx: Option<String>,
    /// Read the hex transaction from a file (`-` for stdin) instead of
    /// the positional argument.
    #[arg(long, conflicts_with = "tx")]
    pub file: Option<String>,
    /// Write the resulting hex to a file (`-` for stdout) instead of
    /// stdout.
    #[arg(long)]
    pub out: Option<String>,
    /// Network preset name; defaults to `default_network`.
    /// Selects the proving backend (in-process unless the preset sets
    /// `proof_server_url`).
    #[arg(long)]
    pub network: Option<String>,
}

#[derive(Debug, Args)]
pub struct TxSubmitArgs {
    /// Tagged-serialized transaction, hex-encoded. Omit to read from
    /// `--file` or stdin.
    pub tx: Option<String>,
    /// Read the transaction from a file (`-` for stdin) instead of the
    /// positional argument.
    #[arg(long, conflicts_with = "tx")]
    pub file: Option<String>,
    /// Input stage: `finalized` (default) submits as-is; `proven` runs
    /// wallet fee-balancing before submission.
    #[arg(long, value_enum, default_value_t = SubmitStage::Finalized)]
    pub stage: SubmitStage,
    /// Wallet name (used for fee balancing when `--stage proven`).
    #[arg(long = "wallet")]
    pub keystore: Option<String>,
    /// Network preset name; defaults to `default_network`.
    #[arg(long)]
    pub network: Option<String>,
    /// Submission wait-stage. Defaults to the network-appropriate
    /// stage when omitted: `finalized` for fund-class networks
    /// (mainnet, preprod), `in-block` for everything else.
    #[arg(long, value_enum)]
    pub wait: Option<WaitMode>,
    /// After the submission lands, poll the indexer until the tx is
    /// indexed and print its decoded status.
    #[arg(long)]
    pub watch: bool,
}

#[derive(Debug, Args)]
pub struct TxSendArgs {
    /// Tagged-serialized unproven transaction, hex-encoded. Omit to
    /// read from `--file` or stdin.
    pub tx: Option<String>,
    /// Read the hex transaction from a file (`-` for stdin) instead of
    /// the positional argument.
    #[arg(long, conflicts_with = "tx")]
    pub file: Option<String>,
    /// Wallet name; defaults to `[wallet] default_wallet`.
    #[arg(long = "wallet")]
    pub keystore: Option<String>,
    /// Network preset name; defaults to `default_network`.
    #[arg(long)]
    pub network: Option<String>,
    /// Submission wait-stage. Defaults to the network-appropriate
    /// stage when omitted: `finalized` for fund-class networks
    /// (mainnet, preprod), `in-block` for everything else.
    #[arg(long, value_enum)]
    pub wait: Option<WaitMode>,
    /// After the submission lands, poll the indexer until the tx is
    /// indexed and print its decoded status.
    #[arg(long)]
    pub watch: bool,
}

// ---------- console ----------

#[derive(Debug, Args)]
pub struct ConsoleArgs {
    /// Network preset name from `[networks.<name>]`. Defaults to
    /// `default_network`.
    #[arg(long)]
    pub network: Option<String>,
    /// Wallet name to unlock for the session.
    #[arg(long)]
    pub wallet: Option<String>,
    /// Override the persistent history file location. Defaults to
    /// `<config_dir>/moonproof/repl_history`.
    #[arg(long)]
    pub history_path: Option<PathBuf>,
    /// The JavaScript runtime: `bun` or `node`. Defaults to
    /// `MOONPROOF_JS_RUNTIME`, else Bun when installed, else Node.
    #[arg(long)]
    pub runtime: Option<String>,
}

#[derive(Debug, Args)]
pub struct RunArgs {
    /// Script file to run (`.ts`, `.js`, `.py`, `.go`, `.rb`, `.swift`,
    /// `.cs`, `.kt`, `.kts`, `.rs`) or a `[scripts.<name>]` entry from
    /// `moonproof.toml`.
    pub file: PathBuf,
    /// Network preset name from `[networks.<name>]`. Sets
    /// `MOONPROOF_NETWORK` and `MOONPROOF_CHAIN` for the script.
    #[arg(long)]
    pub network: Option<String>,
    /// Wallet name to unlock when the script connects to a network.
    /// Sets `MOONPROOF_WALLET`.
    #[arg(long)]
    pub wallet: Option<String>,
    /// JavaScript runtime for `.ts`/`.js` scripts: `bun` or `node`.
    /// Defaults to `MOONPROOF_JS_RUNTIME`, else Bun when installed, else Node.
    #[arg(long)]
    pub runtime: Option<String>,
    /// Arguments passed through to the script.
    #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
    pub args: Vec<String>,
}

// ---------- verify ----------

#[derive(Debug, Args)]
pub struct VerifyArgs {
    /// Names of contracts to verify.  When empty, every contract in
    /// `[contracts.*]` with a deployment-cache entry is verified.
    pub contracts: Vec<String>,
    /// Override the contract address (defaults to
    /// `.moonproof/deployments/<network>.toml` for the contract).
    #[arg(long)]
    pub address: Option<String>,
    /// Network preset name from `[networks.<name>]`. Defaults to
    /// `default_network`.
    #[arg(long)]
    pub network: Option<String>,
}

// ---------- watch ----------

#[derive(Debug, Args)]
pub struct WatchArgs {
    /// Glob-ish pattern restricting which files trigger a re-run.
    /// Substring match: `--filter src/` only re-runs on changes
    /// under `src/`. Repeatable.
    #[arg(long = "filter")]
    pub filter: Vec<String>,
    /// Debounce window for coalescing rapid bursts of events.
    /// Default 300ms — same window `moonproof codegen --watch` uses.
    #[arg(long, value_parser = parse_humantime, default_value = "300ms")]
    pub debounce: Duration,
    /// Command to re-run. When empty, defaults to
    /// `moonproof build && moonproof test`. Anything after `--` is
    /// forwarded verbatim — pipes / env / multi-word commands are
    /// supported by routing through `sh -c`.
    #[arg(last = true)]
    pub command: Vec<String>,
}

// ---------- test ----------

#[derive(Debug, Args)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each bool is an independent clap `--flag`; folding them into an enum would change the CLI"
)]
pub struct TestArgs {
    /// Run only the tests whose name matches: a regular expression over
    /// the test's title for TypeScript tests, the language test command's
    /// own filter otherwise.
    pub filter: Option<String>,
    /// Spin up the bollard sandbox before running tests, run
    /// `cargo test -- --ignored` (the harness-required tests gated
    /// behind `#[ignore]`), then tear the sandbox down. Mirrors
    /// `anchor test`'s auto-validator and `aztec test`'s sandbox
    /// boot.
    #[arg(long)]
    pub integration: bool,
    /// Run `cargo llvm-cov` instead of `cargo test`. Requires the
    /// `cargo-llvm-cov` binary on PATH; surface a helpful install
    /// hint when it's missing.
    #[arg(long)]
    pub coverage: bool,
    /// Re-run on file changes (`.compact`, `runtime-ir.cbor`,
    /// `manifest.toml`, `*.rs`, `Cargo.toml`). Same notify-rs
    /// machinery `moonproof codegen --watch` uses; 300ms debounce.
    #[arg(long)]
    pub watch: bool,
    /// Set the `MOONPROOF_FUZZ_RUNS` env var for the cargo invocation.
    /// Tests that opt into the simulator's `fuzz()` cheatcode can
    /// read this to scale per-iteration runs (defaults to whatever
    /// the test code passes — 64 in `FuzzConfig::default()`).
    #[arg(long = "fuzz")]
    pub fuzz_runs: Option<u32>,
    /// Forwarded to the test runner (anything after `--`). Lets
    /// callers pass cargo-test-specific args without moonproof
    /// re-implementing them: `moonproof test -- --nocapture`.
    #[arg(last = true)]
    pub passthrough: Vec<String>,
    /// Skip the implicit `moonproof build` preflight (compactc +
    /// codegen). Useful when the contracts are known fresh and the
    /// caller only changed test code.
    #[arg(long = "no-build")]
    pub no_build: bool,
    /// How many test files run at once (TypeScript tests).
    #[arg(long, short = 'j')]
    pub workers: Option<u32>,
    /// A reporter, as the runner names it: `junit` or `dots` on bun test
    /// (junit with `-- --reporter-outfile=<file>`), `dot`, `json`,
    /// `junit`, `tap` and the rest on vitest. Repeatable.
    #[arg(long)]
    pub reporter: Vec<String>,
    /// Retry a failing test this many times (TypeScript tests).
    #[arg(long)]
    pub retries: Option<u32>,
    /// Run one shard of the suite, `X/N` (TypeScript tests).
    #[arg(long)]
    pub shard: Option<String>,
    /// Rewrite snapshot baselines (TypeScript tests).
    #[arg(long = "update-snapshots", short = 'u')]
    pub update_snapshots: bool,
    /// The chain TypeScript tests run on: `simulator`, the default, or a
    /// configured network such as `localdev`; sets `use.chainKind`.
    #[arg(long)]
    pub chain: Option<String>,
    /// The wallet that signs on a network chain (TypeScript tests).
    /// Defaults to `[wallet] default_wallet`.
    #[arg(long)]
    pub wallet: Option<String>,
    /// The JavaScript runtime TypeScript tests run on: `bun` or `node`.
    /// Defaults to `MOONPROOF_JS_RUNTIME`, else Bun when installed, else
    /// Node (with vitest).
    #[arg(long)]
    pub runtime: Option<String>,
    /// Print per-circuit simulator execution traces (`MOONPROOF_TRACE=1`).
    #[arg(long)]
    pub trace: bool,
    /// Output format for `--coverage` (`table`, `json`, or `lcov`).
    #[arg(long = "coverage-format", value_enum, default_value_t = CoverageFormat::Table)]
    pub coverage_format: CoverageFormat,
    /// Minimum exported-circuit coverage percentage (`0..=100`) required when
    /// `--coverage` is set; exits non-zero if below threshold.
    #[arg(long = "coverage-min")]
    pub coverage_min: Option<f64>,
    /// Audit simulator runs for witness values appearing in on-chain public
    /// transcripts (`--privacy-audit` / `--privacy-audit=fail` fails on leaks;
    /// `--privacy-audit=report` aggregates findings without failing).
    #[arg(
        long = "privacy-audit",
        value_enum,
        num_args = 0..=1,
        require_equals = true,
        default_missing_value = "fail"
    )]
    pub privacy_audit: Option<PrivacyAuditArg>,
}

/// Output format for `moonproof test --coverage`.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, ValueEnum)]
#[value(rename_all = "lowercase")]
pub enum CoverageFormat {
    #[default]
    Table,
    Json,
    Lcov,
}

/// Mode for `moonproof test --privacy-audit[=fail|report]`.
#[derive(Copy, Clone, Debug, PartialEq, Eq, ValueEnum)]
#[value(rename_all = "lowercase")]
pub enum PrivacyAuditArg {
    Fail,
    Report,
}

impl PrivacyAuditArg {
    #[must_use]
    pub const fn as_env_str(self) -> &'static str {
        match self {
            Self::Fail => "fail",
            Self::Report => "report",
        }
    }
}

// ---------- codegen ----------

#[derive(Debug, Args)]
pub struct CodegenArgs {
    /// Target language for the emitted bindings. When omitted, emits every
    /// entry in `[[codegen.targets]]` (falling back to `[project] language`
    /// or `rust`).
    #[arg(long = "lang", value_enum)]
    pub lang: Option<CodegenLang>,

    /// Restrict emission to one named contract from `[contracts.*]`
    /// in moonproof.toml.  When omitted, every declared contract
    /// emits.
    #[arg(long = "contract")]
    pub contract: Option<String>,

    /// Where to write generated source.  Defaults to
    /// `[codegen] out_dir` (which itself defaults to `src/contracts/`).
    #[arg(long = "out")]
    pub out: Option<PathBuf>,

    /// Compare the about-to-emit IR against the committed
    /// `<name>.ir.lock.json` for each contract.  Exits non-zero on
    /// any structural change without writing anything.
    #[arg(long = "check", conflicts_with = "watch")]
    pub check: bool,

    /// Re-run codegen whenever a contract's `runtime-ir.cbor` /
    /// `manifest.toml` / `.compact` source changes.  Blocks until
    /// interrupted.
    #[arg(long = "watch", conflicts_with = "check")]
    pub watch: bool,
}

// ---------- init ----------

#[derive(Debug, Args)]
pub struct InitArgs {
    /// Project name. Becomes the directory name and the `[project]
    /// name` field in moonproof.toml.
    pub name: String,

    /// Source language for the dApp scaffolding.
    #[arg(long = "language", value_enum, default_value_t = Language::Rust)]
    pub language: Language,

    /// Template variant within the chosen language. Currently only
    /// "counter" ships per language.
    #[arg(long = "template", default_value = "counter")]
    pub template: String,

    /// Git ref (tag, branch, or commit) to fetch templates from. Without
    /// it (and without `--source`) the templates built into this
    /// binary are used.
    #[arg(long = "ref")]
    pub git_ref: Option<String>,

    /// Override the git source URL templates are fetched from.
    /// Defaults to the canonical moonproof repo on GitHub.
    #[arg(long)]
    pub source: Option<String>,

    /// Skip the GitHub fetch and use the templates compiled into
    /// this CLI binary. Useful offline or in air-gapped CI.
    #[arg(long)]
    pub offline: bool,

    /// Use templates from a local directory instead of GitHub or
    /// the bundled set. Path must follow `<dir>/<language>/<template>/`.
    #[arg(long = "local-templates")]
    pub local_templates: Option<PathBuf>,

    /// How to wire up the moonproof Cargo deps in the scaffolded
    /// project. `ssh` emits `ssh://git@github.com/...` URLs pinned to
    /// the commit this binary was built from. `https` emits public
    /// github URLs (combine with the scaffold's `.cargo/config.toml`
    /// so private repos resolve via the user's git auth). `local-paths`
    /// emits `path = ...` deps against a local moonproof checkout —
    /// pass `--workspace-root` or set `MOONPROOF_DEV_REPO`. Default: a
    /// debug build whose source checkout still exists uses that
    /// checkout (`local-paths`); any other build uses `ssh`.
    #[arg(long = "deps", value_enum)]
    pub deps: Option<DepMode>,

    /// Local moonproof checkout used by `--deps local-paths`. Falls
    /// back to the `MOONPROOF_DEV_REPO` env var when omitted.
    #[arg(long = "workspace-root")]
    pub workspace_root: Option<PathBuf>,

    /// crates.io version requirement used by `--deps crates-io`.
    /// Defaults to the CLI's own `CARGO_PKG_VERSION`.
    #[arg(long = "deps-version")]
    pub deps_version: Option<String>,
}

#[derive(Debug, Default, Clone, Copy, ValueEnum)]
#[value(rename_all = "kebab-case")]
pub enum DepMode {
    /// Emit `{ git = "ssh://git@github.com/..." }` deps. Default
    /// while the moonproof repo is private — relies on the user's
    /// ssh keys for resolution.
    #[default]
    Ssh,
    /// Emit `{ git = "https://..." }` deps. Combine with the
    /// scaffold's `.cargo/config.toml` (`net.git-fetch-with-cli =
    /// true`) so private repos resolve via the user's git auth.
    Https,
    /// Emit `{ path = "<workspace>/crates/<dir>" }` deps against a
    /// local moonproof checkout. For developing inside the repo.
    LocalPaths,
    /// Emit crates.io version deps (`"0.1.0"` style). Use after the
    /// moonproof crates ship to crates.io. Version defaults to this
    /// CLI's `CARGO_PKG_VERSION`; override with `--deps-version`.
    CratesIo,
}

// ---------- prove ----------

#[derive(Debug, Args)]
pub struct ProveArgs {
    #[command(subcommand)]
    pub command: ProveCommand,
}

#[derive(Debug, Subcommand)]
pub enum ProveCommand {
    /// Low-level: prove a `ProofPreimageVersioned` payload. Mirrors
    /// the server's `POST /prove` endpoint.
    Preimage(ProvePreimageArgs),
    /// Transaction-level: prove every input of an unproven tx. Mirrors
    /// the server's `POST /prove-tx` endpoint.
    Tx(ProveTxArgs),
    /// Validate a `ProofPreimageVersioned` shape against the optional
    /// IR. Mirrors `POST /check`.
    Check(ProveCheckArgs),
    /// Extract the circuit `k` (size exponent) from a ZKIR payload.
    /// Mirrors `POST /k`.
    K(ProveKArgs),
    /// Pre-fetch the SRS file for a given circuit `k` from the
    /// Midnight S3 bucket. Mirrors `GET /fetch-params/:k`.
    FetchParams(ProveFetchParamsArgs),
    /// Project-level prefetch: walk every `[contracts.*]` zkir,
    /// dedupe by circuit `k`, parallel-fetch SRS for each. Cuts
    /// time-to-first-proof on cold checkouts.
    Warm(WarmArgs),
    /// JSON analysis of a ZKIR. Mirrors `POST /api/circuit-info`.
    CircuitInfo(ProveCircuitInfoArgs),
    /// Print the prover-engine version string. Mirrors `GET /version`.
    Version,
    /// Print the supported proof-preimage versions. Mirrors
    /// `GET /proof-versions`.
    Versions,
    /// Run a one-shot health check (always OK if the binary loads).
    /// Mirrors `GET /health`.
    Health,
    /// Run the HTTP proof-server in this process. Identical surface
    /// to the standalone `moonproof-server` binary; lets you skip the
    /// docker image entirely.
    Serve(ProveServeArgs),
}

#[derive(Debug, Args)]
#[command(group(
    ArgGroup::new("preimage_input")
        .required(true)
        .args(["input", "wire"]),
))]
pub struct ProvePreimageArgs {
    /// Path to a `ProofPreimageVersioned` (binary, midnight-tagged).
    /// Use `-` for stdin. Pair with `--keys` + `--binding-input` for
    /// the matching components.
    #[arg(long = "in", short = 'i', conflicts_with = "wire")]
    pub input: Option<String>,
    /// Optional `ProvingKeyMaterial` (binary, midnight-tagged) — if
    /// omitted, built-in ZSwap/Dust key resolution is used.
    #[arg(long = "keys", conflicts_with = "wire")]
    pub keys: Option<String>,
    /// Optional binding-input `Fr` scalar, hex-encoded.
    #[arg(long = "binding-input", conflicts_with = "wire")]
    pub binding_input: Option<String>,
    /// Path to a tagged 3-tuple
    /// `(ProofPreimageVersioned, Option<ProvingKeyMaterial>, Option<Fr>)`
    /// — byte-identical to the HTTP `POST /prove` request body the
    /// midnight-ledger SDK produces via `createProvingPayload`. Lets
    /// scripts and the TS `cliProvingProvider` pipe the same payload
    /// in unchanged. Use `-` for stdin.
    #[arg(long = "wire", conflicts_with_all = ["input", "keys", "binding_input"])]
    pub wire: Option<String>,
    /// Output path for the resulting `ProofVersioned` bytes. Use `-`
    /// for stdout (refused if stdout is a TTY).
    #[arg(long = "out", short = 'o', default_value = "-")]
    pub output: String,
    /// Override the prover engine's max concurrent slot count.
    #[arg(long)]
    pub concurrency: Option<usize>,
}

#[derive(Debug, Args)]
pub struct ProveTxArgs {
    /// Path to an unproven transaction payload (binary). Use `-` for stdin.
    #[arg(long = "in", short = 'i')]
    pub input: String,
    /// Output path for the proven transaction. Use `-` for stdout
    /// (refused if stdout is a TTY).
    #[arg(long = "out", short = 'o', default_value = "-")]
    pub output: String,
    #[arg(long)]
    pub concurrency: Option<usize>,
}

#[derive(Debug, Args)]
#[command(group(
    ArgGroup::new("check_input")
        .required(true)
        .args(["input", "wire"]),
))]
pub struct ProveCheckArgs {
    /// Path to a `ProofPreimageVersioned` (binary). Use `-` for stdin.
    #[arg(long = "in", short = 'i', conflicts_with = "wire")]
    pub input: Option<String>,
    /// Optional ZKIR payload (binary, midnight-tagged) to cross-check
    /// the preimage against.
    #[arg(long = "ir", conflicts_with = "wire")]
    pub ir: Option<String>,
    /// Path to a tagged 2-tuple `(ProofPreimageVersioned, Option<WrappedIr>)`
    /// — byte-identical to the HTTP `POST /check` request body
    /// `createCheckPayload` produces. Use `-` for stdin.
    #[arg(long = "wire", conflicts_with_all = ["input", "ir"])]
    pub wire: Option<String>,
    /// Write the result as the HTTP `POST /check` response, a tagged
    /// `Vec<Option<u64>>`, to this path (`-` for stdout) instead of
    /// printing JSON.
    #[arg(long = "out", short = 'o')]
    pub output: Option<String>,
    /// Proving worker threads.
    #[arg(long)]
    pub concurrency: Option<usize>,
}

#[derive(Debug, Args)]
pub struct ProveKArgs {
    /// Path to a `ProofPreimageVersioned` (binary). Use `-` for stdin.
    #[arg(long = "in", short = 'i')]
    pub input: String,
}

#[derive(Debug, Args)]
pub struct ProveFetchParamsArgs {
    /// Circuit size exponent (typically 10..=24).
    pub k: u8,
}

#[derive(Debug, Args)]
pub struct ProveCircuitInfoArgs {
    /// Path to a ZKIR JSON payload (compactc `circuit-info` input).
    #[arg(long = "ir")]
    pub ir: String,
}

#[derive(Debug, Args)]
pub struct ProveServeArgs {
    /// Bind address (`host:port`). Defaults to `0.0.0.0:6300` —
    /// matches the upstream proof-server image so JS SDK callers and
    /// docker-compose stacks need no port-mapping changes.
    #[arg(long, default_value = "0.0.0.0:6300")]
    pub bind: std::net::SocketAddr,
    /// Override the prover engine's max concurrent slot count.
    #[arg(long)]
    pub max_concurrent: Option<usize>,
    /// Override the request body size limit (bytes). Default 256 MiB
    /// — fits every Midnight-published `ProvingKeyMaterial` blob.
    #[arg(long, default_value_t = moonproof_server::DEFAULT_BODY_LIMIT_BYTES)]
    pub body_limit_bytes: usize,
}

// ---------- dev ----------

#[derive(Debug, Args)]
pub struct DevArgs {
    #[command(subcommand)]
    pub command: DevCommand,
}

#[derive(Debug, Subcommand)]
pub enum DevCommand {
    /// Pull, create, and start the harness containers; wait for ready.
    Start(DevStartArgs),
    /// Stop and remove the harness containers.
    Stop(DevStopArgs),
    /// Report container + health status of every harness service.
    Status(DevStatusArgs),
    /// `stop --volumes` followed by `start` (full chain-state wipe).
    Reset,
    /// Stream container logs.
    Logs(DevLogsArgs),
}

#[derive(Debug, Args)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each bool is an independent clap `--flag`; folding them into an enum would change the CLI"
)]
pub struct DevStartArgs {
    /// Return as soon as containers are up; default behaviour.
    #[arg(long, conflicts_with = "foreground")]
    pub detach: bool,
    /// Stream multiplexed container logs to stdout until interrupted.
    #[arg(long)]
    pub foreground: bool,
    /// Skip the readiness wait (containers may not yet be serving).
    #[arg(long = "no-wait")]
    pub no_wait: bool,
    /// Skip the proof-server docker container. Run `moonproof prove
    /// serve` (in another shell or via the new lib path) instead, or
    /// use `cliProvingProvider` / `localProvingProvider` from
    /// `@moonproof/sdk`. Saves the 2 GiB image pull on first
    /// `dev start` and lets you swap proving backends per session.
    #[arg(long = "no-proof-server")]
    pub no_proof_server: bool,
    /// Ledger generation to bring up: `8` (mainnet's) or `9`
    /// (release-candidate across node, indexer and proof-server).
    /// Defaults to the generation this binary was built against.
    #[arg(long = "ledger")]
    pub ledger: Option<String>,
}

#[derive(Debug, Args)]
pub struct DevStopArgs {
    /// Also remove the chain-state volumes (full wipe).
    #[arg(long)]
    pub volumes: bool,
}

#[derive(Debug, Args)]
pub struct DevStatusArgs {
}

#[derive(Debug, Args)]
pub struct DevLogsArgs {
    /// Service name (node, indexer, proof-server). Omit to multiplex
    /// every service with colour-coded prefixes.
    pub service: Option<String>,
    #[arg(short, long)]
    pub follow: bool,
    /// Number of lines to show from the tail.
    #[arg(long, default_value_t = 100)]
    pub tail: usize,
    /// Only show events emitted within this duration (e.g. `5m`, `1h`).
    #[arg(long, value_parser = parse_humantime)]
    pub since: Option<Duration>,
}

// ---------- wallet ----------

#[derive(Debug, Args)]
pub struct WalletArgs {
    #[command(subcommand)]
    pub command: WalletCommand,
}

#[derive(Debug, Subcommand)]
pub enum WalletCommand {
    /// Generate a fresh BIP39 mnemonic and write an encrypted wallet.
    New(WalletNewArgs),
    /// Import an existing wallet (mnemonic / seed-hex / file / hardware).
    Import(WalletImportArgs),
    /// List wallets on disk.
    List(WalletListArgs),
    /// Show addresses, balances, and lock state for a wallet.
    Show(WalletShowArgs),
    /// Rename a wallet (re-encrypts under the new name's AAD).
    Rename(WalletRenameArgs),
    /// Delete a wallet from disk.
    Delete(WalletDeleteArgs),
    /// Decrypt a wallet and (optionally) cache the unlock in the OS keychain.
    Unlock(WalletUnlockArgs),
    /// Purge a cached unlock from the OS keychain.
    Lock(WalletLockArgs),
    /// Print public keys / addresses for a wallet (no password required).
    ExportPubkeys(WalletExportPubkeysArgs),
    /// Print the configured wallet's bech32 address(es).
    Address(WalletAddressArgs),
    /// Print the configured wallet's balances by token.
    Balance(WalletBalanceArgs),
    /// Build, sign, submit, and wait for a transfer.
    Transfer(WalletTransferArgs),
    /// Register the wallet's NIGHT UTXOs for DUST generation.
    RegisterDust(WalletRegisterDustArgs),
    /// List the wallet's shielded coins (nonce, color, value,
    /// `mt_index`).
    Coins(WalletCoinsArgs),
    /// Manage the project-level [accounts] aliases.
    Account(WalletAccountArgs),
    /// Sync the wallet against the indexer and persist a snapshot to
    /// the disk private-state store. Loads any prior snapshot,
    /// resumes sync, saves the updated snapshot. Other commands
    /// (balance/transfer/deploy/...) re-sync from scratch on every
    /// run; this is the explicit "fetch + persist" path for callers
    /// that want to warm the cache.
    Sync(WalletSyncArgs),
    /// List pending + finalized transactions recorded by prior
    /// submissions in the disk store.
    Pending(WalletPendingArgs),
    /// List transaction-history entries recorded by prior
    /// submissions in the disk store.
    History(WalletHistoryArgs),
    /// Re-encrypt a wallet under a new password.
    RotatePassword(WalletRotatePasswordArgs),
    /// Print the wallet's seed (hex). Requires explicit --confirm.
    /// The seed is unrecoverable secret material — handle with care.
    ExportSeed(WalletExportSeedArgs),
    /// Sign an off-chain message with the wallet's signing key.
    Sign(WalletSignArgs),
    /// Verify an off-chain message signature against a verifying key.
    Verify(WalletVerifyArgs),
    /// Inverse of `register-dust`: free the wallet's NIGHT UTXO
    /// registration so it stops generating DUST.
    DeregisterDust(WalletDeregisterDustArgs),
    /// Set the active default wallet for subsequent commands.
    /// Writes `[wallet] default_wallet` to the user-scope config so
    /// every later `--wallet`-defaulting command picks the chosen
    /// wallet without re-typing it.
    Use(WalletUseArgs),
    /// Re-encrypt a wallet under the current default KDF parameters.
    Migrate(WalletNameArgs),
    /// Validate the wallet file's on-disk format integrity without
    /// decrypting it.
    VerifyFile(WalletNameArgs),
    /// Print the wallet file path on disk.
    Path(WalletNameArgs),
    /// Run the HTTP wallet host: keeps this wallet continuously
    /// synced and exposes balance / transfer / sign endpoints to
    /// local web services.
    Serve(WalletServeArgs),
}

#[derive(Debug, Args)]
#[command(long_about = "Run the HTTP wallet host.\n\n\
                  Keeps the wallet continuously synced in the background and exposes\n\
                  it as a JSON API (balance, transfer, register-dust, off-chain sign)\n\
                  for web services. Binds loopback by default — the API can move\n\
                  funds, so pass --bind explicitly to expose it further, and set\n\
                  --token (or MOONPROOF_WALLET_SERVER_TOKEN) to require a bearer token.\n\n\
                  Headless usage: set MOONPROOF_WALLET_PASSWORD=<pwd> to skip the\n\
                  password prompt.")]
pub struct WalletServeArgs {
    /// Wallet name; defaults to `[wallet] default_wallet`.
    #[arg(long = "wallet")]
    pub keystore: Option<String>,
    /// Network preset name from `[networks.<name>]`. Defaults to
    /// `default_network`.
    #[arg(long)]
    pub network: Option<String>,
    /// Bind address (`host:port`).
    #[arg(long, default_value = "127.0.0.1:6310")]
    pub bind: std::net::SocketAddr,
    /// Require `Authorization: Bearer <token>` on every route. Also
    /// settable via `MOONPROOF_WALLET_SERVER_TOKEN`.
    #[arg(long)]
    pub token: Option<String>,
    /// Interval between background delta-sync rounds.
    #[arg(long, value_parser = parse_humantime, default_value = "3s")]
    pub sync_interval: Duration,
}

/// A single positional wallet name — used by the file-level wallet
/// operations (`migrate`, `verify-file`, `path`).
#[derive(Debug, Args)]
pub struct WalletNameArgs {
    pub name: String,
}

#[derive(Debug, Args)]
pub struct WalletUseArgs {
    /// Wallet name to mark as default. Must already exist on disk
    /// (created via `wallet new` / `wallet import`).
    pub name: String,
    /// Write to project-scope config instead of the user-scope config.
    #[arg(long, value_enum, default_value_t = Scope::User)]
    pub scope: Scope,
}

#[derive(Debug, Args)]
pub struct WalletRotatePasswordArgs {
    pub name: String,
}

#[derive(Debug, Args)]
pub struct WalletExportSeedArgs {
    pub name: String,
    /// Required acknowledgement that the operator understands the seed
    /// is sensitive material. Without this flag the command refuses.
    #[arg(long)]
    pub confirm: bool,
}

#[derive(Debug, Args)]
pub struct WalletSignArgs {
    /// The message to sign. Interpretation depends on `--encoding`.
    pub message: String,
    /// `text` (default): sign the UTF-8 bytes verbatim.
    /// `hex` / `base64`: decode first.
    /// `file`: treat `<message>` as a path; sign its raw bytes.
    #[arg(long, value_enum, default_value_t = SignEncoding::Text)]
    pub encoding: SignEncoding,
    #[arg(long = "wallet")]
    pub keystore: Option<String>,
}

#[derive(Debug, Args)]
pub struct WalletVerifyArgs {
    /// The signed message. Interpretation depends on `--encoding`.
    pub message: String,
    /// Hex-encoded signature produced by `wallet sign`.
    #[arg(long)]
    pub signature: String,
    /// Hex-encoded verifying key.
    #[arg(long = "verifying-key")]
    pub verifying_key: String,
    #[arg(long, value_enum, default_value_t = SignEncoding::Text)]
    pub encoding: SignEncoding,
    /// Signature scheme, as `wallet sign` reports it:
    /// `schnorr_bip340` (default) or `ecdsa_secp256k1_sha256`.
    #[arg(long)]
    pub scheme: Option<String>,
}

#[derive(Debug, Args)]
pub struct WalletDeregisterDustArgs {
    #[arg(long = "wallet")]
    pub keystore: Option<String>,

    /// Return as soon as the deregistration tx lands without polling
    /// the indexer for the spent-flag to clear.
    #[arg(long = "no-wait")]
    pub no_wait: bool,
}

#[derive(Debug, Default, Clone, Copy, ValueEnum)]
#[value(rename_all = "kebab-case")]
pub enum SignEncoding {
    #[default]
    Text,
    Hex,
    Base64,
    File,
}

#[derive(Debug, Args)]
pub struct WalletPendingArgs {
    #[arg(long = "wallet")]
    pub keystore: Option<String>,
    #[arg(long)]
    pub network: Option<String>,
    /// Filter to only entries still in flight (no chain result yet).
    #[arg(long)]
    pub only_pending: bool,
}

#[derive(Debug, Args)]
pub struct WalletHistoryArgs {
    #[arg(long = "wallet")]
    pub keystore: Option<String>,
    #[arg(long)]
    pub network: Option<String>,
}

#[derive(Debug, Args)]
pub struct WalletSyncArgs {
    /// Wallet name; defaults to `[wallet] default_wallet`.
    #[arg(long = "wallet")]
    pub keystore: Option<String>,
    /// Network preset name from `[networks.<name>]`. Defaults to
    /// `default_network`.
    #[arg(long)]
    pub network: Option<String>,
    /// Continuously re-sync at `--interval` until interrupted (Ctrl-C).
    /// Without this flag the command runs one sync and exits.
    #[arg(long)]
    pub watch: bool,
    /// Polling interval used by `--watch` (default `30s`).
    #[arg(long, value_parser = parse_humantime, default_value = "30s")]
    pub interval: Duration,
}

/// Headless / scripted callers can supply the encryption password via
/// the `MOONPROOF_WALLET_PASSWORD` environment variable; when set,
/// every wallet-password prompt in the CLI reads from it instead
/// of the TTY. The variable is consumed once per process start so
/// CI logs can't leak it into later subprocesses.
#[derive(Debug, Args)]
#[command(
    long_about = "Generate a fresh BIP39 mnemonic and write an encrypted wallet.\n\n\
                  Headless usage: set MOONPROOF_WALLET_PASSWORD=<pwd> in the env\n\
                  to skip the password prompt."
)]
pub struct WalletNewArgs {
    pub name: String,
    #[arg(long, value_enum, default_value_t = Scope::Project)]
    pub scope: Scope,
    /// BIP39 mnemonic word count (12, 15, 18, 21, 24).
    #[arg(long, default_value_t = 24)]
    pub words: u32,
    /// Echo the generated mnemonic to stdout once after creation.
    #[arg(long = "show-mnemonic")]
    pub show_mnemonic: bool,
    /// Cache the unlocked seed in the OS keychain immediately.
    #[arg(long = "cache-in-keychain")]
    pub cache_in_keychain: bool,
    /// Network preset to encode the displayed addresses for. Defaults
    /// to `default_network` (`moonproof network use <NAME>`).
    /// The wallet itself stores only the seed and works on any
    /// network at sync time — this flag only affects what's printed
    /// at creation.
    #[arg(long = "network")]
    pub network: Option<String>,
}

#[derive(Debug, Args)]
#[command(
    long_about = "Import a wallet from a mnemonic / seed-hex / file / hardware device.\n\n\
                  Headless usage: set MOONPROOF_WALLET_PASSWORD=<pwd> in the env\n\
                  to skip the encryption password prompt."
)]
pub struct WalletImportArgs {
    pub name: String,
    #[arg(long = "from", value_enum, default_value_t = ImportSource::Mnemonic)]
    pub from: ImportSource,
    /// Required when `--from hardware` is passed.
    #[arg(long = "hardware", value_enum, required_if_eq("from", "hardware"))]
    pub hardware: Option<HardwareDevice>,
    /// File path; required when `--from file` is passed.
    #[arg(long = "file", required_if_eq("from", "file"))]
    pub file: Option<PathBuf>,
    #[arg(long, value_enum, default_value_t = Scope::Project)]
    pub scope: Scope,
    #[arg(long = "cache-in-keychain")]
    pub cache_in_keychain: bool,
}

#[derive(Debug, Args)]
pub struct WalletListArgs {
    #[arg(long, value_enum, default_value_t = ScopeQuery::Both)]
    pub scope: ScopeQuery,
    #[arg(long, value_enum, default_value_t = TableJson::Table)]
    pub format: TableJson,
}

#[derive(Debug, Args)]
pub struct WalletShowArgs {
    pub name: String,
    #[arg(long, value_enum, default_value_t = TableJson::Table)]
    pub format: TableJson,
}

#[derive(Debug, Args)]
pub struct WalletRenameArgs {
    pub old: String,
    pub new: String,
}

#[derive(Debug, Args)]
pub struct WalletDeleteArgs {
    pub name: String,
    #[arg(long)]
    pub confirm: bool,
}

#[derive(Debug, Args)]
pub struct WalletUnlockArgs {
    pub name: String,
    #[arg(long = "cache-in-keychain")]
    pub cache_in_keychain: bool,
    /// Override the configured keychain TTL (e.g. `1h`, `30m`, `8h`).
    #[arg(long, value_parser = parse_humantime)]
    pub ttl: Option<Duration>,
}

#[derive(Debug, Args)]
pub struct WalletLockArgs {
    pub name: String,
}

#[derive(Debug, Args)]
pub struct WalletExportPubkeysArgs {
    pub name: String,
    #[arg(long, value_enum, default_value_t = PubkeyFormat::Bech32)]
    pub format: PubkeyFormat,
}

#[derive(Debug, Args)]
pub struct WalletAddressArgs {
    /// Wallet name; defaults to `[wallet] default_wallet` in config.
    #[arg(long = "wallet")]
    pub keystore: Option<String>,
    #[arg(long, value_enum, default_value_t = WalletRole::All)]
    pub role: WalletRole,
}

#[derive(Debug, Args)]
pub struct WalletBalanceArgs {
    #[arg(long = "wallet")]
    pub keystore: Option<String>,
    /// Network preset name from `[networks.<name>]` in config.
    #[arg(long)]
    pub network: Option<String>,
}

#[derive(Debug, Args)]
pub struct WalletTransferArgs {
    /// Recipient bech32 address.
    pub address: String,
    /// Amount in smallest units of the chosen token.
    pub amount: u128,
    /// Token to transfer: `NIGHT`, `dust`, or a hex-encoded token type.
    #[arg(long, default_value = "NIGHT")]
    pub token: String,
    #[arg(long)]
    pub memo: Option<String>,
    /// Submission wait-stage. Defaults to the network-appropriate
    /// stage when omitted: `finalized` for fund-class networks
    /// (mainnet, preprod), `in-block` for everything else.
    #[arg(long, value_enum)]
    pub wait: Option<WaitMode>,
    #[arg(long = "wallet")]
    pub keystore: Option<String>,
}

#[derive(Debug, Args)]
pub struct WalletRegisterDustArgs {
    #[arg(long = "wallet")]
    pub keystore: Option<String>,

    /// Return as soon as the registration tx lands without polling
    /// the indexer for the first DUST accrual. Useful for scripted
    /// flows that drive the wait separately.
    #[arg(long = "no-wait")]
    pub no_wait: bool,
}

#[derive(Debug, Args)]
pub struct WalletCoinsArgs {
    /// Wallet name; defaults to `[wallet] default_wallet`.
    #[arg(long = "wallet")]
    pub keystore: Option<String>,
    /// Restrict to one token color (`NIGHT` or hex `ShieldedTokenType`).
    #[arg(long, default_value = "all")]
    pub token: String,
    /// Network preset name; defaults to `default_network`.
    #[arg(long)]
    pub network: Option<String>,
    /// Include locally-pending spent coins in the listing.
    #[arg(long = "include-spent")]
    pub include_spent: bool,
}

#[derive(Debug, Args)]
pub struct WalletAccountArgs {
    #[command(subcommand)]
    pub command: WalletAccountCommand,
}

#[derive(Debug, Subcommand)]
pub enum WalletAccountCommand {
    /// Add a named test account to [accounts].
    Add(WalletAccountAddArgs),
    /// List configured test accounts (resolved across config layers).
    List(WalletAccountListArgs),
    /// Show one account's source style + resolved address + layer.
    Show(WalletAccountShowArgs),
    /// Remove a test account from the chosen scope.
    Remove(WalletAccountRemoveArgs),
}

#[derive(Debug, Args)]
#[command(group(
    ArgGroup::new("source")
        .required(true)
        .args(["mnemonic", "mnemonic_env", "keystore"]),
))]
pub struct WalletAccountAddArgs {
    pub name: String,
    /// Inline BIP39 mnemonic (committed plain in the TOML — only use
    /// for canonical test vectors).
    #[arg(long)]
    pub mnemonic: Option<String>,
    /// Name of the env var holding the mnemonic at runtime.
    #[arg(long = "mnemonic-env")]
    pub mnemonic_env: Option<String>,
    /// Reference to an existing moonproof-managed wallet.
    #[arg(long = "wallet")]
    pub keystore: Option<String>,
    #[arg(long, value_enum, default_value_t = Scope::Project)]
    pub scope: Scope,
}

#[derive(Debug, Args)]
pub struct WalletAccountListArgs {
    #[arg(long, value_enum, default_value_t = ScopeQuery::Both)]
    pub scope: ScopeQuery,
    /// Print the resolution trace for each account.
    #[arg(long = "show-resolution")]
    pub show_resolution: bool,
}

#[derive(Debug, Args)]
pub struct WalletAccountShowArgs {
    pub name: String,
}

#[derive(Debug, Args)]
pub struct WalletAccountRemoveArgs {
    pub name: String,
    #[arg(long)]
    pub confirm: bool,
    #[arg(long, value_enum, default_value_t = Scope::Project)]
    pub scope: Scope,
}

// ---------- network ----------

#[derive(Debug, Args)]
pub struct NetworkArgs {
    #[command(subcommand)]
    pub command: NetworkCommand,
}

#[derive(Debug, Subcommand)]
pub enum NetworkCommand {
    /// List configured networks across all layers (project, user,
    /// defaults). Marks the active `default_network` with `*`.
    List(NetworkListArgs),
    /// Set the active `default_network` for subsequent commands.
    Use(NetworkUseArgs),
}

#[derive(Debug, Args)]
pub struct NetworkListArgs {}

#[derive(Debug, Args)]
pub struct NetworkUseArgs {
    /// Network preset name. Must be declared in `[networks.<name>]`
    /// (in the project, user, or defaults layer).
    pub name: String,
    /// Write to project-scope config instead of the user-scope config.
    #[arg(long, value_enum, default_value_t = Scope::User)]
    pub scope: Scope,
}

// ---------- faucet ----------

#[derive(Debug, Args)]
#[command(group(
    ArgGroup::new("target")
        .required(true)
        .args(["keystore", "account", "address", "batch"]),
))]
pub struct FaucetArgs {
    /// Fund a moonproof-managed encrypted wallet (NIGHT + auto-DUST on localdev).
    #[arg(long = "wallet")]
    pub keystore: Option<String>,
    /// Fund a single account from `[accounts]` in moonproof.toml (localdev).
    #[arg(long = "account")]
    pub account: Option<String>,
    /// Fund an arbitrary bech32 address.
    #[arg(long = "address")]
    pub address: Option<String>,
    /// Fund the first N accounts from `[accounts]` (localdev, default 3).
    #[arg(long = "batch")]
    pub batch: bool,
    /// Number of accounts to fund when `--batch` is used.
    #[arg(
        long,
        default_value_t = 3,
        conflicts_with_all = ["keystore", "account", "address"],
    )]
    pub count: u32,
    /// Amount in smallest NIGHT units (localdev); defaults to the built-in constant.
    #[arg(long)]
    pub amount: Option<u128>,
    /// Network preset name (defaults to `default_network`). Automatically
    /// uses the local genesis mint on `localdev` and the public testnet faucet
    /// on `preview` / `preprod`.
    #[arg(long)]
    pub network: Option<String>,
    /// Skip polling the indexer for drip arrival (public testnet faucet only).
    #[arg(long = "no-wait")]
    pub no_wait: bool,
    /// Seconds to poll the indexer for drip arrival (public testnet faucet only).
    #[arg(long, default_value_t = 180)]
    pub timeout: u64,
}

// ---------- toolchain ----------

#[derive(Debug, Args)]
pub struct ToolchainArgs {
    #[command(subcommand)]
    pub command: ToolchainCommand,
}

#[derive(Debug, Subcommand)]
pub enum ToolchainCommand {
    /// Install a pinned compactc version, verifying sha256 + signature.
    Install(ToolchainInstallArgs),
    /// List installed compactc versions; highlight the active one.
    List,
    /// Switch the active compactc version.
    #[command(name = "use")]
    Use(ToolchainUseArgs),
    /// Re-verify every installed compactc against its pin.
    Verify,
}

#[derive(Debug, Args)]
// Disable the inherited `-V` / `--version` short-circuit on this
// subcommand: its first positional is itself called `version`, and
// clap rejects the collision otherwise.
#[command(disable_version_flag = true)]
pub struct ToolchainInstallArgs {
    /// compactc version to install, or `latest`. Plain semver (e.g.
    /// `0.31.0`) installs the official upstream compiler — moonproof
    /// lifts its output into runtime-ir.cbor; a `…-runtime-ir.N` tag
    /// installs the runtime-ir fork. Defaults to the latest upstream
    /// release (or the pinned fork version with `--source fork`).
    #[arg(default_value = "")]
    pub version: String,
    /// Force the release source, overriding the version-based guess:
    /// `upstream` (midnightntwrk/compact) or `fork`
    /// (salamaashoush/compact, the runtime-ir build).
    #[arg(long, value_enum)]
    pub source: Option<ToolchainSource>,
    /// Override release discovery — point at any `.zip` or `.tar.gz`
    /// that unpacks to a `compactc` binary.
    #[arg(long = "from-url")]
    pub from_url: Option<String>,
    /// Reinstall even if the version is already present (wipes the
    /// existing install dir first).
    #[arg(long)]
    pub force: bool,
}

/// Which compactc release line to install.
#[derive(Debug, Clone, Copy, clap::ValueEnum)]
pub enum ToolchainSource {
    /// Official Midnight compiler (`midnightntwrk/compact`).
    Upstream,
    /// runtime-ir fork (`salamaashoush/compact`).
    Fork,
}

#[derive(Debug, Args)]
#[command(disable_version_flag = true)]
pub struct ToolchainUseArgs {
    pub version: String,
}

// ---------- doctor ----------

#[derive(Debug, Args)]
pub struct DoctorArgs {
    /// Run a focused deep-dive on a specific subsystem.
    #[arg(long = "deep", value_enum)]
    pub deep: Option<DoctorArea>,
    /// Exit non-zero if any check is yellow (warning).
    #[arg(long = "fail-on-warn")]
    pub fail_on_warn: bool,
}

// ---------- config ----------

#[derive(Debug, Args)]
pub struct ConfigArgs {
    #[command(subcommand)]
    pub command: ConfigCommand,
}

#[derive(Debug, Subcommand)]
pub enum ConfigCommand {
    /// Print the resolved value + source layer for one key.
    Get(ConfigGetArgs),
    /// Write a value to the chosen scope.
    Set(ConfigSetArgs),
    /// Remove a key from the chosen scope.
    Unset(ConfigUnsetArgs),
    /// Print every resolved value with its source.
    List(ConfigListArgs),
    /// Print the path of one or every config layer.
    Path(ConfigPathArgs),
    /// Open `$EDITOR` on the chosen scope's config file.
    Edit(ConfigEditArgs),
}

#[derive(Debug, Args)]
pub struct ConfigGetArgs {
    pub key: String,
    #[arg(long, value_enum)]
    pub scope: Option<Scope>,
}

#[derive(Debug, Args)]
pub struct ConfigSetArgs {
    pub key: String,
    pub value: String,
    #[arg(long, value_enum, default_value_t = Scope::Project)]
    pub scope: Scope,
}

#[derive(Debug, Args)]
pub struct ConfigUnsetArgs {
    pub key: String,
    #[arg(long, value_enum, default_value_t = Scope::Project)]
    pub scope: Scope,
}

#[derive(Debug, Args)]
pub struct ConfigListArgs {
    #[arg(long, value_enum, default_value_t = ConfigFormat::Table)]
    pub format: ConfigFormat,
}

#[derive(Debug, Args)]
pub struct ConfigPathArgs {
    #[arg(long, value_enum, default_value_t = ConfigPathScope::Effective)]
    pub scope: ConfigPathScope,
}

#[derive(Debug, Args)]
pub struct ConfigEditArgs {
    #[arg(long, value_enum, default_value_t = Scope::Project)]
    pub scope: Scope,
}

// ---------- completions ----------

#[derive(Debug, Args)]
pub struct CompletionsArgs {
    /// Target shell.
    #[arg(value_enum)]
    pub shell: clap_complete::Shell,
}

// ---------- version ----------

#[derive(Debug, Args)]
// Verbosity is taken from the inherited global `-v` count rather than
// a per-subcommand flag — the global `--verbose` would otherwise
// collide with a same-named bool here.
pub struct VersionArgs {}

// ---------- helpers ----------

fn parse_humantime(s: &str) -> Result<Duration, String> {
    parse_duration(s)
}

/// `key=value` clap parser used by `--field`, `--entry`, `--witness`.
/// Empty values are allowed (e.g. `--entry alice=` for `Set<T>`).
fn parse_kv(s: &str) -> Result<(String, String), String> {
    let (k, v) = s
        .split_once('=')
        .ok_or_else(|| format!("expected `key=value`, got `{s}`"))?;
    Ok((k.to_owned(), v.to_owned()))
}

/// Tiny duration parser covering the suffixes the CLI accepts
/// (`s`, `m`, `h`, `d`). Avoids pulling in `humantime` for one parser.
fn parse_duration(s: &str) -> Result<Duration, String> {
    let s = s.trim();
    if s.is_empty() {
        return Err("duration is empty".to_owned());
    }
    let (num_part, unit_part) =
        s.split_at(s.find(|c: char| !c.is_ascii_digit()).unwrap_or(s.len()));
    if num_part.is_empty() {
        return Err(format!("duration `{s}` is missing a numeric part"));
    }
    let n: u64 = num_part
        .parse()
        .map_err(|e| format!("duration `{s}` numeric parse failed: {e}"))?;
    if unit_part == "ms" {
        return Ok(Duration::from_millis(n));
    }
    let secs = match unit_part {
        "s" | "" => n,
        "m" => n.checked_mul(60).ok_or("duration overflow")?,
        "h" => n.checked_mul(3600).ok_or("duration overflow")?,
        "d" => n.checked_mul(86_400).ok_or("duration overflow")?,
        other => {
            return Err(format!(
                "unknown duration unit `{other}` in `{s}` (use s/m/h/d)"
            ))
        }
    };
    Ok(Duration::from_secs(secs))
}

#[derive(Debug, Args)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each bool is an independent clap `--flag`"
)]
pub struct ProfileArgs {
    /// Contract name(s) from `[contracts.*]` to profile (defaults to all).
    #[arg(long = "contract", short = 'c')]
    pub contracts: Vec<String>,
    /// Profile a standalone compiled contract output directory instead of reading `moonproof.toml`.
    #[arg(long, conflicts_with = "contracts")]
    pub dir: Option<PathBuf>,
    /// Path to the profile baseline file to write or compare against.
    #[arg(long, default_value = ".moonproof-profile")]
    pub file: PathBuf,
    /// Include per-opcode ZKIR instruction histograms from `.zkir` JSON files.
    #[arg(long)]
    pub opcodes: bool,
    /// Price against live network `LedgerParameters` fetched from the network's indexer
    /// instead of deterministic offline `INITIAL_PARAMETERS`.
    #[arg(long)]
    pub network: Option<String>,
    /// Optional tighter per-transaction byte cap for incremental-deploy planning.
    #[arg(long = "max-tx-bytes")]
    pub max_tx_bytes: Option<usize>,
    /// Compare the current build against the committed profile baseline without overwriting it.
    #[arg(long, conflicts_with = "check")]
    pub diff: bool,
    /// CI regression gate: compare against the profile baseline and exit non-zero on regressions.
    #[arg(long)]
    pub check: bool,
    /// Maximum allowed circuit row growth percentage for `--check` (default: `0`).
    #[arg(long = "max-row-growth-pct", default_value_t = 0.0)]
    pub max_row_growth_pct: f64,
    /// Maximum allowed deploy DUST fee growth percentage for `--check` (unlimited if omitted).
    #[arg(long = "max-dust-growth-pct")]
    pub max_dust_growth_pct: Option<f64>,
    /// Allow Halo2 `k` increases under `--check`.
    #[arg(long = "allow-k-increase")]
    pub allow_k_increase: bool,
    /// Allow deploy transaction / maintenance pass increases under `--check`.
    #[arg(long = "allow-pass-increase")]
    pub allow_pass_increase: bool,
}

/// Output format for `moonproof audit`.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, ValueEnum)]
#[value(rename_all = "lowercase")]
pub enum AuditFormat {
    #[default]
    Human,
    Json,
    Sarif,
}

/// Minimum severity threshold causing `moonproof audit` to exit non-zero.
#[derive(Copy, Clone, Debug, PartialEq, Eq, ValueEnum)]
#[value(rename_all = "lowercase")]
pub enum AuditFailOn {
    High,
    Medium,
    Low,
    None,
}

#[derive(Debug, Args)]
pub struct CheckArgs {
    /// Skip static privacy auditing (validate config and contract graph only).
    #[arg(long = "no-audit")]
    pub no_audit: bool,
    /// Minimum privacy finding severity that fails the check
    /// (`high`, `medium`, `low`, `none`). Defaults to `[audit] fail_on` or `high`.
    #[arg(long = "fail-on", value_enum)]
    pub fail_on: Option<AuditFailOn>,
    /// Also treat exported circuit arguments as taint sources during privacy auditing.
    #[arg(long = "taint-args")]
    pub taint_args: bool,
}

#[derive(Debug, Args)]
pub struct FmtArgs {
    /// Compact `.compact` files or directories to format (defaults to project contracts).
    pub paths: Vec<PathBuf>,
    /// Check formatting without modifying files (exits non-zero if any file would change).
    #[arg(long)]
    pub check: bool,
    /// Print a line-level diff for any file that differs from canonical formatting.
    #[arg(long)]
    pub diff: bool,
    /// Target line length forwarded to `format-compact --line-length` (default: 100).
    #[arg(long = "line-length")]
    pub line_length: Option<u32>,
    /// Read Compact source from stdin and print formatted output to stdout.
    #[arg(long, conflicts_with = "paths")]
    pub stdin: bool,
}

#[derive(Debug, Args)]
pub struct FixupArgs {
    /// Compact `.compact` files or directories to migrate (defaults to project contracts).
    pub paths: Vec<PathBuf>,
    /// Check whether migration changes are needed without modifying files.
    #[arg(long)]
    pub check: bool,
    /// Print a line-level diff for any file that would be updated.
    #[arg(long)]
    pub diff: bool,
    /// Forward `--update-Uint-ranges` to `fixup-compact`.
    #[arg(long = "update-uint-ranges")]
    pub update_uint_ranges: bool,
    /// Target line length forwarded to `fixup-compact --line-length` (default: 100).
    #[arg(long = "line-length")]
    pub line_length: Option<u32>,
}

#[derive(Debug, Args)]
pub struct LspArgs {}

#[derive(Debug, Args)]
pub struct McpArgs {
    /// Workspace root directory (defaults to current working directory).
    #[arg(long)]
    pub workspace: Option<PathBuf>,
}

#[derive(Debug, Args)]
pub struct AgentArgs {
    #[command(subcommand)]
    pub command: AgentCommand,
}

#[derive(Debug, Subcommand)]
pub enum AgentCommand {
    /// Generate AGENTS.md, .mcp.json, and progressive-disclosure Compact Agent Skills.
    Init(AgentInitArgs),
}

#[derive(Debug, Args)]
#[allow(clippy::struct_excessive_bools)]
pub struct AgentInitArgs {
    /// Target project directory (defaults to current working directory).
    #[arg(long)]
    pub dir: Option<PathBuf>,
    /// Overwrite existing files (`AGENTS.md`, skills, rules) instead of skipping.
    #[arg(long)]
    pub force: bool,
    /// Skip creating/updating `.mcp.json`.
    #[arg(long)]
    pub no_mcp: bool,
    /// Skip generating `.agents/skills/*/SKILL.md`.
    #[arg(long)]
    pub no_skills: bool,
    /// Also generate `CLAUDE.md` alongside `AGENTS.md`.
    #[arg(long)]
    pub claude: bool,
    /// Also generate `.cursor/rules/compact.mdc` for Cursor.
    #[arg(long)]
    pub cursor: bool,
}

#[derive(Debug, Args)]
pub struct AuditArgs {
    /// Contract name(s) from `[contracts.*]` to audit (defaults to all).
    #[arg(long = "contract", short = 'c')]
    pub contracts: Vec<String>,
    /// Audit a standalone compiled contract directory (supports both
    /// `runtime-ir.cbor` and stock `contract/index.js` via the lifter).
    #[arg(long, conflicts_with = "contracts")]
    pub dir: Option<PathBuf>,
    /// Output format (`human`, `json`, or `sarif`).
    #[arg(long, value_enum, default_value_t = AuditFormat::Human)]
    pub format: AuditFormat,
    /// Write the rendered report to a file in addition to stdout.
    #[arg(long, short = 'o')]
    pub out: Option<PathBuf>,
    /// Fail with non-zero exit code on findings at or above this severity
    /// (`high`, `medium`, `low`, `none`). Defaults to `[audit] fail_on` or `high`.
    #[arg(long = "fail-on", value_enum)]
    pub fail_on: Option<AuditFailOn>,
    /// Also treat exported circuit arguments as private taint sources (`arg:<name>`).
    #[arg(long = "taint-args")]
    pub taint_args: bool,
    /// Allowlist pattern suppressing an expected disclosure (repeatable;
    /// merged with `[audit] allow` in `moonproof.toml`).
    #[arg(long = "allow")]
    pub allow: Vec<String>,
    /// Force lifting from stock `contract/index.js` even if `runtime-ir.cbor` exists.
    #[arg(long = "ir-source", value_enum)]
    pub ir_source: Option<IrSource>,
}

#[derive(Debug, Args)]
pub struct PkgArgs {
    #[command(subcommand)]
    pub command: PkgCommand,
}

#[allow(clippy::large_enum_variant)]
#[derive(Debug, Subcommand)]
pub enum PkgCommand {
    /// Resolve and materialize all `[dependencies]` into `.moonproof/deps/` and update `moonproof.lock`.
    Install(PkgInstallArgs),
    /// Add a Compact library dependency to `moonproof.toml` and install it.
    Add(PkgAddArgs),
    /// Remove a Compact library dependency from `moonproof.toml`, `moonproof.lock`, and `.moonproof/deps/`.
    Remove(PkgRemoveArgs),
    /// List declared and installed Compact library dependencies.
    List(PkgListArgs),
    /// Verify `.moonproof/deps/` integrity against `moonproof.lock` SHA-256 digests offline.
    Verify(PkgVerifyArgs),
    /// Print the resolved `COMPACT_PATH` for scripts, editors, and `format-compact`.
    Path(PkgPathArgs),
}

#[derive(Debug, Args)]
pub struct PkgInstallArgs {
    /// Fail if `moonproof.lock` is missing, out of date, or content hashes diverge.
    #[arg(long)]
    pub locked: bool,
}

#[derive(Debug, Args)]
#[command(disable_version_flag = true)]
pub struct PkgAddArgs {
    /// Package import namespace under `.moonproof/deps/` (e.g. `openzeppelin`).
    pub name: String,
    /// Local path dependency (relative to project root).
    #[arg(long, conflicts_with_all = ["git", "npm"])]
    pub path: Option<String>,
    /// Git repository URL (`https://...`, `ssh://...`, `file://...`).
    #[arg(long, conflicts_with_all = ["path", "npm"])]
    pub git: Option<String>,
    /// Git tag to pin (for `--git`).
    #[arg(long, requires = "git", conflicts_with_all = ["branch", "rev"])]
    pub tag: Option<String>,
    /// Git branch to track (for `--git`).
    #[arg(long, requires = "git", conflicts_with_all = ["tag", "rev"])]
    pub branch: Option<String>,
    /// Exact git commit SHA (for `--git`).
    #[arg(long, requires = "git", conflicts_with_all = ["tag", "branch"])]
    pub rev: Option<String>,
    /// npm package name (e.g. `@openzeppelin/compact-contracts`), fetched without Node.js.
    #[arg(long, conflicts_with_all = ["path", "git"], requires = "version")]
    pub npm: Option<String>,
    /// Exact npm package version (for `--npm`).
    #[arg(long, requires = "npm")]
    pub version: Option<String>,
    /// Custom npm registry base URL (defaults to `https://registry.npmjs.org`).
    #[arg(long, requires = "npm")]
    pub registry: Option<String>,
    /// Subdirectory within the package containing the `.compact` root (e.g. `contracts/src`).
    #[arg(long)]
    pub subdir: Option<String>,
}

#[derive(Debug, Args)]
pub struct PkgRemoveArgs {
    /// Package name to remove from `[dependencies]`.
    pub name: String,
}

#[derive(Debug, Args)]
pub struct PkgListArgs {
}

#[derive(Debug, Args)]
pub struct PkgVerifyArgs {
}

#[derive(Debug, Args)]
pub struct PkgPathArgs {
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;

    #[test]
    fn cli_tree_is_well_formed() {
        Cli::command().debug_assert();
    }

    #[test]
    fn parses_dev_start() {
        let cli = Cli::try_parse_from(["moonproof", "dev", "start", "--detach"]).unwrap();
        let Command::Dev(DevArgs {
            command: DevCommand::Start(args),
        }) = cli.command
        else {
            panic!("expected dev start");
        };
        assert!(args.detach);
        assert!(!args.foreground);
        assert!(!args.no_wait);
    }

    #[test]
    fn dev_start_rejects_detach_and_foreground_together() {
        let r = Cli::try_parse_from(["moonproof", "dev", "start", "--detach", "--foreground"]);
        assert!(r.is_err(), "clap should refuse mutually-exclusive flags");
    }

    #[test]
    fn faucet_requires_exactly_one_mode() {
        // None of the four mode flags → error.
        assert!(Cli::try_parse_from(["moonproof", "faucet"]).is_err());
        // Two mode flags → error.
        assert!(
            Cli::try_parse_from(["moonproof", "faucet", "--wallet", "dev", "--batch"]).is_err()
        );
        // Exactly one → ok.
        let cli = Cli::try_parse_from(["moonproof", "faucet", "--wallet", "dev"]).unwrap();
        let Command::Faucet(args) = cli.command else {
            panic!()
        };
        assert_eq!(args.keystore.as_deref(), Some("dev"));
        assert!(!args.batch);
    }

    #[test]
    fn faucet_count_requires_batch() {
        // --count without --batch is rejected (clap `requires`).
        assert!(
            Cli::try_parse_from(["moonproof", "faucet", "--address", "x", "--count", "5"]).is_err()
        );
        let cli = Cli::try_parse_from(["moonproof", "faucet", "--batch", "--count", "5"]).unwrap();
        let Command::Faucet(args) = cli.command else {
            panic!()
        };
        assert!(args.batch);
        assert_eq!(args.count, 5);
    }

    #[test]
    fn wallet_account_add_requires_one_source() {
        assert!(Cli::try_parse_from(["moonproof", "wallet", "account", "add", "alice"]).is_err());
        let cli = Cli::try_parse_from([
            "moonproof",
            "wallet",
            "account",
            "add",
            "alice",
            "--mnemonic",
            "abandon ... art",
        ])
        .unwrap();
        let Command::Wallet(WalletArgs {
            command:
                WalletCommand::Account(WalletAccountArgs {
                    command: WalletAccountCommand::Add(args),
                }),
        }) = cli.command
        else {
            panic!()
        };
        assert_eq!(args.name, "alice");
        assert_eq!(args.mnemonic.as_deref(), Some("abandon ... art"));
    }

    #[test]
    fn tx_submit_parses_with_default_and_proven_stage() {
        let cli = Cli::try_parse_from(["moonproof", "tx", "submit", "--file", "tx.bin"]).unwrap();
        let Command::Tx(TxArgs {
            command: TxCommand::Submit(args),
        }) = cli.command
        else {
            panic!()
        };
        assert_eq!(args.file.as_deref(), Some("tx.bin"));
        assert_eq!(args.stage, SubmitStage::Finalized);
        assert!(args.keystore.is_none());
        assert!(!cli.json);

        let cli = Cli::try_parse_from([
            "moonproof",
            "tx",
            "submit",
            "--file",
            "pt.bin",
            "--stage",
            "proven",
            "--wallet",
            "submitter",
            "--json",
        ])
        .unwrap();
        let Command::Tx(TxArgs {
            command: TxCommand::Submit(args),
        }) = cli.command
        else {
            panic!()
        };
        assert_eq!(args.file.as_deref(), Some("pt.bin"));
        assert_eq!(args.stage, SubmitStage::Proven);
        assert_eq!(args.keystore.as_deref(), Some("submitter"));
        assert!(cli.json);
    }

    #[test]
    fn dev_start_no_proof_server_flag_parses() {
        let cli =
            Cli::try_parse_from(["moonproof", "dev", "start", "--detach", "--no-proof-server"])
                .unwrap();
        let Command::Dev(DevArgs {
            command: DevCommand::Start(args),
        }) = cli.command
        else {
            panic!()
        };
        assert!(args.no_proof_server);
        assert!(args.detach);

        // Default: flag absent.
        let cli = Cli::try_parse_from(["moonproof", "dev", "start"]).unwrap();
        let Command::Dev(DevArgs {
            command: DevCommand::Start(args),
        }) = cli.command
        else {
            panic!()
        };
        assert!(!args.no_proof_server);
    }

    #[test]
    fn contract_call_emit_and_no_submit_flags_parse() {
        let cli = Cli::try_parse_from([
            "moonproof",
            "contract",
            "call",
            "counter",
            "increment",
            "--emit-unproven-tx",
            "ut.bin",
            "--emit-proven-tx",
            "pt.bin",
            "--emit-tx",
            "t.bin",
            "--no-submit",
        ])
        .unwrap();
        let Command::Contract(ContractArgs {
            command: ContractCommand::Call(args),
        }) = cli.command
        else {
            panic!()
        };
        assert_eq!(args.name, "counter");
        assert_eq!(args.circuit, "increment");
        assert!(args.no_submit);
        assert_eq!(
            args.emit_unproven_tx.as_ref().unwrap().to_str(),
            Some("ut.bin")
        );
        assert_eq!(
            args.emit_proven_tx.as_ref().unwrap().to_str(),
            Some("pt.bin")
        );
        assert_eq!(args.emit_tx.as_ref().unwrap().to_str(), Some("t.bin"));

        // Default: all flags absent.
        let cli =
            Cli::try_parse_from(["moonproof", "contract", "call", "counter", "increment"]).unwrap();
        let Command::Contract(ContractArgs {
            command: ContractCommand::Call(args),
        }) = cli.command
        else {
            panic!()
        };
        assert!(!args.no_submit);
        assert!(args.emit_unproven_tx.is_none());
        assert!(args.emit_proven_tx.is_none());
        assert!(args.emit_tx.is_none());
    }

    #[test]
    fn prove_subcommands_parse() {
        // version / health / versions take no args.
        let cli = Cli::try_parse_from(["moonproof", "prove", "version"]).unwrap();
        assert!(matches!(
            cli.command,
            Command::Prove(ProveArgs {
                command: ProveCommand::Version
            })
        ));
        let cli = Cli::try_parse_from(["moonproof", "prove", "health"]).unwrap();
        assert!(matches!(
            cli.command,
            Command::Prove(ProveArgs {
                command: ProveCommand::Health
            })
        ));
        let cli = Cli::try_parse_from(["moonproof", "prove", "versions"]).unwrap();
        assert!(matches!(
            cli.command,
            Command::Prove(ProveArgs {
                command: ProveCommand::Versions
            })
        ));
    }

    #[test]
    fn prove_fetch_params_parses() {
        // fetch-params <k>
        let cli = Cli::try_parse_from(["moonproof", "prove", "fetch-params", "12"]).unwrap();
        let Command::Prove(ProveArgs {
            command: ProveCommand::FetchParams(args),
        }) = cli.command
        else {
            panic!()
        };
        assert_eq!(args.k, 12);
    }

    #[test]
    fn prove_preimage_parses_all_flags() {
        // preimage with all flags
        let cli = Cli::try_parse_from([
            "moonproof",
            "prove",
            "preimage",
            "--in",
            "preimage.bin",
            "--keys",
            "pkm.bin",
            "--binding-input",
            "0x1234",
            "--out",
            "proof.bin",
            "--concurrency",
            "4",
        ])
        .unwrap();
        let Command::Prove(ProveArgs {
            command: ProveCommand::Preimage(args),
        }) = cli.command
        else {
            panic!()
        };
        assert_eq!(args.input.as_deref(), Some("preimage.bin"));
        assert!(args.wire.is_none());
        assert_eq!(args.keys.as_deref(), Some("pkm.bin"));
        assert_eq!(args.binding_input.as_deref(), Some("0x1234"));
        assert_eq!(args.output, "proof.bin");
        assert_eq!(args.concurrency, Some(4));
    }

    #[test]
    fn prove_serve_parses_defaults_and_overrides() {
        // serve defaults
        let cli = Cli::try_parse_from(["moonproof", "prove", "serve"]).unwrap();
        let Command::Prove(ProveArgs {
            command: ProveCommand::Serve(args),
        }) = cli.command
        else {
            panic!()
        };
        assert_eq!(args.bind.port(), 6300);
        assert_eq!(args.bind.ip().to_string(), "0.0.0.0");
        assert!(args.max_concurrent.is_none());

        // serve override
        let cli = Cli::try_parse_from([
            "moonproof",
            "prove",
            "serve",
            "--bind",
            "127.0.0.1:6400",
            "--max-concurrent",
            "2",
        ])
        .unwrap();
        let Command::Prove(ProveArgs {
            command: ProveCommand::Serve(args),
        }) = cli.command
        else {
            panic!()
        };
        assert_eq!(args.bind.port(), 6400);
        assert_eq!(args.max_concurrent, Some(2));
    }

    #[test]
    fn prove_preimage_input_modes_are_exclusive() {
        // wire mode mutual-exclusion: --wire alone parses
        let cli = Cli::try_parse_from([
            "moonproof",
            "prove",
            "preimage",
            "--wire",
            "tuple.bin",
            "--out",
            "proof.bin",
        ])
        .unwrap();
        let Command::Prove(ProveArgs {
            command: ProveCommand::Preimage(args),
        }) = cli.command
        else {
            panic!()
        };
        assert!(args.input.is_none());
        assert_eq!(args.wire.as_deref(), Some("tuple.bin"));

        // wire conflicts with --in
        assert!(Cli::try_parse_from([
            "moonproof",
            "prove",
            "preimage",
            "--wire",
            "tuple.bin",
            "--in",
            "p.bin"
        ])
        .is_err());

        // requires one of the two input modes
        assert!(Cli::try_parse_from(["moonproof", "prove", "preimage", "--out", "x.bin"]).is_err());
    }

    #[test]
    fn wallet_rotate_password_parses() {
        let cli =
            Cli::try_parse_from(["moonproof", "wallet", "rotate-password", "tester"]).unwrap();
        let Command::Wallet(WalletArgs {
            command: WalletCommand::RotatePassword(args),
        }) = cli.command
        else {
            panic!()
        };
        assert_eq!(args.name, "tester");
    }

    #[test]
    fn wallet_export_seed_requires_confirm() {
        let cli = Cli::try_parse_from(["moonproof", "wallet", "export-seed", "tester"]).unwrap();
        let Command::Wallet(WalletArgs {
            command: WalletCommand::ExportSeed(args),
        }) = cli.command
        else {
            panic!()
        };
        assert!(!args.confirm, "default confirm = false");

        let cli =
            Cli::try_parse_from(["moonproof", "wallet", "export-seed", "tester", "--confirm"])
                .unwrap();
        let Command::Wallet(WalletArgs {
            command: WalletCommand::ExportSeed(args),
        }) = cli.command
        else {
            panic!()
        };
        assert!(args.confirm);
    }

    #[test]
    fn wallet_sign_and_verify_round_trip_args() {
        let cli = Cli::try_parse_from([
            "moonproof",
            "wallet",
            "sign",
            "hello",
            "--encoding",
            "text",
            "--wallet",
            "tester",
            "--json",
        ])
        .unwrap();
        let Command::Wallet(WalletArgs {
            command: WalletCommand::Sign(args),
        }) = cli.command
        else {
            panic!()
        };
        assert_eq!(args.message, "hello");
        assert_eq!(args.keystore.as_deref(), Some("tester"));
        assert!(cli.json);
        assert!(matches!(args.encoding, SignEncoding::Text));

        let cli = Cli::try_parse_from([
            "moonproof",
            "wallet",
            "verify",
            "hello",
            "--signature",
            "deadbeef",
            "--verifying-key",
            "cafe",
        ])
        .unwrap();
        let Command::Wallet(WalletArgs {
            command: WalletCommand::Verify(args),
        }) = cli.command
        else {
            panic!()
        };
        assert_eq!(args.message, "hello");
        assert_eq!(args.signature, "deadbeef");
        assert_eq!(args.verifying_key, "cafe");
    }

    #[test]
    fn wallet_deregister_dust_parses() {
        let cli = Cli::try_parse_from(["moonproof", "wallet", "deregister-dust"]).unwrap();
        let Command::Wallet(WalletArgs {
            command: WalletCommand::DeregisterDust(args),
        }) = cli.command
        else {
            panic!()
        };
        assert!(args.keystore.is_none());
    }

    #[test]
    fn wallet_sync_watch_flag_parses() {
        let cli = Cli::try_parse_from([
            "moonproof",
            "wallet",
            "sync",
            "--watch",
            "--interval",
            "10s",
        ])
        .unwrap();
        let Command::Wallet(WalletArgs {
            command: WalletCommand::Sync(args),
        }) = cli.command
        else {
            panic!()
        };
        assert!(args.watch);
        assert_eq!(args.interval, std::time::Duration::from_secs(10));
    }

    #[test]
    fn toolchain_use_subcommand_resolves() {
        let cli = Cli::try_parse_from(["moonproof", "toolchain", "use", "0.30.0"]).unwrap();
        let Command::Toolchain(ToolchainArgs {
            command: ToolchainCommand::Use(args),
        }) = cli.command
        else {
            panic!()
        };
        assert_eq!(args.version, "0.30.0");
    }

    #[test]
    fn completions_accepts_every_supported_shell() {
        for shell in ["bash", "zsh", "fish", "powershell", "elvish"] {
            let cli = Cli::try_parse_from(["moonproof", "completions", shell])
                .unwrap_or_else(|e| panic!("shell {shell}: {e}"));
            assert!(matches!(cli.command, Command::Completions(_)));
        }
    }

    #[test]
    fn wallet_flag_is_wallet_only() {
        // `--wallet` is the single canonical flag.
        let cli =
            Cli::try_parse_from(["moonproof", "wallet", "balance", "--wallet", "alice"]).unwrap();
        let Command::Wallet(WalletArgs {
            command: WalletCommand::Balance(args),
        }) = cli.command
        else {
            panic!()
        };
        assert_eq!(args.keystore.as_deref(), Some("alice"));

        // The old `--keystore` alias was removed — only `--wallet` parses.
        assert!(
            Cli::try_parse_from(["moonproof", "wallet", "balance", "--keystore", "alice"]).is_err()
        );
    }

    #[test]
    fn wallet_use_parses_with_default_user_scope() {
        let cli = Cli::try_parse_from(["moonproof", "wallet", "use", "alice"]).unwrap();
        let Command::Wallet(WalletArgs {
            command: WalletCommand::Use(args),
        }) = cli.command
        else {
            panic!()
        };
        assert_eq!(args.name, "alice");
        assert!(matches!(args.scope, Scope::User));
    }

    #[test]
    fn wallet_use_accepts_project_scope_override() {
        let cli =
            Cli::try_parse_from(["moonproof", "wallet", "use", "alice", "--scope", "project"])
                .unwrap();
        let Command::Wallet(WalletArgs {
            command: WalletCommand::Use(args),
        }) = cli.command
        else {
            panic!()
        };
        assert!(matches!(args.scope, Scope::Project));
    }

    #[test]
    fn network_use_parses_with_default_user_scope() {
        let cli = Cli::try_parse_from(["moonproof", "network", "use", "testnet"]).unwrap();
        let Command::Network(NetworkArgs {
            command: NetworkCommand::Use(args),
        }) = cli.command
        else {
            panic!()
        };
        assert_eq!(args.name, "testnet");
        assert!(matches!(args.scope, Scope::User));
    }

    #[test]
    fn network_list_parses() {
        let cli = Cli::try_parse_from(["moonproof", "network", "list", "--json"]).unwrap();
        let Command::Network(NetworkArgs {
            command: NetworkCommand::List(_),
        }) = cli.command
        else {
            panic!()
        };
        assert!(cli.json);
    }

    #[test]
    fn test_command_default_parses_with_optional_filter() {
        let cli = Cli::try_parse_from(["moonproof", "test"]).unwrap();
        let Command::Test(args) = cli.command else {
            panic!()
        };
        assert!(args.filter.is_none());
        assert!(!args.integration);
        assert!(!args.coverage);
        assert!(!args.watch);
        assert!(args.fuzz_runs.is_none());

        let cli = Cli::try_parse_from(["moonproof", "test", "counter_increment"]).unwrap();
        let Command::Test(args) = cli.command else {
            panic!()
        };
        assert_eq!(args.filter.as_deref(), Some("counter_increment"));
    }

    #[test]
    fn test_command_flags_parse() {
        let cli = Cli::try_parse_from([
            "moonproof",
            "test",
            "--integration",
            "--fuzz",
            "256",
            "--",
            "--nocapture",
        ])
        .unwrap();
        let Command::Test(args) = cli.command else {
            panic!()
        };
        assert!(args.integration);
        assert_eq!(args.fuzz_runs, Some(256));
        assert_eq!(args.passthrough, vec!["--nocapture".to_owned()]);
    }

    #[test]
    fn prove_warm_parses_with_no_args() {
        let cli = Cli::try_parse_from(["moonproof", "prove", "warm"]).unwrap();
        let Command::Prove(ProveArgs {
            command: ProveCommand::Warm(args),
        }) = cli.command
        else {
            panic!()
        };
        assert_eq!(args.contracts, [] as [std::string::String; 0]);
        assert!(!cli.json);
    }

    #[test]
    fn prove_warm_parses_with_explicit_contracts_and_json() {
        let cli = Cli::try_parse_from([
            "moonproof",
            "prove",
            "warm",
            "counter",
            "registry",
            "--json",
        ])
        .unwrap();
        let Command::Prove(ProveArgs {
            command: ProveCommand::Warm(args),
        }) = cli.command
        else {
            panic!()
        };
        assert_eq!(
            args.contracts,
            vec!["counter".to_owned(), "registry".to_owned()]
        );
        assert!(cli.json);
    }

    #[test]
    fn tx_status_parses_with_hash() {
        let cli =
            Cli::try_parse_from(["moonproof", "tx", "status", "0xdeadbeef", "--json"]).unwrap();
        let Command::Tx(TxArgs {
            command: TxCommand::Status(args),
        }) = cli.command
        else {
            panic!()
        };
        assert_eq!(args.hash, "0xdeadbeef");
        assert!(cli.json);
    }

    #[test]
    fn tx_balance_parses_with_positional_and_wallet() {
        let cli = Cli::try_parse_from(["moonproof", "tx", "balance", "0xabcd", "--wallet", "dev"])
            .unwrap();
        let Command::Tx(TxArgs {
            command: TxCommand::Balance(args),
        }) = cli.command
        else {
            panic!()
        };
        assert_eq!(args.tx.as_deref(), Some("0xabcd"));
        assert_eq!(args.keystore.as_deref(), Some("dev"));
    }

    #[test]
    fn tx_prove_has_no_wallet_flag() {
        // prove proves via built-in ZK key resolution — no wallet
        // secret is needed, so `--wallet` must not be accepted.
        assert!(
            Cli::try_parse_from(["moonproof", "tx", "prove", "0xabcd", "--wallet", "dev"]).is_err()
        );
    }

    #[test]
    fn inspect_contract_parses_with_name() {
        let cli = Cli::try_parse_from(["moonproof", "inspect", "contract", "counter"]).unwrap();
        let Command::Inspect(InspectArgs {
            command: InspectCommand::Contract(args),
        }) = cli.command
        else {
            panic!()
        };
        assert_eq!(args.name, "counter");
        assert!(!cli.json);
    }

    #[test]
    fn check_and_unified_faucet_flags_parse() {
        let cli = Cli::try_parse_from(["moonproof", "check", "--fail-on", "medium", "--json"])
            .unwrap();
        let Command::Check(c) = cli.command else {
            panic!()
        };
        assert_eq!(c.fail_on, Some(AuditFailOn::Medium));
        assert!(!c.no_audit);
        assert!(cli.json);

        let cli = Cli::try_parse_from([
            "moonproof",
            "faucet",
            "--wallet",
            "dev",
            "--network",
            "preview",
            "--no-wait",
        ])
        .unwrap();
        let Command::Faucet(f) = cli.command else {
            panic!()
        };
        assert_eq!(f.keystore.as_deref(), Some("dev"));
        assert_eq!(f.network.as_deref(), Some("preview"));
        assert!(f.no_wait);
    }

    #[test]
    fn verify_parses_with_no_args() {
        let cli = Cli::try_parse_from(["moonproof", "verify"]).unwrap();
        let Command::Verify(args) = cli.command else {
            panic!()
        };
        assert_eq!(args.contracts, [] as [std::string::String; 0]);
        assert!(args.address.is_none());
        assert!(!cli.json);
    }

    #[test]
    fn verify_parses_with_explicit_args() {
        let cli = Cli::try_parse_from([
            "moonproof",
            "verify",
            "counter",
            "--address",
            "0xCAFE",
            "--network",
            "preview",
            "--json",
        ])
        .unwrap();
        let Command::Verify(args) = cli.command else {
            panic!()
        };
        assert_eq!(args.contracts, vec!["counter".to_owned()]);
        assert_eq!(args.address.as_deref(), Some("0xCAFE"));
        assert_eq!(args.network.as_deref(), Some("preview"));
        assert!(cli.json);
    }

    #[test]
    fn watch_default_command_parses_with_no_args() {
        let cli = Cli::try_parse_from(["moonproof", "watch"]).unwrap();
        let Command::Watch(args) = cli.command else {
            panic!()
        };
        assert_eq!(args.command, [] as [std::string::String; 0]);
        assert_eq!(args.debounce, std::time::Duration::from_millis(300));
        assert_eq!(args.filter, [] as [std::string::String; 0]);
    }

    #[test]
    fn watch_user_command_after_double_dash_parses() {
        let cli = Cli::try_parse_from([
            "moonproof",
            "watch",
            "--debounce",
            "1s",
            "--filter",
            "src/",
            "--",
            "cargo",
            "check",
        ])
        .unwrap();
        let Command::Watch(args) = cli.command else {
            panic!()
        };
        assert_eq!(args.debounce, std::time::Duration::from_secs(1));
        assert_eq!(args.filter, vec!["src/".to_owned()]);
        assert_eq!(args.command, vec!["cargo".to_owned(), "check".to_owned()]);
    }

    #[test]
    fn deploy_plan_and_resume_parse_and_conflict_with_dry_run() {
        let cli = Cli::try_parse_from(["moonproof", "deploy", "--plan"]).unwrap();
        let Command::Deploy(args) = cli.command else {
            panic!()
        };
        assert!(args.plan);
        assert!(!args.dry_run);
        assert!(!args.resume);

        let cli = Cli::try_parse_from(["moonproof", "deploy", "--resume"]).unwrap();
        let Command::Deploy(args) = cli.command else {
            panic!()
        };
        assert!(args.resume);
        assert!(!args.plan);

        // --plan and --dry-run are mutually exclusive (clap conflicts).
        assert!(Cli::try_parse_from(["moonproof", "deploy", "--plan", "--dry-run"]).is_err());
    }

    #[test]
    fn profile_parses_default_and_check_flags() {
        let cli = Cli::try_parse_from(["moonproof", "profile"]).unwrap();
        let Command::Profile(args) = cli.command else {
            panic!()
        };
        assert_eq!(args.contracts, [] as [std::string::String; 0]);
        assert!(args.dir.is_none());
        assert_eq!(args.file, PathBuf::from(".moonproof-profile"));
        assert!(!args.diff);
        assert!(!args.check);
        assert!(!args.opcodes);
        assert!(!cli.json);

        let cli = Cli::try_parse_from([
            "moonproof",
            "profile",
            "--check",
            "--max-row-growth-pct",
            "5",
            "--max-dust-growth-pct",
            "10",
            "--opcodes",
            "--json",
        ])
        .unwrap();
        let Command::Profile(args) = cli.command else {
            panic!()
        };
        assert!(args.check);
        assert!((args.max_row_growth_pct - 5.0).abs() < f64::EPSILON);
        assert_eq!(args.max_dust_growth_pct, Some(10.0));
        assert!(args.opcodes);
        assert!(cli.json);

        // --diff and --check are mutually exclusive.
        assert!(Cli::try_parse_from(["moonproof", "profile", "--diff", "--check"]).is_err());
        // --dir and --contract are mutually exclusive.
        assert!(Cli::try_parse_from([
            "moonproof",
            "profile",
            "--dir",
            "managed/counter",
            "--contract",
            "counter",
        ])
        .is_err());
    }

    #[test]
    fn pkg_subcommands_parse_git_path_npm_and_locked() {
        let cli = Cli::try_parse_from([
            "moonproof",
            "pkg",
            "add",
            "openzeppelin",
            "--git",
            "https://github.com/OpenZeppelin/compact-contracts",
            "--tag",
            "v0.0.1-alpha.1",
            "--subdir",
            "contracts/src",
        ])
        .unwrap();
        let Command::Pkg(PkgArgs {
            command: PkgCommand::Add(a),
        }) = cli.command
        else {
            panic!()
        };
        assert_eq!(a.name, "openzeppelin");
        assert_eq!(a.tag.as_deref(), Some("v0.0.1-alpha.1"));
        assert_eq!(a.subdir.as_deref(), Some("contracts/src"));

        let cli = Cli::try_parse_from(["moonproof", "pkg", "install", "--locked"]).unwrap();
        let Command::Pkg(PkgArgs {
            command: PkgCommand::Install(i),
        }) = cli.command
        else {
            panic!()
        };
        assert!(i.locked);

        // --path and --git conflict.
        assert!(Cli::try_parse_from([
            "moonproof",
            "pkg",
            "add",
            "foo",
            "--path",
            "../foo",
            "--git",
            "https://example.com/foo.git",
        ])
        .is_err());
    }

    #[test]
    fn audit_and_test_coverage_privacy_flags_parse() {
        let cli = Cli::try_parse_from([
            "moonproof",
            "audit",
            "--dir",
            "managed/vault",
            "--format",
            "sarif",
            "--fail-on",
            "medium",
            "--taint-args",
            "--allow",
            "vault.withdraw::witness:secret",
        ])
        .unwrap();
        let Command::Audit(a) = cli.command else {
            panic!()
        };
        assert_eq!(a.dir.as_deref(), Some(std::path::Path::new("managed/vault")));
        assert_eq!(a.format, AuditFormat::Sarif);
        assert_eq!(a.fail_on, Some(AuditFailOn::Medium));
        assert!(a.taint_args);
        assert_eq!(a.allow, vec!["vault.withdraw::witness:secret".to_owned()]);

        // --dir and --contract conflict.
        assert!(Cli::try_parse_from([
            "moonproof",
            "audit",
            "--dir",
            "managed/vault",
            "--contract",
            "vault",
        ])
        .is_err());

        // `moonproof test --privacy-audit` defaults to `fail` and does not eat filter.
        let cli = Cli::try_parse_from([
            "moonproof",
            "test",
            "--coverage",
            "--coverage-format",
            "lcov",
            "--coverage-min",
            "85",
            "--privacy-audit",
            "my_filter",
        ])
        .unwrap();
        let Command::Test(t) = cli.command else {
            panic!()
        };
        assert!(t.coverage);
        assert_eq!(t.coverage_format, CoverageFormat::Lcov);
        assert_eq!(t.coverage_min, Some(85.0));
        assert_eq!(t.privacy_audit, Some(PrivacyAuditArg::Fail));
        assert_eq!(t.filter.as_deref(), Some("my_filter"));

        // Explicit `--privacy-audit=report` also works cleanly.
        let cli = Cli::try_parse_from(["moonproof", "test", "--privacy-audit=report"]).unwrap();
        let Command::Test(t) = cli.command else {
            panic!()
        };
        assert_eq!(t.privacy_audit, Some(PrivacyAuditArg::Report));
    }

    #[test]
    fn parse_duration_handles_documented_units() {
        assert_eq!(parse_duration("30s").unwrap(), Duration::from_secs(30));
        assert_eq!(parse_duration("5m").unwrap(), Duration::from_secs(300));
        assert_eq!(parse_duration("1h").unwrap(), Duration::from_secs(3600));
        assert_eq!(parse_duration("2d").unwrap(), Duration::from_hours(48));
        assert_eq!(parse_duration("42").unwrap(), Duration::from_secs(42));
        assert!(parse_duration("").is_err());
        assert!(parse_duration("12y").is_err());
        assert!(parse_duration("nope").is_err());
    }

    #[test]
    fn fmt_fixup_and_lsp_commands_parse() {
        let cli = Cli::try_parse_from([
            "moonproof",
            "fmt",
            "--check",
            "--diff",
            "--line-length",
            "88",
            "contracts/counter.compact",
        ])
        .unwrap();
        let Command::Fmt(f) = cli.command else {
            panic!()
        };
        assert!(f.check);
        assert!(f.diff);
        assert_eq!(f.line_length, Some(88));
        assert_eq!(f.paths, vec![PathBuf::from("contracts/counter.compact")]);

        let cli = Cli::try_parse_from([
            "moonproof",
            "fixup",
            "--check",
            "--update-uint-ranges",
        ])
        .unwrap();
        let Command::Fixup(fx) = cli.command else {
            panic!()
        };
        assert!(fx.check);
        assert!(fx.update_uint_ranges);

        let cli = Cli::try_parse_from(["moonproof", "lsp"]).unwrap();
        assert!(matches!(cli.command, Command::Lsp(_)));

        let cli = Cli::try_parse_from(["moonproof", "mcp"]).unwrap();
        assert!(matches!(cli.command, Command::Mcp(_)));

        let cli = Cli::try_parse_from(["moonproof", "agent", "init", "--claude", "--cursor"]).unwrap();
        let Command::Agent(a) = cli.command else {
            panic!()
        };
        let AgentCommand::Init(init) = a.command;
        assert!(init.claude);
        assert!(init.cursor);
    }
}
