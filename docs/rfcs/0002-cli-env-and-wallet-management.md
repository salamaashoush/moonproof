# RFC 0002 — Compact dev workflow CLI

| Status | Implemented (rev 8) |
|---|---|
| Author | (pending) |
| Created | 2026-04-25 |
| Revised | 2026-04-30 (rev 8) — v1 surface fully wired and live-verified against the harness. Day-to-day handlers (`wallet balance / transfer / register-dust`) and `moonproof faucet` (`--keystore` / `--account` / `--address` / `--batch`) ship through a shared `cli::wallet::chain` module that wraps facade + indexer + node + local proving and a `cli::wallet::unlock` keystore unlock helper (project/user scope walk + OS keychain hit + password fallback). Faucet refuses on `chain_kind=mainnet` before connecting and retries register-dust on the dust-accrual race. cargo-dist 0.30.0 pinned in `dist-workspace.toml`; `tools/install.sh` minisign-verifies the GitHub Release archive against `tools/moonproof-pubkey.pub` before extracting; `tools/sign-release.sh` is the maintainer signing helper. CI matrix at `.github/workflows/cli-matrix.yml` covers Tier 1 (linux/macos/windows × x64/arm64) with build + test + clippy on every row and `dev start/status/doctor/dev stop` smoke on Linux. Criterion benches at `crates/cli/benches/cli_perf.rs` exercise CLI parse, BIP44 address derivation, keystore seal, keystore decrypt; gated by `.github/workflows/bench.yml`. Replaced bash scripts (`start-local-dev.sh`, `stop-local-dev.sh`, `local-dev-status.sh`, `reset-local-dev.sh`, `sync-local-dev.sh`) deleted; README + CLAUDE.md updated to point at `moonproof dev`. Hardware-wallet signing remains deferred until the upstream Midnight Ledger app ships. `dev sync-schema` is intentionally absent from the user CLI — schema refresh is a maintainer-only step in `tools/`. |
| Phase | Prerequisite of RFC 0003 (the SDK + build/deploy/call/test/watch) |
| Supersedes | revision 5 (2026-04-29) |

## Summary

Ship `moonproof` — a single-binary CLI that takes a Compact contract author from `cargo install moonproof-cli` to a deployed, called, observable contract on a local harness in under sixty seconds. v1 is **complete** for software signing: no deferred features, no "we'll add it later," no v2 escape hatches for anything specified here. The CLI owns the entire dev surface: project scaffolding, harness lifecycle, keystore (with OS keychain caching), wallet, faucet, toolchain pinning with full minisign signature verification, layered XDG-compliant config, and diagnostics. **Ledger hardware-wallet signing is deferred** — there is no published Midnight Ledger app upstream as of rev 7; the `wallet import --from hardware` flag stays for forward-compat but its handler refuses until upstream ships.

The CLI drives Docker via the [`bollard`](https://github.com/fussybeaver/bollard) Rust library — the Docker daemon's HTTP API directly, no `docker compose` subprocess. Same binary works on Docker Desktop, Docker Engine, Podman (via `podman.socket`), Colima, and Docker for Windows.

The RFC scopes:

- **Project scaffolding** — `moonproof init <name> --language <rust|typescript>`. Single `moonproof.toml` per project — no `accounts.json`, no `standalone.env`. Rust + TypeScript ship in v1; other languages stub out.
- **Harness lifecycle** — `moonproof dev start/stop/status/reset/logs/pull` driven by [`bollard`](https://github.com/fussybeaver/bollard) (Rust Docker API). Harness spec (image pins, env, healthchecks) lives **in the moonproof binary**, signed via `tools/upstream-pins.toml`. Projects don't carry copies. Power users who want a `docker-compose.yml` for ad-hoc debugging get one via `moonproof dev compose-yaml`.
- **Wallet & keystore** — `moonproof keystore` with Argon2id KDF, AES-256-GCM with AAD binding, BIP39-seed plaintext, `Secret<T>` newtype, **OS keychain integration** (Keychain Access / Secret Service / Credential Manager). Ledger hardware-wallet support is deferred until the upstream Midnight Ledger app ships.
- **Local-dev faucet** — single `moonproof faucet` command, three target modes via mutually-exclusive flags: `--keystore <name>` (NIGHT + auto-DUST), `--address <bech32>` (NIGHT only), `--batch [--count N]` (fund N built-in canonical test accounts; mnemonics baked into binary). Chain-id-verified mainnet refusal.
- **Toolchain management** — `moonproof toolchain install/list/use/verify` with full sha256 + minisign signature verification against `tools/upstream-pins.toml`.
- **Diagnostics & config** — `moonproof doctor` (top-level + `--deep <area>`), `moonproof config` (layered XDG-compliant: project `moonproof.toml` → user `~/.config/moonproof/config.toml` → defaults).

The RFC does not scope `build` / `deploy` / `call` / `test` / `watch` — those land in RFC 0003 against the same `moonproof` binary, on top of the keystore + harness primitives this RFC provides.

## Goals (priority-ordered)

1. **Hassle-free dev workflow.** A new user, one CLI install, one project init, one `dev start`, and they're calling a contract. Every other goal serves this.
2. **Reliable harness we own.** Zero runtime dependency on `midnight-local-dev` or any other upstream repository. Image tags + digests pinned in tree; refresh is a deliberate signed commit.
3. **Programmatic Docker orchestration.** Use `bollard` (Rust Docker API library) instead of shelling out to `docker compose`. Better error surfacing, native async, no subprocess management, identical binary works against Docker Desktop / Engine / Podman / Colima.
4. **Production-grade keystore from day one.** Argon2id, AES-256-GCM with AAD binding, BIP39 seed plaintext, atomic writes, `Secret<T>` zeroize-on-drop, **OS keychain caching for unlocked sessions**. Ledger hardware-wallet signing deferred — see "Ledger integration deferred" below.
5. **Supply-chain integrity.** Every external artifact (compactc, container images, GraphQL schemas) pinned by sha256 + verified by minisign signature against an in-tree maintainer allowlist. From day one. No deferral.
6. **Layered XDG-compliant configuration.** Same TOML schema across all layers; precedence: CLI flag > env var > project `moonproof.toml` (PWD walk) > user `~/.config/moonproof/config.toml` > built-in default. Industry standard.
7. **Multi-language extensibility hooks.** `moonproof init --language <lang>` is designed to scale across the languages RFC 0001/0004 will ship. v1 has Rust + TypeScript working; others stub clearly.
8. **Industry-standard CLI ergonomics.** Sub-100ms cold start, `--json` output on every read command, generated shell completions, structured exit codes, `tracing`-based logging, atomic writes, idempotent commands, cross-platform Tier 1 (Linux/macOS/Windows native + Podman).

## Non-goals (explicit)

- **Telemetry of any kind.** moonproof never phones home — no version checks, no crash reports, no usage analytics. Ever.
- **`moonproof self-update`.** Users update via `cargo install --force` or by re-downloading a GitHub release binary. No auto-update mechanism in any form.
- **Homebrew tap, Scoop bucket, system package managers.** Distribution is `cargo install` + signed GitHub Releases binaries only.
- **AWS KMS / GCP KMS / HashiCorp Vault signing backends.** The keystore `kind` discriminator allows them additively (no format break needed) but no adapter ships in v1.
- **Hardware-wallet signing of any kind in v1.** Ledger was originally targeted, but no published Midnight Ledger app exists upstream as of rev 7. Trezor remains explicitly out (different protocol, smaller user base on Midnight). Re-open the question once the upstream Ledger app ships; Trezor stays out either way.
- **Long-lived password agent (à la `ssh-agent`, `gpg-agent`).** OS keychain integration replaces this — same DX, better security guarantees, no daemon to manage.
- **Sync from `midnight-local-dev` or any other upstream repo.** We author `harness/standalone.yml` ourselves; image bumps land via signed commits to `tools/upstream-pins.toml`.
- **Compact contract building.** RFC 0003 owns `moonproof build`. This RFC owns `moonproof toolchain` (compactc version management) — a setup concern.
- **Compatibility with arbitrary docker-compose files.** `moonproof dev` understands a documented subset of compose syntax (the subset our `harness/standalone.yml` uses). Users wanting to drive an arbitrary stack are using the wrong tool.
- **Embedded Docker daemon.** We use the user's installed Docker / Podman daemon via its API socket. We don't bundle a container runtime.
- **Replacing `cargo`.** Build commands wrap cargo + compactc; we don't vendor a build system.
- **GUI / TUI.** Terminal-only.

## The 60-second story

Every line works after v1 ships:

```bash
# 1. Install moonproof.
cargo install moonproof-cli            # works wherever cargo does
# OR: bash <(curl -L https://github.com/.../moonproof/releases/download/v0.1.0/install.sh)
#     install.sh verifies the binary's minisign signature before extracting.

# 2. Scaffold a project.
moonproof init my-counter --language rust         # or --language typescript
cd my-counter

# 3. Bring up the local harness.
moonproof dev start                    # bollard pulls images by digest, runs them,
                                       # health-polls node + indexer + proof-server.
                                       # ~30s first run; ~5s thereafter.

# 4. Create a wallet, optionally cached in the OS keychain for the session.
moonproof wallet new dev --cache-in-keychain
# > Generated 24-word mnemonic — write this down (shown ONCE):
# >   ...
# > Address: midnight1q...
# > Cached unlock in macOS Keychain (or Secret Service / Credential Manager).

# 5. Fund it (genesis seed; local-dev only).
moonproof faucet --keystore dev      # NIGHT + auto-register-dust on the dev keystore
# OR fund three canonical test accounts at once (alice/bob/charlie):
# moonproof faucet --batch --count 3
# > Funded: tx_hash=0x... | balance: 50000 NIGHT, 12 dust UTXOs registered

# 6. Build + deploy + call (RFC 0003 — listed for context).
moonproof build
moonproof deploy contracts/counter.compact
moonproof call counter increment

# 7. Tear down.
moonproof dev stop
```

Targeted total wall-clock: **60 seconds**, excluding image pull on first `dev start`. No bash, no copy-paste from README, no hand-rolled wallet derivation. Every command is the same `moonproof` binary.

_Hardware-wallet signing (Ledger) is deferred in v1 — there is no
published Midnight Ledger app upstream. The CLI keeps the
`wallet import --from hardware` flag in its surface for
forward-compat but the handler refuses with a clear "Midnight Ledger
app not yet published — track upstream at `github.com/LedgerHQ`"
message. Re-opens once upstream ships._

For users running on Podman:

```bash
# Same commands. moonproof talks to podman.socket transparently via bollard.
moonproof dev start
```

## Subcommand surface

```
moonproof
├── init <name> [--language rust|typescript|...] [--template <template>]
│
├── dev
│   ├── start    [--detach] [--no-wait]
│   ├── stop     [--volumes]
│   ├── status   [--json]
│   ├── reset                                 # = stop --volumes + start
│   ├── logs <service> [--follow] [--tail N] [--since DUR]
│   ├── pull                                  # bollard pull, digest-verified
│   ├── compose-yaml                          # emit equivalent docker-compose.yml to stdout
│   │                                         #   (for power users; not used by `dev start`)
│   └── sync-schema [--ref <ref>]             # indexer GraphQL schema refresh
│
├── wallet                                                  # PRIMARY surface: create + manage wallets and accounts
│   #
│   # --- Wallet lifecycle (encrypted keystores on disk) ---
│   ├── new <name>             [--scope project|user] [--words 24] [--show-mnemonic] [--cache-in-keychain]
│   ├── import <name>          [--from mnemonic|seed-hex|file|hardware] [--hardware ledger]
│   ├── list                   [--scope project|user|both] [--format table|json]
│   ├── show <name>            [--format table|json]   # addresses + balances + sync + lock state
│   ├── rename <old> <new>
│   ├── delete <name>          [--confirm]
│   ├── unlock <name>          [--cache-in-keychain] [--ttl <duration>]
│   ├── lock <name>            # purge from OS keychain
│   ├── export-pubkeys <name>  [--format bech32|hex|json]
│   #
│   # --- Day-to-day operations ---
│   ├── address                [--keystore <n>] [--role night|dust|shielded|all]
│   ├── balance                [--keystore <n>] [--network <preset>]
│   ├── transfer <addr> <amount>
│   │                          [--token NIGHT|dust|<hex>] [--memo <text>]
│   │                          [--wait submitted|in-block|finalized]
│   ├── register-dust          [--keystore <n>]
│   #
│   # --- [dev.accounts] section management (project-level test account aliases) ---
│   └── account
│       ├── add <name>         [--mnemonic <m> | --mnemonic-env <var> | --keystore <ks>]
│       │                      [--scope project|user]
│       ├── list               [--scope project|user|both] [--show-resolution]
│       ├── show <name>        # source style, resolved address, which config layer
│       └── remove <name>      [--confirm]
│
├── keystore                                                # ADVANCED: format-specific operations only
│   ├── change-password <name>
│   ├── migrate <name>         # re-encrypt under newer KDF params
│   ├── export-seed <name>     [--confirm]                   # raw 64-byte hex
│   ├── verify <name>          # check format integrity, AAD, KDF params
│   └── path <name>            # print keystore file path
│
├── faucet                                        # one command, four target modes
│   #  exactly one of {--keystore, --account, --address, --batch} required
│   #  [--keystore <name>]                         #   NIGHT + auto-register-dust on a moonproof-managed encrypted keystore
│   #  [--account <name>]                          #   single account from [dev.accounts] in moonproof.toml
│   #  [--address <bech32>]                        #   NIGHT only on an arbitrary address
│   #  [--batch [--count N]]                       #   fund first N entries from [dev.accounts] (default 3)
│
├── toolchain
│   ├── install <version>      [--from-source <url> --hash <sha256>]
│   ├── list
│   ├── use <version>
│   └── verify                 # re-check installed toolchains against pins
│
├── doctor                     [--json] [--deep <harness|keychain|toolchain|all>]
├── config
│   ├── get <key>              [--scope project|user]
│   ├── set <key> <value>      [--scope project|user]
│   ├── unset <key>
│   ├── list                   [--format table|json|toml]
│   ├── path                   [--scope project|user|effective]
│   └── edit                   [--scope project|user]
│
├── completions <shell>
└── version                    [--verbose]   # prints sha + build date

# RFC 0003 will add:
#   moonproof build / deploy / call / test / watch
```

## Crate layout

**One new crate** (`crates/cli/`). Two existing crates get new modules. Nothing else.

```
moonproof/
├── crates/
│   ├── cli/                          ← NEW (this RFC): the moonproof binary
│   │   └── src/
│   │       ├── main.rs               ← clap router
│   │       ├── output.rs             ← table / json / tracing formatting
│   │       │
│   │       ├── init/                 ← project scaffolding
│   │       │   ├── mod.rs
│   │       │   └── templates/        ← one dir per language
│   │       │       ├── rust/         ← v1: ships
│   │       │       ├── typescript/   ← v1: ships (uses midnight-js packages)
│   │       │       ├── python/       ← v1: stub
│   │       │       ├── go/           ← v1: stub
│   │       │       ├── kotlin/       ← v1: stub
│   │       │       ├── swift/        ← v1: stub
│   │       │       └── csharp/       ← v1: stub
│   │       │
│   │       ├── dev/                  ← bollard-based harness orchestration
│   │       │   ├── mod.rs
│   │       │   ├── spec.rs           ← DEFAULT_HARNESS_SPEC (Rust constant)
│   │       │   ├── orchestrator.rs   ← bollard pull / create / start / stop / logs
│   │       │   ├── health.rs         ← log-tail + HTTP readiness probes
│   │       │   └── compose_yaml.rs   ← emit equivalent docker-compose.yml on demand
│   │       │
│   │       ├── wallet.rs             ← thin command surface over moonproof-wallet
│   │       ├── keystore.rs           ← thin command surface over moonproof-keystore
│   │       ├── faucet.rs             ← chain-id-verified mainnet refusal + four modes
│   │       ├── toolchain/
│   │       │   ├── mod.rs
│   │       │   └── pins.rs           ← reads tools/upstream-pins.toml + minisign verify
│   │       ├── doctor.rs             ← top-level + --deep <area> diagnostics
│   │       └── config.rs             ← layered XDG-compliant resolver
│   │
│   ├── keystore/                     ← EXTENDED (already exists with Secret<T>)
│   │   └── src/
│   │       ├── lib.rs                ← Secret<T> stays where it is
│   │       ├── format.rs             ← NEW: v1 envelope schema (kind discriminator)
│   │       ├── kdf.rs                ← NEW: Argon2id with named params
│   │       ├── cipher.rs             ← NEW: AES-256-GCM + AAD binding
│   │       ├── seed.rs               ← NEW: BIP39 ↔ seed
│   │       ├── migrate.rs            ← NEW: v1→v2 plumbing
│   │       └── keychain/             ← NEW: OS keychain integration
│   │           ├── mod.rs            ← `KeychainBridge` trait
│   │           ├── macos.rs          ← `security-framework`
│   │           ├── linux.rs          ← `secret-service` (D-Bus)
│   │           └── windows.rs        ← `wincred` / `windows-rs`
│   │
│   └── wallet/                       ← unchanged in v1 (existing facade signs)
│       └── src/...                   ← existing modules. Ledger Signer abstraction
│                                       deferred — no upstream Midnight Ledger app yet.
│
└── tools/                            ← NEW directory
    ├── upstream-pins.toml            ← signed pin allowlist (sha256 + minisign per artifact)
    └── moonproof-pubkey.pub          ← minisign public key
```

### Why one crate, not five

The original RFC sketch proposed `cli` + `cli-core` + `keystore` + `keychain-bridge` + `ledger-bridge`. Honest audit of what we already ship rejects that layout:

- `crates/keystore/` already exists. Its `lib.rs` literally says: "v0 surface, scoped to what RFC 0001 needs. RFC 0002's full keystore (mnemonic decryption, KMS adapters, etc.) is a strict superset." We extend it, not replace it.
- `crates/wallet/` already has the HD derivation chain, the facade, the balancer, the dust/shielded/unshielded sub-wallets, and `FundedTestWallet::genesis(...)` for the faucet's master wallet. Hardware-wallet signing is wallet-domain logic; it lives where the wallet lives.
- A separate `keychain-bridge` crate adds nothing — it would have one consumer (`crates/keystore/`'s unlock flow), three platform impls, and would force a circular dep if keystore wanted typed errors back. A `keystore::keychain` module is the right shape.
- A separate `ledger-bridge` crate similarly adds nothing — one consumer (`crates/wallet/`'s transfer flow), one HID transport, one Signer impl. A `wallet::ledger` module is the right shape.
- A separate `cli-core` library was speculative ("RFC 0001 might want to UniFFI-expose CLI orchestration"). RFC 0001's actual scope is `moonproof-runtime`, not CLI ops. The split is YAGNI; collapse into the cli binary's internal modules.

The CLI is the only genuinely new thing this RFC adds. Everything else is filling in modules in crates that already exist.

## Harness specification — binary-baked, not vendored per project

The harness specification (image pins, healthchecks, env vars, network topology) lives **in the moonproof binary**, signed via `tools/upstream-pins.toml`. There is no `harness/standalone.yml` in user projects, no `standalone.env`, no per-project copy of anything related to the harness. The user project gets a single `moonproof.toml`, period.

### Why binary-baked

Every alternative we considered has worse properties:

| Option | Cost |
|---|---|
| **Vendor `harness/standalone.yml` per project** (upstream's pattern) | Every project carries a copy. Image bumps require updating every project. Drift between projects is silent. Lessons-learned about a bad pin don't propagate. |
| **Sync from upstream `midnight-local-dev`** | Couples moonproof to a moving repo we don't control. (Already rejected.) |
| **Per-project `[dev.harness]` config** | Encourages projects to own the version pins. Most projects won't be qualified to make those calls; bad pins land in user projects without review. Same drift problem. |
| **Binary-baked, signed pin allowlist** ✓ | Single source of truth. Image bumps are a signed moonproof commit + a moonproof binary release. Every project that picks up the new binary picks up the new pins. Project-level override exists as an escape hatch (`--from-source`) but is not the default. |

The harness is moonproof's concern, not the project's. Projects describe their dapp; moonproof manages the dev environment.

### What lives in the binary

A Rust constant (`crates/cli/src/dev/spec.rs::DEFAULT_HARNESS_SPEC`) carries the full container spec:

```rust
pub struct HarnessSpec {
    pub services: &'static [HarnessService],
    pub network_id: &'static str,    // "undeployed"
}

pub struct HarnessService {
    pub container_name: &'static str,
    pub image_pin: &'static str,         // "midnightntwrk/midnight-node:1.0.0-rc.3"
    pub image_digest: &'static str,      // "sha256:..." — verified at pull time
    pub ports: &'static [PortMapping],
    pub env: &'static [(&'static str, &'static str)],
    pub readiness: ReadinessSignal,      // HttpHealth(url) | LogPattern(regex) | DockerHealthcheck
}

pub const DEFAULT_HARNESS_SPEC: HarnessSpec = HarnessSpec {
    network_id: "undeployed",
    services: &[
        HarnessService {
            container_name: "midnight-proof-server",
            image_pin: "midnightntwrk/proof-server:8.1.0-rc.1",
            image_digest: "sha256:...",
            ports: &[(6300, 6300)],
            env: &[("RUST_BACKTRACE", "full")],
            readiness: ReadinessSignal::LogPattern(
                "Actix runtime found; starting in Actix runtime",
            ),
        },
        HarnessService {
            container_name: "midnight-indexer",
            image_pin: "midnightntwrk/indexer-standalone:4.2.0",
            image_digest: "sha256:...",
            ports: &[(8088, 8088)],
            env: &[
                ("APP__APPLICATION__NETWORK_ID", "undeployed"),
                ("APP__INFRA__NODE__URL",        "ws://node:9944"),
                ("APP__INFRA__STORAGE__PASSWORD", "indexer"),
                ("APP__INFRA__PUB_SUB__PASSWORD", "indexer"),
                ("APP__INFRA__LEDGER_STATE_STORAGE__PASSWORD", "indexer"),
                ("APP__INFRA__SECRET", "303132333435363738393031323334353637383930313233343536373839303132"),
                ("RUST_LOG", "indexer=info,..."),
            ],
            readiness: ReadinessSignal::LogPattern("starting indexing"),
        },
        HarnessService {
            container_name: "midnight-node",
            image_pin: "midnightntwrk/midnight-node:1.0.0-rc.3",
            image_digest: "sha256:...",
            ports: &[(9944, 9944)],
            env: &[
                ("CFG_PRESET", "dev"),
                ("SIDECHAIN_BLOCK_BENEFICIARY", "04bcf7ad..."),
            ],
            readiness: ReadinessSignal::HttpHealth("http://localhost:9944/health"),
        },
    ],
};
```

The image-digest fields are populated from `tools/upstream-pins.toml` at build time (via a `build.rs` script). New harness pins land via signed commits to that file → new moonproof binary release → users `cargo install --force` (or download a fresh GitHub Release) → harness pinned to the new versions.

### Project override — escape hatch only

A project that needs a different harness (rare, e.g., for testing against an alternate upstream version) can override individual fields in its `moonproof.toml`:

```toml
[dev.harness.indexer]
image_pin = "midnightntwrk/indexer-standalone:4.3.0-pre.1"
image_digest = "sha256:..."          # required when overriding image_pin
```

When a project overrides an image, moonproof refuses to pull it through the signed-pin path. The override **must** include the digest; otherwise `dev start` errors with a clear "this is an unsigned override; specify image_digest explicitly to opt out of supply-chain verification" message. Same shape as `toolchain install --from-source --hash`.

This is deliberately friction-loaded. The default path (no override) is signed end-to-end; the override path requires explicit user acknowledgment of the security trade-off.

### `moonproof dev compose-yaml` — for ad-hoc debugging

Some users want a `docker-compose.yml` they can read or pipe into `docker compose up -f -` for ad-hoc debugging when our binary is broken. The CLI emits one on demand:

```bash
moonproof dev compose-yaml > debug.yml
docker compose -f debug.yml up
```

Output is generated from the active harness spec (binary-baked + project overrides applied). Not used by `moonproof dev start`. Read-only for inspection.

### Why bollard, not `docker compose` subprocess

| Concern | Subprocess (`docker compose`) | bollard (Docker API) |
|---|---|---|
| Error surfacing | parsed from stderr text | typed `BollardError` enum |
| Async | block on subprocess | native async/await |
| Streaming logs | parse lines from stdout | typed log stream with metadata |
| Health probes | parse `inspect` output | typed `ContainerStateHealthStatus` |
| Cross-platform | depends on user's `docker compose` version + plugin status | depends on Docker socket presence (uniform) |
| Podman support | depends on `podman compose` shim, fragile | works via `podman.socket` (Docker-compatible REST API) |
| Performance | ~200-500ms subprocess startup per call | ~5-20ms HTTP call |
| Failure mode | "command not found", "yaml parse error in line 14" | structured error per-API-call |

bollard makes the orchestrator **predictable**. Every state transition (pull / create / start / stop / inspect / logs) is a typed API call with a typed response.

### bollard connection discovery

`crates/cli/src/dev/orchestrator.rs` connects in this priority order:

1. `MOONPROOF_DOCKER_HOST` env var (override, useful for CI).
2. `DOCKER_HOST` env var (standard Docker convention).
3. Platform default:
   - **Linux**: `unix:///var/run/docker.sock` (Docker) or `unix:///run/user/<uid>/podman/podman.sock` (rootless Podman).
   - **macOS**: `unix://~/.docker/run/docker.sock` (Docker Desktop) or `unix:///var/run/docker.sock` (Colima).
   - **Windows**: `npipe:////./pipe/docker_engine` (Docker Desktop).

`moonproof doctor --deep harness` reports which connection method resolved.

## Distribution

Two install paths only:

1. **GitHub Releases binaries** via [`cargo-dist`](https://github.com/axodotdev/cargo-dist) (already in `dist-workspace.toml`). Linux x86_64/aarch64, macOS x86_64/aarch64, Windows x86_64/aarch64. Each release artifact carries a minisign signature against `tools/moonproof-pubkey.pub`. The shipped install script verifies the signature before extracting.
2. **`cargo install moonproof-cli`** — Rust-toolchain users. Slower (compiles from source), no signature verification, but works wherever a recent `cargo` does.

No Homebrew, no Scoop, no other package managers in v1. Users on those platforms use one of the two paths above. (This isn't a "for now" decision — managing tap repos and signing across multiple package managers is operational overhead we're not taking on without strong demand. The CLI binary is small and `cargo install` is universal.)

The CLI's own `--version --verbose` prints git sha + build date (via `vergen`). `moonproof doctor` re-verifies the binary signature at runtime against the in-tree public key (catches tampering after install).

## `moonproof init` — multi-language scaffolding

```bash
moonproof init <name> [--language <lang>] [--template <template>]
```

| `--language` | Status | Notes |
|---|---|---|
| `rust` (default) | ✅ ships in v1 | uses RFC 0003's `moonproof-app-sdk` |
| `typescript` | ✅ ships in v1 | uses existing `@midnight-ntwrk/midnight-js-*` packages |
| `python` | stubbed | needs RFC 0001 (UniFFI) + RFC 0004 (codegen) |
| `go` | stubbed | needs RFC 0001 |
| `kotlin` | stubbed | needs RFC 0001 |
| `swift` | stubbed | needs RFC 0001 |
| `csharp` | stubbed | needs RFC 0001 |

Stubs print:

```
$ moonproof init my-app --language python
error: language template 'python' is not yet shipping
       Python bindings arrive via RFC 0001 (UniFFI).
       Per-contract Python clients arrive via RFC 0004.
       Track readiness with: `moonproof doctor --deep languages`
hint: scaffold a Rust project today: `moonproof init my-app --language rust`
hint: scaffold a TypeScript project today: `moonproof init my-app --language typescript`
```

### Rust template

```
my-counter/
├── Cargo.toml                      ← deps on moonproof-app-sdk (RFC 0003 placeholder)
├── moonproof.toml                  ← single project config: networks, contracts, wallet, dev overrides
├── .gitignore                      ← .moonproof/, target/, *.password, *mnemonic*, etc.
├── .moonproof/                     ← gitignored: keystores, addresses, cache
│   └── .keep
├── contracts/
│   └── counter.compact             ← simplest example
├── src/
│   └── main.rs                     ← deploy-and-call stub
└── README.md                       ← project-specific quickstart
```

### TypeScript template

```
my-counter/
├── package.json                    ← @midnight-ntwrk/midnight-js-contracts, etc.
├── tsconfig.json
├── moonproof.toml                  ← same schema as Rust template
├── .gitignore                      ← node_modules/, .moonproof/, *.password, *mnemonic*, etc.
├── .moonproof/                     ← gitignored
│   └── .keep
├── contracts/
│   └── counter.compact
├── src/
│   └── index.ts                    ← deploy-and-call stub
└── README.md
```

**No `accounts.json` in the template, no `standalone.env`, no `harness/` directory.** Test accounts are declared in `moonproof.toml`'s `[dev.accounts]` section (the `init` template seeds it with `alice` and `bob` using canonical BIP39 test vectors). Harness spec is binary-baked, project-overridable via `[dev.harness]`. The project owns **one** config file: `moonproof.toml`.

The TypeScript template uses the existing midnight-js packages — mature, no dependency on RFC 0001 or RFC 0004. This means TypeScript developers get a working day-1 experience, and the moonproof CLI orchestrates their environment + wallet even though the dapp code itself is JS.

### `moonproof.toml` — shared schema across languages

```toml
[project]
name = "my-counter"
language = "rust"                  # or "typescript"

[networks.localdev]
node_ws = "ws://127.0.0.1:9944"
indexer_http = "http://127.0.0.1:8088/api/v4/graphql"
chain_kind = "localdev"            # for chain-id-verified mainnet refusal

[networks.testnet]
node_ws = "wss://rpc.testnet.midnight.network"
chain_kind = "testnet"
# ...

[contracts.counter]
source = "contracts/counter.compact"

[wallet]
default_keystore = "dev"
```

### Adding a new language template later

1. Add `crates/cli/src/init/templates/<lang>/`.
2. Write a `template.toml` declaring the file tree + variable substitutions.
3. Register in `crates/cli/src/init/templates/mod.rs`.

No CLI surface change. The stubs become real templates as RFC 0001 / RFC 0004 ship.

## `moonproof dev` — bollard-driven harness lifecycle

| Subcommand | Behavior |
|---|---|
| `start [--detach] [--no-wait]` | Connect to Docker socket, parse `harness/standalone.yml`, pull images by digest (verifies digest match), create network + volumes, create + start each container in `depends_on` order, run health probes (180s/2s deadlines). With `--detach` (default), returns after green; with `--foreground`, streams aggregated logs. |
| `stop [--volumes]` | Stop containers, remove containers. With `--volumes`, also remove volumes (chain-state wipe). |
| `status [--json]` | Inspect each container, run health probes, report container state + service-level health. Exit 0 = all up, 1 = any down. |
| `reset` | `stop --volumes` + `start`. |
| `logs [<service>] [--follow] [--tail N] [--since DUR]` | Stream container logs via bollard's `LogsOptions` API. Without `<service>`, multiplexes all three with color-coded prefixes. |
| `pull` | bollard `create_image` for each image, verifies returned digest matches `harness/standalone.yml`'s pin. Mismatch = error, not silent retry. |
| `sync-schema [--ref <ref>]` | Pulls `schema-v4.graphql` from `midnightntwrk/midnight-indexer@<ref>` (or pin). Verifies sha256 against `tools/upstream-pins.toml`. Verifies minisign signature. Writes to `crates/indexer-client/graphql/schema.graphql`. |

### Container readiness — hybrid log-tail + HTTP

This was a methodology correction after auditing `midnight-local-dev/src/network.ts`. **Not every harness service exposes an HTTP `/health` endpoint** — `proof-server` and `indexer-standalone` signal readiness via log lines, not HTTP. The original RFC's "three HTTP probes" model doesn't work; we mirror the upstream `testcontainers` pattern instead.

| Service | Readiness signal | How |
|---|---|---|
| `midnight-node` | HTTP `GET http://127.0.0.1:9944/health` returns 200 | reqwest poll; matches the `docker compose` healthcheck inside the container |
| `midnight-proof-server` | Log line `Actix runtime found; starting in Actix runtime` (1 occurrence) | bollard `logs` stream + regex match |
| `midnight-indexer` | Log line matching `/starting indexing/` (1 occurrence) | bollard `logs` stream + regex match |

All three probes run in parallel via `tokio::join!`. Each has a 180s deadline. On timeout: dump the failed service's last 50 log lines (also via bollard) and exit 1.

### Two layers of readiness

We use both layers in concert, not redundantly:

1. **Docker-side healthcheck** declared in `standalone.yml` (e.g., `cat /var/run/indexer-standalone/running` for the indexer) — drives `depends_on: { condition: service_healthy }` ordering inside the orchestrator. Bollard exposes container `Health.Status` via `inspect_container`.
2. **moonproof-side readiness probe** — what `dev start` returns "green" on. Mirrors testcontainers' `Wait.forLogMessage` strategy because that's what's actually been load-tested upstream against these specific images. HTTP probes against the indexer's GraphQL endpoint are a fallback only — useful for `moonproof doctor`-style "is this responding" checks, not for "is this ready to serve."

### Application-level reachability — separate from container readiness

Once containers are up, application-level checks confirm the harness is usable:

- **Node**: chain-id RPC succeeds; chain-id matches the `LocalDev` constant baked into the binary.
- **Indexer GraphQL**: `POST http://127.0.0.1:8088/api/v4/graphql` introspection query returns `{"data":{"__schema":...}}`. Used by `moonproof doctor --deep harness`, not by `dev start`.
- **Proof server**: `POST` a tiny dummy payload to confirm the proving path is reachable; not a deep correctness check.

### Errors surface raw

bollard returns typed errors. The CLI translates them to human-readable diagnostics that include the underlying API call:

```
$ moonproof dev start
error: failed to pull midnightntwrk/midnight-node:1.0.0-rc.3
       cause: 401 Unauthorized (registry auth required)
       hint: run `docker login docker.io` to authenticate
       full bollard error: ImageInspectError { ... }
```

No silent retries. No invented messages. `moonproof doctor --deep harness` is the structured-diagnostic counterpart.

### Orchestrator primitives

These are the Rust-side equivalents of upstream `midnight-local-dev/src/network.ts`'s helpers, internal to the cli binary. RFC 0003's `MoonproofClient` SDK does not consume these directly — it consumes the existing `crates/runtime/`. If a future RFC needs programmatic harness orchestration outside the CLI, this module can be lifted into a library; YAGNI today.

```rust
// crates/cli/src/dev/orchestrator.rs

pub async fn is_network_running(docker: &Docker) -> Result<bool>;
//   Lists containers with name in CONTAINER_NAMES, returns true iff all
//   are present + status=running. Mirrors network.ts:20-31.

pub async fn start(docker: &Docker, opts: StartOptions) -> Result<HarnessHandle>;
//   Pulls images by digest, creates network + volumes, creates + starts
//   each container respecting `depends_on`, waits for readiness signals
//   (log-tail or HTTP per service), returns a handle for downstream ops.

pub async fn fresh_start(docker: &Docker, opts: StartOptions) -> Result<HarnessHandle>;
//   docker rm -f of named containers, docker compose down --remove-orphans
//   equivalent (volume cleanup), pull, then start. Mirrors network.ts:freshStart.

pub async fn stop(docker: &Docker, handle: &HarnessHandle, drop_volumes: bool) -> Result<()>;
//   Stops + removes containers; with drop_volumes also removes named volumes.

pub async fn wait_for_log(docker: &Docker, container: &str, pattern: &Regex, deadline: Duration) -> Result<()>;
//   Streams logs via bollard's logs() API, matches against pattern with timeout.
//   Used for proof-server + indexer readiness.

pub async fn wait_for_http_health(url: &Url, deadline: Duration) -> Result<()>;
//   Polled HTTP probe with exponential backoff. Used for node readiness.
```

Wallet sync helpers live in `crates/cli/src/wallet.rs`, mirroring `wallet.ts`'s RxJS patterns. They wrap the existing facade in `crates/wallet/`:

```rust
// crates/cli/src/wallet.rs (sync helpers section)

pub async fn wait_for_sync(client: &MoonproofClient, deadline: Duration) -> Result<()>;
//   Polls the wallet facade's state stream, returns when isSynced=true.
//   Mirrors wallet.ts::waitForSync (firstValueFrom + filter).

pub async fn wait_for_funds(client: &MoonproofClient, min: u64, deadline: Duration) -> Result<u64>;
//   Polls until NIGHT balance > min. Used by `faucet --keystore`/`--account`/`--batch`
//   between transfer + register-dust steps.

pub async fn wait_for_dust_balance(client: &MoonproofClient, min: u64, deadline: Duration) -> Result<u64>;
//   Polls until DUST balance > min. Used after register-dust.
```

These are RxJS-equivalent in semantics, tokio Stream-based in implementation. They're load-bearing for the deterministic faucet flows: without them, `faucet --keystore` would race between transfer and register-dust and the recipient wouldn't see the funds yet.

## `moonproof wallet` — primary surface for managing wallets and accounts

`moonproof wallet` is the user-facing command for everything wallet-related: creating an encrypted keystore, importing from a mnemonic or hardware device, listing what's on disk, querying balances, transferring, registering DUST, locking/unlocking via OS keychain, and managing the project-level `[dev.accounts]` aliases. Most users never need to touch the lower-level `moonproof keystore` (which exists for format-specific operations only).

### Wallet lifecycle

- **`wallet new <name> [--scope project|user] [--words 24] [--show-mnemonic] [--cache-in-keychain]`** — Generate BIP39 mnemonic, prompt password (with confirm), encrypt under Argon2id+AES-256-GCM, atomic-write to `.moonproof/keystores/<name>.json`. With `--show-mnemonic`, echoes once with "save this; not shown again" banner. With `--cache-in-keychain`, stores the unlocked seed in the OS keychain post-creation (TTL from `[wallet] default_unlock_ttl`).

- **`wallet import <name> [--from mnemonic|seed-hex|file|hardware] [--hardware ledger]`** — Four import modes:
  - `mnemonic` — interactive stdin, no echo. Validates against BIP39 wordlist.
  - `seed-hex` — for migrating from `MIDNIGHT_SEED_HEX` env-var or other 64-byte hex sources.
  - `file` — upstream-format keystore migration (subject to compatibility per `kind`).
  - `hardware --hardware ledger` — queries the connected Ledger device, derives the pubkey at the BIP44 path, writes a `kind: "hardware_ref"` keystore entry. No password — there's no secret on disk.

- **`wallet list [--scope project|user|both] [--format table|json]`** — Enumerate keystores by name, scope, kind (`encrypted_seed` / `hardware_ref`), and lock state. No password.

- **`wallet show <name> [--format table|json]`** — Detailed view: addresses (NIGHT / dust / shielded), current balances (sync against the configured network), lock state, kind. Combines `address` + `balance` into one user-facing snapshot.

- **`wallet rename <old> <new>`** — Atomic rename: `<old>.json` → `<new>.json` + AAD re-binding (the AAD includes `name`, so renaming requires re-encryption). Refuses if `<new>` already exists.

- **`wallet delete <name> [--confirm]`** — Atomic remove. Mandatory `--confirm`; prompt summarizes what's lost.

- **`wallet unlock <name> [--cache-in-keychain] [--ttl <duration>]`** — Decrypt + cache in OS keychain. TTL defaults to `[wallet] default_unlock_ttl` from config.

- **`wallet lock <name>`** — Purge cached unlock from OS keychain immediately.

- **`wallet export-pubkeys <name> [--format bech32|hex|json]`** — Print public addresses without unlocking. No password.

### Day-to-day operations

- **`wallet address [--keystore <n>] [--role night|dust|shielded|all]`** — Print bech32 addresses. `--role all` (default) prints all sub-wallet addresses.
- **`wallet balance [--keystore <n>] [--network <preset>]`** — Sync facade state from the configured indexer; print NIGHT/dust/shielded balances. 60s timeout on indexer sync = hard error.
- **`wallet transfer <addr> <amount> [--token NIGHT|dust|<hex>] [--memo <text>] [--wait submitted|in-block|finalized]`** — Build, sign (via keystore or hardware), submit, wait. Default wait: in-block. Prints tx hash on success; on `FailEntirely` / `FailFallible`, exits 1 with the structured `FinalizedTxData` reason.
- **`wallet register-dust [--keystore <n>]`** — Wrap `registerNightUtxosForDustGeneration`. Idempotent: skips UTXOs already registered.

### `wallet account` — managing `[dev.accounts]` aliases

The `[dev.accounts]` section in `moonproof.toml` declares named test-account aliases. Three source styles per account: inline `mnemonic`, `mnemonic-env`, or `keystore` reference. `wallet account` is the CLI surface for editing this section without hand-editing TOML.

- **`wallet account add <name> [--mnemonic <m> | --mnemonic-env <var> | --keystore <ks>] [--scope project|user]`** — Add a new account. Exactly one of `--mnemonic` / `--mnemonic-env` / `--keystore` required. Edits the named scope's TOML file atomically. With no `--scope`, defaults to project (`moonproof.toml`); use `--scope user` to add to `~/.config/moonproof/config.toml` for project-wide inheritance.

- **`wallet account list [--scope project|user|both] [--show-resolution]`** — List configured accounts. With `--show-resolution`, prints each account's resolved source style + the config layer it came from (project > user > defaults).

- **`wallet account show <name>`** — Detail view: source style, resolved address (derived without unlocking — for `keystore` style, requires the keystore to exist; for mnemonic/env styles, derives directly), config layer.

- **`wallet account remove <name> [--confirm]`** — Remove from the layered config. Refuses without `--confirm`. Removing only takes effect at the layer the account is declared at; an account inherited from user config is removed only if `--scope user` is specified.

### Hardware wallet flow — deferred

Hardware-wallet signing is **not in v1**. There is no published
Midnight Ledger app upstream as of rev 7
(`github.com/LedgerHQ/app-midnight` returns 404; public Ledger /
Midnight statements describe support as "announced, timeline being
finalized"). Shipping a Rust signer against an unspecified protocol
would be a stub.

What ships in v1:
- `wallet import --from hardware --hardware ledger` is reserved in
  the clap surface (forward-compat) but its handler refuses with
  `error: Midnight Ledger app not yet published — track upstream at github.com/LedgerHQ`.
- `kind: "hardware_ref"` keystore-format variant is reserved (the
  `format::KeystoreBody` enum already carries it, so existing
  software-keystore code doesn't need to change when Ledger ships).
- No `Signer` trait is added — the existing
  `crates/wallet/src/facade/` carries software signing.

When upstream ships an app: re-open this section, write
`crates/wallet/src/{signer,ledger}.rs` against the published
APDU protocol, and wire the CLI handler.

---

## `moonproof keystore` — format-specific operations only

`moonproof keystore` is the low-level surface for operations that touch the keystore *format* directly. Most users never use these — `moonproof wallet` is the primary surface. `keystore` is for: changing passwords, re-encrypting under newer KDF parameters, exporting raw seed/mnemonic for backup ceremonies, and verifying format integrity.

- **`keystore change-password <name>`** — Decrypt with old password, re-encrypt with new. Atomic via tempfile rename.
- **`keystore migrate <name>`** — Re-encrypt under current default KDF parameters (e.g., user's keystore was written under v1 Argon2id m=64MiB; new default bumps to m=128MiB). Path for security-policy upgrades without forcing a format-version bump.
- **`keystore export-seed <name> [--confirm]`** — Decrypt and print the 64-byte hex seed. Refuses on a TTY without `--confirm` and a typed-confirmation prompt.
- ~~`keystore export-mnemonic <name>`~~ — **dropped**. BIP39 mnemonic recovery from a 64-byte seed is mathematically impossible (PBKDF2-HMAC-SHA512 is one-way). The mnemonic is shown once at `wallet new --show-mnemonic` time and never written to disk. For paper backup of an existing keystore, `keystore export-seed` is the equivalent — the 64-byte seed is what HD derivation actually consumes.
- **`keystore verify <name>`** — Validate format integrity: AAD fingerprint matches recomputed AAD over current metadata, KDF params parse cleanly, GCM tag valid for the ciphertext (does NOT decrypt — runs without the password). Useful for "is my keystore corrupted?" diagnostics.
- **`keystore path <name>`** — Print the file path of the keystore. Useful for piping into other tools (`xxd`, `jq`, etc.).

### Format

`.moonproof/keystores/<name>.json` (project) or `~/.moonproof/keystores/<name>.json` (user), file mode 0600 on POSIX, ACL-restricted on Windows.

```json
{
  "version": 1,
  "kind": "encrypted_seed",
  "name": "dev",
  "created_at": "2026-04-29T12:00:00Z",
  "kdf": {
    "algorithm": "argon2id",
    "params": { "m_kib": 65536, "t": 3, "p": 1, "salt_hex": "..." }
  },
  "cipher": "aes-256-gcm",
  "iv_hex": "...",
  "ciphertext_hex": "...",
  "tag_hex": "...",
  "aad_hex": "...",
  "checksum_sha256": "..."
}
```

For Ledger:

```json
{
  "version": 1,
  "kind": "hardware_ref",
  "name": "alice",
  "created_at": "2026-04-29T12:00:00Z",
  "device": {
    "kind": "ledger",
    "derivation_path": "m/44'/2400'/0'/0/0",
    "expected_pubkey_hex": "..."
  }
}
```

`kind` is the load-bearing extension point. v1 ships `encrypted_seed` and `hardware_ref`. Future additions (e.g., `kind: "kms_ref"`) are additive — no format-version bump needed.

### Format invariants

- **Plaintext is the 64-byte BIP39 seed**, never the mnemonic. Mnemonic export is a separate ceremony.
- **KDF**: Argon2id, m=64MiB, t=3, p=1. Per RFC 9106 + OWASP 2024+ guidance.
- **AES-256-GCM with AAD binding.** AAD = `version || kind || name || kdf.algorithm || kdf.params || created_at`. Defeats KDF-downgrade attacks via tampered backup files.
- **Atomic writes.** `tempfile::NamedTempFile::persist`. No partial writes.
- **Format frozen from v1.** No "we might break it pre-1.0" caveat. Migrations happen via `moonproof keystore migrate`.

### `Secret<T>` newtype

```rust
pub struct Secret<T: Zeroize>(T);

impl<T: Zeroize> Drop for Secret<T> { fn drop(&mut self) { self.0.zeroize() } }
impl<T: Zeroize> Debug for Secret<T> {
    fn fmt(&self, f: &mut Formatter) -> Result { write!(f, "<Secret>") }
}
// No Display, no Clone, no Serialize.
// Read inner value: expose_secret(&self) -> &T (grep-able).
```

Decrypted seeds, dust secret keys, signing keys all live as `Secret<T>`. RFC 0001's FFI-boundary rule (secrets cross only as opaque handles) is enforced by `Secret<T>` not implementing `Serialize`.

### OS keychain integration

After unlocking a keystore, the user can opt to cache the unlocked seed in their OS's secret store for subsequent commands within a TTL window. **No daemon.** The OS does the cache management.

| OS | Backend | Crate |
|---|---|---|
| macOS | Keychain Access | `security-framework` |
| Linux | Secret Service (libsecret) via D-Bus | `secret-service` |
| Windows | Credential Manager | `wincred` (or `windows-rs`) |

Items are stored under service name `org.moonproof.cli` with account name `<keystore_name>`. Each item carries metadata: `created_at`, `ttl_seconds`, `aad_fingerprint` (hash of the original keystore's AAD — invalidates the cache if the keystore file changes).

```bash
moonproof wallet unlock dev                                    # prompts password
                                                                # stores in keychain (default TTL: 1h)
moonproof wallet unlock dev --cache-in-keychain --ttl 8h        # 8-hour session
moonproof wallet transfer ... --keystore dev                    # no password prompt — keychain hit
moonproof wallet lock dev                                       # purge from keychain immediately
moonproof wallet list                                           # shows lock state per keystore
```

If the keystore file is modified (mtime + AAD fingerprint change), the cached unlock is invalidated automatically. If TTL expires, next command prompts for password.

`--no-keychain` flag on every subcommand bypasses the keychain entirely (CI use case, untrusted multi-user host).

`MOONPROOF_KEYSTORE_PASSWORD` env var still works (CI use case); the CLI `unsetenv`s and zeroizes it after consumption.

### `--password-file` guardrails

Refuses if any of:
- Path appears in `git ls-files` (file is tracked) — override only with `--password-file-i-know-its-tracked`.
- Path is gitignorable but not git-ignored.
- File mode is wider than 0600 on POSIX.

### `.gitignore` written by `moonproof init`

```
.moonproof/
*.key
*.password
*password*
*mnemonic*
keystores/
node_modules/                         # TypeScript template only
target/                               # Rust template only
```

There's no `accounts.json` (test accounts live in `moonproof.toml`'s `[dev.accounts]`) and no `standalone.env` (harness spec is binary-baked, project-overridable via `[dev.harness]`). The single `moonproof.toml` covers project config; the gitignored `.moonproof/` covers per-user secrets (encrypted keystores, address cache, etc.).

## `moonproof faucet` — local-dev funding (one command, four modes)

A single subcommand with mutually-exclusive target flags. The shape was deliberately collapsed from the original three-subcommand design because users don't think "which faucet subcommand do I need" — they think "fund this thing." One verb, three nouns.

```
moonproof faucet --keystore <name>   [--amount <N>]
moonproof faucet --account <name>    [--amount <N>]
moonproof faucet --address <bech32>  [--amount <N>]
moonproof faucet --batch             [--count <N>] [--amount <N>]
```

Exactly one of `--keystore` / `--account` / `--address` / `--batch` is required. `--amount` defaults to `NIGHT_AMOUNT_DEFAULT` (50,000 NIGHT in smallest units, `50_000 * 10^6`).

Common to all three modes:

1. **Chain-id verification.** Connect to `node_ws`, query chain-id RPC. If `LocalDev`, proceed; if mainnet's chain-id, refuse:
   > `error: faucet refused — node at <url> reports mainnet chain-id; mainnet has no faucet`
2. **Build a `MoonproofClient` from the genesis seed** (`0000000000000000000000000000000000000000000000000000000000000001`). Pre-funded with 250M NIGHT on local-dev.
3. **On testnet**: refuse with the testnet faucet URL printed.
4. **On mainnet**: refuse unconditionally even before the chain-id check, on preset name alone.

### `--keystore <name>` — fund a managed keystore

NIGHT transfer **plus** auto-register-dust on the moonproof-managed keystore. Requires the keystore to be unlocked (or unlockable via OS keychain cache).

Flow:

1. Resolve `<name>` → keystore on disk → unlocked seed.
2. Derive recipient unshielded + dust addresses.
3. Faucet transfers NIGHT to recipient's unshielded address.
4. Wait for recipient wallet to sync + observe the new UTXO.
5. Recipient wallet builds, signs, and submits a `registerNightUtxosForDustGeneration` recipe.
6. Wait for DUST balance to become positive.
7. Print final balances.

Default path for "I just made a keystore and want to use it."

### `--account <name>` — fund a single named account from `moonproof.toml`

Funds one account declared in `[dev.accounts.<name>]`. Resolves the account's source (mnemonic / mnemonic-env / keystore reference), derives the wallet, transfers NIGHT, registers DUST.

```
$ moonproof faucet --account alice
Funding test account 'alice' (resolved from project moonproof.toml):
  alice    midnight1q...   night=50000  dust=registered (12 utxos)
```

Behaves like `--keystore` for the keystore-reference style, like a derive-and-fund flow for the mnemonic / mnemonic-env styles. Same DUST-registration semantics either way (we have the recipient's keys; we can register).

### `--address <bech32>` — fund an arbitrary address

NIGHT-only transfer to a Bech32 unshielded address. No DUST registration: we don't have the recipient's keys, so we can't submit `registerNightUtxosForDustGeneration` on their behalf. Output explicitly tells the recipient to run `moonproof wallet register-dust --keystore <their-keystore>` themselves.

### `--batch [--count N]` — fund N test accounts from `moonproof.toml`

Reads named test accounts from the layered config (`moonproof.toml` → user config → moonproof's built-in defaults), funds the first N (default 3) with NIGHT + auto-register-dust.

```toml
# moonproof.toml — projects declare test accounts here
[dev.accounts.alice]
mnemonic = "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon art"

[dev.accounts.bob]
mnemonic = "zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo vote"

# Or env-sourced (mnemonic never on disk in tree):
[dev.accounts.charlie]
mnemonic-env = "MOONPROOF_CHARLIE_MNEMONIC"

# Or reference a real keystore (password-protected, encrypted):
[dev.accounts.dave]
keystore = "dave"
```

Three account-source styles, declared per-account:

| Style | Field | Use case |
|---|---|---|
| Inline mnemonic | `mnemonic = "..."` | Local-dev, well-known canonical mnemonics, BIP39 test vectors. Plain in the TOML. Fine when the mnemonic has no value (test vectors). |
| Env-sourced | `mnemonic-env = "VAR_NAME"` | Mnemonic loaded from env at runtime; never written to disk in tree. Good for CI secrets, custom dev mnemonics you don't want committed. |
| Keystore reference | `keystore = "<name>"` | Reference a real moonproof-managed keystore (password-protected, encrypted on disk). Strongest. |

If a project's `moonproof.toml` has no `[dev.accounts]` section, layered config resolution falls through to the user's `~/.config/moonproof/config.toml`. moonproof's `init` template seeds `[dev.accounts.alice]` and `[dev.accounts.bob]` with the canonical BIP39 test vectors so `moonproof faucet --batch` works out of the box on a fresh project. Users replace, extend, or remove these accounts as they see fit.

A user who wants alice/bob/charlie/etc. across all their projects sets them once in their user config:

```toml
# ~/.config/moonproof/config.toml
[dev.accounts.alice]
mnemonic = "abandon ... art"
[dev.accounts.bob]
mnemonic = "zoo ... vote"
```

Then any project they `moonproof init` inherits these without needing to declare them again.

Output:

```
$ moonproof faucet --batch --count 3
Funding 3 test accounts (resolved from project moonproof.toml):
  alice    midnight1q...   night=50000  dust=registered (12 utxos)
  bob      midnight1q...   night=50000  dust=registered (12 utxos)
  charlie  midnight1q...   night=50000  dust=registered (12 utxos)
```

If only 2 accounts are declared and `--count 3` is requested, errors with "only 2 accounts declared in [dev.accounts]; either reduce --count or add more accounts." No silent fallback to defaults.

### Why no separate `accounts.json` file

The upstream `midnight-local-dev` pattern is a separate JSON file — a second source of truth alongside `moonproof.toml`. We don't replicate this:

- Two config files invite drift. A user updates accounts in one, forgets the other, and gets confused.
- The upstream's JSON format isn't part of any standard; users don't know what schema they need.
- A project should have **one config file**. Test accounts are project state; they belong in `moonproof.toml`'s `[dev.accounts]` section, layered with the user's defaults, not in a parallel file.

Power users who want full key control use the `keystore = "<name>"` source style — real encrypted keystore, real password, references the keystore by name. The unified config + three source styles covers every legitimate use case.

### `assert_not_mainnet` — cross-cutting primitive

Any subcommand that refuses on mainnet (faucet, `dev reset --volumes`, future fund-loss commands) calls the same helper. Queries chain-id, matches against the binary-baked mainnet constant, refuses on match. Configuration cannot lie about which chain the user is connecting to.

### Named constants in `crates/cli/src/faucet.rs`

| Constant | Value | Methodology source |
|---|---|---|
| `GENESIS_MINT_WALLET_SEED_HEX` | `"00..01"` (32 bytes) | upstream `index.ts:28` |
| `NIGHT_AMOUNT_DEFAULT` | `50_000 * 10^6` smallest units | upstream `funding.ts:18` |
| `MAX_BATCH_COUNT` | `10` | upstream `funding.ts:19` |
| `CANONICAL_TEST_ACCOUNTS` | `[(name, mnemonic); 10]` | moonproof-baked, documented in `tools/canonical-test-accounts.md` |
| `CONTAINER_NAMES` | `["midnight-node", "midnight-indexer", "midnight-proof-server"]` | upstream `network.ts:8` |
| `INDEXER_READY_LOG_PATTERN` | `/starting indexing/` | upstream `network.ts:14` |
| `PROOF_SERVER_READY_LOG_PATTERN` | `"Actix runtime found; starting in Actix runtime"` | upstream `network.ts:13` |

Wallet facade defaults (audited against upstream's `wallet.ts:86-89`):

| Constant | Upstream value | Notes |
|---|---|---|
| `additional_fee_overhead` | `300_000_000_000_000` | exposed via moonproof's `WalletFacade` config |
| `fee_blocks_margin` | `5` | same |

`moonproof doctor --deep harness` reports any divergence between moonproof's defaults and these audited constants.

## `moonproof toolchain` — compactc + zkir version management

- **`install <version>`** — Read pin, download from URL, verify sha256, verify minisign signature, run installer, verify resulting binary.
- **`list`** — Enumerate installed versions. Highlight active.
- **`use <version>`** — Write `~/.compact/active-version`.
- **`verify`** — Re-check every installed toolchain's binary sha256 against its pin.
- **`--from-source <url> --hash <sha256>`** — Documented escape hatch for unrecognized versions. User explicitly takes the risk.

### `tools/upstream-pins.toml`

```toml
[compactc.versions."0.30.0".linux-x64]
url      = "https://github.com/midnightntwrk/compactc/releases/download/compactc-v0.30.0/compactc-installer.sh"
sha256   = "a1b2c3...e5f6"
minisign = "RWQ...signature..."

[compactc.versions."0.30.0".linux-arm64]
url = "..."
sha256 = "..."
minisign = "..."

[compactc.versions."0.30.0".macos-arm64]
url = "..."
sha256 = "..."
minisign = "..."

[compactc.versions."0.30.0".windows-x64]
url = "..."
sha256 = "..."
minisign = "..."

# Patched fork for runtime-ir.json emit. Pinned by commit until upstream merges.
[compactc.versions."0.30.0-runtime-ir.1".linux-x64]
url      = "https://github.com/salamaashoush/compact/archive/<commit>.tar.gz"
sha256   = "..."
minisign = "..."

[images."midnight-node"]
tag    = "0.21.0"
digest = "sha256:<digest>"

[images."indexer-standalone"]
tag    = "4.2.0"
digest = "sha256:<digest>"

[images."proof-server"]
tag    = "7.0.0"
digest = "sha256:<digest>"

[indexer-schema."v4.2.0"]
url      = "https://raw.githubusercontent.com/midnightntwrk/midnight-indexer/v4.2.0/schema-v4.graphql"
sha256   = "..."
minisign = "..."
```

### Signing infrastructure

- **Maintainer key**: `tools/moonproof-pubkey.pub` is committed in tree. Corresponding secret is held offline.
- **CI gate**: every entry in `tools/upstream-pins.toml` with a non-empty `minisign` field is verified against `moonproof-pubkey.pub`. Commits failing verification don't merge.
- **CLI verification**: every consumer (`toolchain install`, `dev pull`, `dev sync-schema`) reads the pin, verifies sha256, verifies minisign signature, and only then consumes the artifact.
- **Helper**: `tools/sign-pin.sh` wraps `minisign -S` for the maintainer's signing flow. Documented in `docs/MAINTAINERS.md`.

## `moonproof doctor`

Single command, diagnoses everything. Industry standard (cargo, rustup, brew, gh, foundry). Subcommand modes:

- `moonproof doctor` — overview, all checks, human format.
- `moonproof doctor --json` — structured output for monitoring.
- `moonproof doctor --deep harness` — detailed harness inspection (container resources, log error patterns, network reachability).
- `moonproof doctor --deep keychain` — verify keychain access, list cached unlocks, validate AAD fingerprints.
- `moonproof doctor --deep toolchain` — verify every installed compactc against its pin.
- `moonproof doctor --deep languages` — list which `init --language` paths are usable.
- `moonproof doctor --deep all` — every deep check.
- `moonproof doctor --fail-on-warn` — exits 1 if any check is yellow.

Sample output:

```
$ moonproof doctor
moonproof v0.1.0 (sha=abc123, built 2026-04-29)
  binary signature verified ✓ (against tools/moonproof-pubkey.pub)

docker / podman:
  bollard connection: unix:///var/run/docker.sock                    ✓
  daemon: Docker 25.0.3                                              ✓

compactc:
  active: 0.30.0-runtime-ir.1                                        ✓
  signature verified                                                 ✓
  zkir + zkir-v3 on PATH                                             ✓

harness:
  config: harness/standalone.yml                                     ✓
  containers: 3/3 healthy
    node:          ws://127.0.0.1:9944        (ok 12ms)
    indexer:       http://127.0.0.1:8088      (ok 8ms)
    proof-server:  http://127.0.0.1:6300      (ok 5ms)
  chain-id: 0x...localdev...                                         ✓

keystores:
  user (~/.moonproof/keystores/):    1 entry: dev (encrypted_seed)
  project (.moonproof/keystores/):    empty

OS keychain:
  backend: macOS Keychain Access                                     ✓
  cached unlocks: 1 (dev — expires in 47m)

network:
  default: localdev (from project moonproof.toml)
  reachable                                                          ✓

shell completions:
  bash: not installed (run `moonproof completions bash > ~/.bash_completion.d/moonproof`)

languages available for `moonproof init`:
  rust         ✓ (template: counter)
  typescript   ✓ (template: counter)
  python       ✗ pending RFC 0001 + RFC 0004
  go           ✗ pending RFC 0001 + RFC 0004
  kotlin       ✗ pending RFC 0001 + RFC 0004
  swift        ✗ pending RFC 0001 + RFC 0004
  csharp       ✗ pending RFC 0001 + RFC 0004
```

## `moonproof config` — layered XDG-compliant

### Layered resolution

When the CLI reads a config value, it walks layers in this priority (highest wins):

1. **CLI flag** (`--network testnet`)
2. **Env var** (`MOONPROOF_DEFAULT_NETWORK=testnet`)
3. **Project config** — `moonproof.toml` walked from `$PWD` up to repo root (first one found wins, mirrors `cargo`'s `Cargo.toml` walk).
4. **User config** — `$XDG_CONFIG_HOME/moonproof/config.toml` (defaults to `~/.config/moonproof/config.toml` on Linux/macOS, `%APPDATA%\moonproof\config.toml` on Windows).
5. **Legacy fallback** — `~/.moonproof/config.toml` (read for backward compat; warning printed; auto-migrated by `moonproof config migrate`).
6. **Built-in default** — coded into the binary.

### Same schema across layers

Every layer uses the same TOML schema. There's no separate "project schema vs user schema" — both files declare the same keys, project just overrides user. This matches how `cargo`, `npm`, and `git` handle layered config.

```toml
# Schema (excerpt). Same in moonproof.toml and ~/.config/moonproof/config.toml.

[project]                          # project layer only — meaningless at user layer
name = "my-counter"
language = "rust"

[networks.localdev]
node_ws = "..."
indexer_http = "..."
chain_kind = "localdev"

[wallet]
default_keystore = "dev"
cache_unlock_in_keychain = true
default_unlock_ttl = "1h"

[dev]
docker_socket = "auto"             # or explicit "unix:///var/run/docker.sock"
log_level = "info"
log_format = "human"               # or "json"

[dev.harness]
# Harness override (rare). The default harness spec ships baked into
# the moonproof binary, signed via tools/upstream-pins.toml. Projects
# only specify entries here when they need to override a specific
# image, in which case image_digest is REQUIRED (no signature
# verification — explicit user opt-out of supply-chain checking).
# Most projects have no [dev.harness] section at all.
#
# Example: pin to an alternate indexer pre-release.
# indexer = { image_pin = "midnightntwrk/indexer-standalone:4.3.0-pre.1", image_digest = "sha256:..." }

[dev.accounts]
# Named test accounts for `moonproof faucet --batch` (and direct ref via --account <name>).
# Three source styles: inline mnemonic | env-sourced | keystore reference.
# `moonproof init` seeds alice + bob with canonical BIP39 test vectors;
# users replace/extend in this file or in their user config.
alice   = { mnemonic = "abandon abandon ... art" }
bob     = { mnemonic = "zoo zoo ... vote" }
charlie = { mnemonic-env = "MOONPROOF_CHARLIE_MNEMONIC" }     # never on disk
dave    = { keystore = "dave" }                                # encrypted keystore

[contracts.counter]
source = "contracts/counter.compact"
```

**Single config file per project.** No `accounts.json`, no `standalone.env`, no `harness/standalone.yml`. The `[dev.harness]` table is the project's only knob if it needs to override the binary-baked harness defaults — which most projects shouldn't.

### Subcommands

- `moonproof config get <key>` — print resolved value + which layer it came from.
- `moonproof config set <key> <value> [--scope project|user]` — write to the named scope.
- `moonproof config unset <key>` — remove from the chosen scope.
- `moonproof config list [--format table|json|toml]` — show all resolved values + their sources.
- `moonproof config path [--scope project|user|effective]` — print config file path(s). `effective` lists every loaded layer in priority order.
- `moonproof config edit [--scope project|user]` — opens `$EDITOR` on the chosen layer.

## Performance budget

Industry-grade CLIs spec cold-start + per-command targets. Ours:

| Phase | Budget |
|---|---|
| Cold start (CLI arg parsing, no I/O) | < 100ms |
| Read-only commands (`config get`, `wallet address`, `keystore list`) | < 500ms |
| `dev status` (3 health probes via bollard, parallel) | < 200ms |
| `keystore new` (Argon2id derive + AES encrypt + atomic write) | < 350ms (Argon2id is the floor; do not optimize down) |
| `keystore unlock` with keychain hit | < 50ms |
| `wallet balance` (sync facade state from indexer) | < 30s on local-dev |
| `dev start` first-run (image pull dominated) | docker-bound; CLI overhead < 2s |
| `doctor` (all checks, parallel) | < 1s with running harness |

Enforced by `criterion` benchmarks under `benches/`. Regressions fail CI.

## Cross-platform support

| Platform | Tier | Notes |
|---|---|---|
| Linux x86_64 (Docker Engine) | 1 | full CI, signed Releases binary |
| Linux x86_64 (Podman) | 1 | full CI via `podman.socket` |
| Linux aarch64 | 1 | full CI, signed Releases binary |
| macOS x86_64 (Docker Desktop) | 1 | full CI, signed Releases binary |
| macOS aarch64 (Apple Silicon, Docker Desktop) | 1 | full CI, signed Releases binary |
| macOS (Colima) | 1 | full CI |
| Windows x86_64 (Docker Desktop) | 1 | full CI, signed Releases binary |
| Windows aarch64 (Docker Desktop) | 1 | builds + ships binary |
| Windows via WSL2 | 1 | treated as Linux |
| Linux (nerdctl / containerd) | 2 | community-supported, no CI |

Tier 1: full CI test matrix on every PR. Tier 2: source builds tested in CI; community-supported configurations.

bollard handles platform differences uniformly — Unix sockets on Linux/macOS, Named Pipes on Windows. The CLI doesn't have OS-specific code paths beyond the keychain bridge (`security-framework` / `secret-service` / `wincred`).

Path handling: `std::path::PathBuf` exclusively. Config dir resolution via `dirs` crate.

## Implementation phasing — single phase, v1 = complete

Per project direction: there is no phase 2. Everything specified above ships in v1.

| Component | Where | Notes |
|---|---|---|
| Keystore format + crypto | extend `crates/keystore/` | Argon2id + AES-256-GCM + AAD + atomic writes + migrate plumbing. `Secret<T>` already lives there. |
| OS keychain integration | extend `crates/keystore/` (`keychain/{macos,linux,windows}.rs` modules) | macOS / Linux / Windows; cfg-gated; single `KeychainBridge` trait. |
| Hardware-wallet signer | DEFERRED | No Midnight Ledger app upstream as of rev 7. CLI flag stays for forward-compat; handler refuses. Re-open when upstream ships. |
| `moonproof` binary | NEW `crates/cli/` | clap router + internal modules (init, dev, wallet/keystore/faucet command surfaces, toolchain, doctor, config, output). Uses `bollard` for Docker; `tracing` for logging. |
| `moonproof init` | `crates/cli/src/init/` | Rust + TypeScript templates working; 5 stubs (Python / Go / Kotlin / Swift / C#). |
| `moonproof dev` | `crates/cli/src/dev/` | bollard pull/start/stop/logs/status/compose-yaml; sync-schema. `DEFAULT_HARNESS_SPEC` Rust constant populated by build.rs from `tools/upstream-pins.toml`. |
| `moonproof wallet` (primary surface) | `crates/cli/src/wallet.rs` | new/import/list/show/rename/delete/unlock/lock/export-pubkeys + address/balance/transfer/register-dust + wallet account add/list/show/remove. |
| `moonproof keystore` (advanced) | `crates/cli/src/commands/keystore.rs` | change-password/migrate/export-seed/verify/path. |
| `moonproof faucet` | `crates/cli/src/faucet.rs` | one command, four modes; chain-id-verified mainnet refusal. |
| `moonproof toolchain` | `crates/cli/src/toolchain/` | install/list/use/verify with full sha256 + minisign signature verification. |
| `moonproof doctor` | `crates/cli/src/doctor.rs` | top-level + `--deep <area>` modes. |
| `moonproof config` | `crates/cli/src/config.rs` | layered XDG resolution; project + user + built-in default; same schema across layers. |
| `moonproof completions` | `crates/cli/src/main.rs` | bash, zsh, fish, PowerShell via `clap_complete`. |
| `tools/upstream-pins.toml` | NEW directory in repo root | initial entries for compactc + images + indexer schema. |
| `tools/moonproof-pubkey.pub` | NEW | maintainer public key in tree. |
| GitHub Releases via cargo-dist | release infra | signed binaries, install.sh script that verifies signature before extracting. |
| CI gate | `.github/workflows/` | verifies pin signatures on every PR. |
| Performance benchmarks | `crates/cli/benches/` | `criterion`. Regressions fail CI. |
| Cross-platform CI | `.github/workflows/` | Linux x64/arm64 (Docker Engine + Podman); macOS x64/arm64 (Docker Desktop + Colima); Windows x64/arm64 (Docker Desktop). |

Exit criterion: a fresh user on any Tier 1 platform can run the 60-second story end-to-end against either Docker or Podman, with the keystore optionally cached in their OS keychain.

After v1 ships, the existing `scripts/*.sh` get a single deletion PR (the scripts have no semantic role anymore — every workflow is a `moonproof` invocation).

## Risks + tradeoffs

### bollard's API churn

bollard's API has historically had breaking changes between minor versions (it auto-generates from the Docker OpenAPI spec). Our code becomes coupled to a specific bollard version.

**Mitigation**: Pin bollard to an exact patch version in `Cargo.toml`. Wrap bollard calls in `crates/cli/src/dev/orchestrator.rs` so a future swap (to `shiplift`, or back to subprocess) is bounded to one module. Subscribe to bollard release notes; bumps are deliberate.

### Vendored harness drifts from upstream

Owning `harness/standalone.yml` ourselves means upstream Midnight node releases don't auto-propagate.

**Mitigation**: Scheduled CI cron (or quarterly manual review) checks `docker.io/midnightntwrk/midnight-node`'s latest tag against our pin and opens an issue if the gap > 60 days. The bump itself is a deliberate signed commit.

### Signing infrastructure overhead

Maintaining a minisign key + signing every pin update costs operational discipline. If the maintainer key is lost, every pin must be re-signed under a new key.

**Mitigation**: `docs/MAINTAINERS.md` documents key management explicitly (offline storage, recovery procedure, annual rotation playbook). `tools/upstream-pins.toml` supports `pubkey_id` per pin so multi-signer / rotation works without re-signing every entry at once.

### OS keychain integration is platform-deep

Three platform-specific crates (`security-framework`, `secret-service`, `wincred`). Each has its own quirks. Adds CI matrix cost.

**Mitigation**: the `crates/keystore/keychain/` module exposes a single `KeychainBridge` trait, three platform impls. `--no-keychain` flag bypasses entirely. Tier 2 platforms can ship without keychain support; users get a clear error pointing at `--no-keychain`.

### Ledger hardware-wallet flow is hard to test in CI

(Moot in rev 7: hardware-wallet signing is deferred until upstream
ships a Midnight Ledger app. When that lands, the original mitigation
applies: mock the Ledger transport in unit tests with canned APDU
responses, gate manual hardware-walking tests under
`--features hardware-wallet-tests`, and treat the `Signer` trait as
the abstraction boundary.)

### A faucet that "just works" hides DUST

`moonproof faucet --keystore <name>` (and `--account` / `--batch`) auto-registers DUST on the recipient. A new user can deploy on local-dev without ever learning DUST exists. They'll hit DUST issues on testnet/mainnet anyway.

**Mitigation**: faucet success output explicitly explains: "registered N NIGHT UTXOs for DUST generation; testnet does not have a faucet that does this for you — you'll need to run `moonproof wallet register-dust` yourself after acquiring NIGHT." Lesson surfaced once at faucet time. `faucet --address <bech32>` (the address-only path) prints the same hint since we can't register on their behalf.

### Keystore format is a long-term commitment

Once users have keystores on disk, breaking the format breaks wallets. **Format is frozen from v1**, no escape hatch.

**Mitigation**: `kind` discriminator allows additive variants (KMS, future device kinds). `version` field in envelope; reader matches version. `moonproof keystore migrate` command exists from v1 for known migration paths. AES-256-GCM + Argon2id are well-studied; we don't invent crypto.

### No telemetry means we don't know what breaks

Bug reports are users' choice. Without telemetry, we won't know which platforms / configurations have rough edges in the wild.

**Mitigation**: Accepted. A privacy-preserving DX (no phone-home) is more valuable than convenient bug-statistics. `moonproof doctor` produces detailed diagnostics that users can paste into an issue. Issue templates make it easy.

## Open questions

1. **`moonproof.toml` walk depth** — like cargo, walk from `$PWD` up to repo root. What if there's no repo root (user runs `moonproof` outside any project)? Lean: fall back to user config + built-in defaults; print a hint that `moonproof init` would scaffold a project.
2. **Keychain item naming when multiple moonproof projects exist** — service `org.moonproof.cli` + account `<keystore_name>` collides if two projects both have a `dev` keystore. Lean: prefix with project hash (sha256 of project root path, first 8 chars). Document in §OS keychain.
3. **bollard connection failure UX** — if no Docker/Podman socket is reachable, we fail at `dev start`. Should `moonproof doctor` proactively check this? Lean: yes, and `moonproof init` runs `doctor` at the end as a smoke test.
4. **Ledger app — Midnight Ledger app is not published upstream as of rev 7.** Verified 2026-04-29: `LedgerHQ/app-midnight` returns 404; public Ledger / Midnight statements describe support as "announced, timeline being finalized" with no signable artefact. Resolution: marked Ledger integration **deferred / not planned for v1**. CLI keeps `wallet import --from hardware` reserved (forward-compat); handler refuses with a clear "Midnight Ledger app not yet published" error. Re-open this slice when upstream ships an app.
5. **Cross-platform completions install** — bash/zsh/fish completions go to known directories on Linux/macOS; on Windows, PowerShell profiles. Lean: `moonproof completions install` does the right thing per-platform; documentation in `init` output.

## Decision log

| Date | Decision | Rationale |
|---|---|---|
| 2026-04-25 | Drafted as RFC 0002 | "No external scripts" was the original framing. |
| 2026-04-25 | Three-crate split (cli, cli-core, keystore) | Capabilities reachable from non-CLI hosts. |
| 2026-04-25 | KDF: Argon2id (m=64MiB, t=3, p=1) | RFC 9106 + OWASP 2024+. scrypt at original parameters is brute-forceable on consumer GPUs. |
| 2026-04-25 | Keystore plaintext is BIP39 seed, not mnemonic | Mnemonic export is a separate ceremony; encrypted blob shouldn't double as paper-grade backup. |
| 2026-04-25 | AES-GCM AAD binds keystore metadata | Defeats KDF-downgrade attacks via tampered backup files. |
| 2026-04-25 | `Secret<T>` newtype as foundational primitive | RFC 0001's FFI-secret rule needs a Rust-side type that zeroizes on drop. |
| 2026-04-25 | Compactc installer hardened with sha256 + minisign + in-tree allowlist | `--accept` flag was consent theatre; pinned hash + signed allowlist is the real safety boundary. |
| 2026-04-25 | Mainnet refusal verified by chain-id query | Config-name refusal can be bypassed by malicious `moonproof.toml`. |
| 2026-04-25 | `--password-file` guardrails | Closes the "tutorial follower runs `git add . && git push`" attack class. |
| 2026-04-29 (rev 2) | Drop midnight-local-dev as a sync source | We vendor `harness/standalone.yml` ourselves; no upstream sync. |
| 2026-04-29 (rev 2) | Reframe RFC around dev workflow, not script migration | Real goal is hassle-free dev workflow; scripts are implementation detail. |
| 2026-04-29 (rev 2) | `moonproof init` lives in 0002, designed for multi-language extension | Entry point of the workflow lives where the workflow does. |
| 2026-04-29 (rev 2) | Subcommand renamed `env` → `dev` | Reads as "your dev environment"; aligns with foundry/hardhat/soroban-cli conventions. |
| 2026-04-29 (rev 3) | **bollard for Docker orchestration, not subprocess** | Programmatic API access; native async; better error surfacing; uniform across Docker/Podman/Colima/Docker Desktop. |
| 2026-04-29 (rev 3) | **OS keychain integration in v1, no separate agent** | Native platform secret stores (Keychain Access / Secret Service / Credential Manager) replace `ssh-agent`-style daemons. Better security guarantees, no daemon lifecycle to manage. |
| 2026-04-29 (rev 3) | **Ledger hardware-wallet support in v1; Trezor explicitly out** | Ledger is the dominant hardware wallet on Midnight's user base. Trezor's protocol is significantly different and adds disproportionate complexity for v1. |
| 2026-04-29 (rev 7) | **Ledger integration deferred — no upstream Midnight Ledger app exists** | Verified `LedgerHQ/app-midnight` is 404; public statements describe support as "announced, timeline being finalized." Shipping a Rust signer against an unspecified APDU protocol would be a stub. CLI keeps the `--from hardware` flag reserved (forward-compat); handler refuses with a clear error pointing at the upstream tracking URL. Re-open when upstream ships. |
| 2026-04-29 (rev 3) | **No AWS KMS / GCP / Vault adapters in v1** | `kind` discriminator allows them additively (no format break needed) but no adapter ships. Production-grade users can add them post-v1 without RFC churn. |
| 2026-04-29 (rev 3) | **No Homebrew / Scoop / system package managers** | `cargo install` + signed GitHub Releases binaries cover the install paths. Tap maintenance + per-PM signing infrastructure is operational overhead we're not taking on. |
| 2026-04-29 (rev 3) | **No `self-update` in any form** | Users update via `cargo install --force` or new GitHub release downloads. Auto-update mechanisms add attack surface without strong justification. |
| 2026-04-29 (rev 3) | **No telemetry, ever** | moonproof never phones home. Privacy-preserving DX > convenient bug-statistics. |
| 2026-04-29 (rev 3) | **Layered XDG-compliant config: same schema across layers** | Project `moonproof.toml` (PWD walk) > user `~/.config/moonproof/config.toml` > legacy `~/.moonproof/config.toml` (auto-migrated) > defaults. Matches cargo / npm / git conventions. |
| 2026-04-29 (rev 3) | **Format frozen from v1** | No "we might break it pre-1.0" caveat. Future format additions are additive via `kind` discriminator and `version` field. Migrations are explicit via `moonproof keystore migrate`. |
| 2026-04-29 (rev 3) | **Single implementation phase: v1 = complete** | No "phase 2" / "deferred." Every feature specified ships in v1. |
| 2026-04-29 (rev 3) | **Tier 1 cross-platform includes Linux+Podman, native Windows x64/arm64** | bollard supports Podman via `podman.socket` for free; Windows arm64 binaries via cargo-dist are cheap to ship. |
| 2026-04-29 (rev 3) | **`moonproof.toml` (project) and user config share the schema** | One schema, two files. Mirrors cargo's `Cargo.toml` + `~/.cargo/config.toml`. |
| 2026-04-29 (rev 4) | **Hybrid log-tail + HTTP readiness probes, not HTTP-everywhere** | Audit of `midnight-local-dev/src/network.ts` revealed that `proof-server` and `indexer-standalone` don't expose HTTP `/health`; readiness is signaled via log lines. testcontainers' `Wait.forLogMessage` strategy is what's actually been load-tested. moonproof mirrors this via bollard's `logs()` stream + regex match. HTTP probe stays for the node + for application-level reachability checks in `doctor`. |
| 2026-04-29 (rev 4) | **Faucet split into three subcommands** | Audit of `midnight-local-dev/src/funding.ts` revealed two distinct funding paths: NIGHT-only by Bech32 address (no recipient keys → can't register DUST) vs. NIGHT+DUST when recipient keys are known (mnemonic file or moonproof keystore). moonproof exposes both honestly: `faucet send` (NIGHT only), `faucet fund-keystore` (NIGHT+DUST on managed keystore), `faucet fund-batch` (NIGHT+DUST on a batch of named mnemonics, mirroring upstream's `accounts.json` format). |
| 2026-04-29 (rev 4) | **`accounts.example.json` shipped in `init` template** | Upstream's bulk-funding flow uses a JSON file with named mnemonics; we ship the same shape committed (canonical `abandon...art` / `zoo...vote` test mnemonics) plus `.gitignore` covering the active `accounts.json` variant. |
| 2026-04-29 (rev 4) | **`standalone.env` documented as a first-class artifact** | The indexer requires `APP__INFRA__SECRET` etc. Original RFC text omitted this file. It ships in tree alongside `standalone.yml`. |
| 2026-04-29 (rev 4) | **Image registry corrected to Docker Hub (`midnightntwrk/...`)** | Original RFC wrote `ghcr.io/midnight-ntwrk/...`; moonproof's actual vendored YAML (and upstream) uses Docker Hub. |
| 2026-04-29 (rev 4) | **Container readiness primitives + wallet sync helpers** | Rust-side equivalents of upstream's `isNetworkRunning` / `freshStart` / `waitForSync` / `waitForFunds` / `waitForDust`. Originally proposed for a `cli-core` library (rev 6 collapsed this — they're internal cli-binary modules now). |
| 2026-04-29 (rev 4) | **Audited named constants** | `GENESIS_MINT_WALLET_SEED_HEX`, `NIGHT_AMOUNT_DEFAULT` (50_000 * 10^6), `MAX_ACCOUNTS` (10), wallet facade defaults `additional_fee_overhead` / `fee_blocks_margin`. `moonproof doctor --deep harness` reports any divergence between moonproof defaults and these audited upstream values. |
| 2026-04-29 (rev 5) | **Single project config file: `moonproof.toml`** | No separate `accounts.json`, no `standalone.env`, no `harness/standalone.yml` in user projects. The user owns one file. Mnemonics, harness env, harness pins all consolidated. Upstream's multi-file pattern is bad design — replicating it would just spread the badness. |
| 2026-04-29 (rev 5) | **Harness spec lives in the moonproof binary, signed via `tools/upstream-pins.toml`** | Image pins, env, healthchecks bake into the binary as a Rust constant (`DEFAULT_HARNESS_SPEC`). Projects don't carry copies; bumps land via signed moonproof commits + binary releases. Projects can override specific entries via `[dev.harness]` in `moonproof.toml`, but doing so requires `image_digest` explicitly (no signature verification — explicit user opt-out of supply-chain checking, deliberately friction-loaded). Eliminates per-project drift. |
| 2026-04-29 (rev 5) | **Faucet collapsed into one command with mode flags** | `moonproof faucet [--keystore <name> \| --address <bech32> \| --batch [--count N]]`. Users think "fund this thing," not "which faucet subcommand do I need." Three subcommands → one with mutually-exclusive target flags. Mode is chosen by which flag is set. |
| 2026-04-29 (rev 5) | **Test accounts declared in `moonproof.toml` `[dev.accounts]`, not in a separate file and not hardcoded in the binary** | No `accounts.json` (one config file per project). No binary-baked account list (users configure their own test identities). Three source styles per account: inline `mnemonic` (BIP39 test vectors), `mnemonic-env` (env-sourced; never on disk in tree), `keystore` (encrypted, password-protected). `init` template seeds `alice` and `bob` with canonical BIP39 test vectors so `--batch` works out of the box; users edit / replace / extend at will. Layered XDG resolution lets a user's `~/.config/moonproof/config.toml` carry default accounts inherited by every project. |
| 2026-04-29 (rev 5) | **`moonproof dev compose-yaml`: emit docker-compose for ad-hoc debugging** | Power users sometimes want a `.yml` they can pipe into `docker compose up -f -` when our binary is broken. The CLI emits one on demand from the binary-baked spec. Read-only for inspection. Not used by `dev start`. |
| 2026-04-29 (rev 5) | **Don't replicate upstream's bad design** | Where upstream (`midnight-local-dev`) has design flaws — multi-file project state, plaintext mnemonics in committed JSON, scripts as the only interface — moonproof provides the same functionality in a better shape: one config file, binary-baked test accounts, typed CLI with bollard. Methodology is borrowed; the design is owned. |
| 2026-04-29 (rev 6) | **One new crate (`crates/cli/`), not five** | Audit of existing workspace: `crates/keystore/` already ships `Secret<T>` and explicitly declares itself as the v0 surface for an RFC 0002 superset; `crates/wallet/` already ships HD / facade / balancer. The original "five new crates" sketch was over-engineering. Honest delta: extend `crates/keystore/` (new modules: `format.rs`, `kdf.rs`, `cipher.rs`, `seed.rs`, `migrate.rs`, `keychain/{macos,linux,windows}.rs`); extend `crates/wallet/` (new modules: `signer.rs`, `ledger.rs`); add ONE new crate `crates/cli/` for the binary. The proposed `cli-core` library was YAGNI (RFC 0001 wants `moonproof-runtime`, not CLI ops); proposed `keychain-bridge` / `ledger-bridge` standalone crates each had one consumer and added boilerplate without benefit. |

## Cross-references

- [`docs/RULES.md`](../RULES.md) — §1, §3, §6, §9, §11, §14.
- [`docs/VISION.md`](../VISION.md) — moonproof scope and current status.
- [`docs/HANDOVER.md`](../HANDOVER.md) — current dev workflow this RFC replaces.
- [`docs/rfcs/0001-multi-language-ffi-bridges.md`](0001-multi-language-ffi-bridges.md) — UniFFI bindings. Non-Rust `init --language` paths come alive as 0001 ships.
- [`docs/rfcs/0003-dapp-framework.md`](0003-dapp-framework.md) — `MoonproofClient` SDK + `build/deploy/call/test/watch`. Builds on this RFC's keystore + harness primitives.
- [`docs/rfcs/0004-contract-codegen.md`](0004-contract-codegen.md) — per-contract typed bindings. Per-language `init` templates pair with 0004's per-language code generation.
- [`harness/standalone.yml`](../../harness/standalone.yml) — moonproof-owned vendored harness. Authored, not synced.
- [`tools/upstream-pins.toml`](../../tools/upstream-pins.toml) — single source of truth for external artifact pins.
- [`tools/moonproof-pubkey.pub`](../../tools/moonproof-pubkey.pub) — minisign public key for verifying pin signatures.
- [`crates/wallet/src/hd.rs`](../../crates/wallet/src/hd.rs) — `HDWallet::from_seed` / `from_mnemonic`, the primitives `moonproof keystore` builds on.
- [`crates/wallet/src/testing.rs`](../../crates/wallet/src/testing.rs) — `FundedTestWallet::genesis(...)`, the primitive `moonproof faucet send` uses.

### Methodology references — upstream `midnight-local-dev`

Audited as **prior art for technique, not for adopting versions**. moonproof owns its image pins; the upstream scripts are read for the workflow choices that work under load.

- [`midnight-local-dev/src/index.ts`](https://github.com/midnightntwrk/midnight-local-dev/blob/main/src/index.ts) — top-level lifecycle: detect-or-start network, init master wallet from genesis seed, register DUST, interactive funding menu. moonproof's CLI replicates the lifecycle with non-interactive subcommands.
- [`midnight-local-dev/src/funding.ts`](https://github.com/midnightntwrk/midnight-local-dev/blob/main/src/funding.ts) — `fundFromConfigFile` (mnemonic-list batch, NIGHT + DUST register) and `fundFromPublicKeys` (Bech32-list, NIGHT only). moonproof's `faucet --batch` and `faucet --address` provide the same functionality with better DX (single command, target-flag selection, no separate `accounts.json` file). `NIGHT_AMOUNT = 50_000 * 10^6`, `MAX_ACCOUNTS = 10` lifted as constants.
- [`midnight-local-dev/src/wallet.ts`](https://github.com/midnightntwrk/midnight-local-dev/blob/main/src/wallet.ts) — wallet derivation chain (`HDWallet.fromSeed` → `selectAccount(0).selectRoles([Zswap, NightExternal, Dust]).deriveKeysAt(0)`); `waitForSync` / `waitForFunds` RxJS-based readiness; `registerNightForDust` recipe (filter unregistered UTXOs, build + finalize + submit). moonproof's wallet sync helpers in `crates/cli/src/wallet.rs` are tokio Stream equivalents that wrap the existing `crates/wallet/` facade.
- [`midnight-local-dev/src/network.ts`](https://github.com/midnightntwrk/midnight-local-dev/blob/main/src/network.ts) — testcontainers-based harness orchestration; `Wait.forLogMessage` readiness signals for proof-server (`Actix runtime found; starting in Actix runtime`) and indexer (`/starting indexing/`); HTTP `/health` for node. moonproof's `crates/cli/src/dev/orchestrator.rs` mirrors via bollard.
- [`midnight-local-dev/src/config.ts`](https://github.com/midnightntwrk/midnight-local-dev/blob/main/src/config.ts) — endpoint URLs (`http://127.0.0.1:9944`, `http://127.0.0.1:8088/api/v3/graphql`, `http://127.0.0.1:6300`) and the `'undeployed'` network ID for local-dev. moonproof targets `/api/v4/graphql` (current indexer version).
- [`midnight-local-dev/standalone.yml`](https://github.com/midnightntwrk/midnight-local-dev/blob/main/standalone.yml) — service shape + healthcheck definitions. moonproof's `harness/standalone.yml` follows the same shape with our own pinned image tags.
- [`midnight-local-dev/standalone.env.example`](https://github.com/midnightntwrk/midnight-local-dev/blob/main/standalone.env.example) — indexer environment variables (`APP__INFRA__NODE__URL`, `APP__INFRA__SECRET`, etc.). moonproof ships `harness/standalone.env`.
- [`midnight-local-dev/accounts.example.json`](https://github.com/midnightntwrk/midnight-local-dev/blob/main/accounts.example.json) — bulk-funding mnemonic format. moonproof's `init` template ships an identical file as `accounts.example.json`.
- [`bollard`](https://github.com/fussybeaver/bollard) — Rust Docker daemon API client. Replaces the `docker compose` subprocess.
- [`security-framework`](https://github.com/kornelski/rust-security-framework) — macOS Keychain Access bridge.
- [`secret-service`](https://github.com/hwchen/secret-service-rs) — Linux Secret Service / libsecret bridge.
- [`wincred`](https://github.com/wincred/wincred-rs) (or [`windows-rs`](https://github.com/microsoft/windows-rs)) — Windows Credential Manager bridge.
- [`ledger-transport-hid`](https://github.com/Zondax/ledger-rs) — Ledger HID transport for Rust.
- [Anchor — `anchor test`](https://www.anchor-lang.com/docs/installation), [Foundry — `anvil`](https://getfoundry.sh/getting-started/first-steps), [Hardhat Network](https://v2.hardhat.org/hardhat-runner/docs/getting-started), [Soroban CLI](https://developers.stellar.org/docs/build/smart-contracts/getting-started/setup), [Stripe CLI](https://stripe.com/docs/stripe-cli) — prior art for various subcommand shapes, completion install patterns, and `doctor`-class diagnostics.
- [`cargo-dist`](https://github.com/axodotdev/cargo-dist) — release tooling already wired into `dist-workspace.toml`. Used for signed GitHub Releases.
