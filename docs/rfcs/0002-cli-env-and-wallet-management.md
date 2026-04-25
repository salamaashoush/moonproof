# RFC 0002 — CLI environment and wallet management

| Status | Draft |
|---|---|
| Author | (pending) |
| Created | 2026-04-25 |
| Phase | Parallel to RFC 0003 (dapp framework) |
| Supersedes | — |

## Summary

Fold the existing `scripts/*.sh` shell helpers and the missing wallet/keystore/faucet workflow into first-class `moonproof` CLI subcommands. After this RFC lands, a developer goes from a fresh checkout to a deployed, called, observable contract using nothing but `moonproof` invocations — no `bash scripts/*.sh`, no hand-rolled wallet derivation snippets, no copy-paste from the README.

Concretely the CLI grows three subcommand groups:

- **`moonproof env`** — `up`, `down`, `status`, `logs`, `reset`, `pull`, `sync`. Replaces the current `scripts/start-local-dev.sh`, `stop-local-dev.sh`, `local-dev-status.sh`, `reset-local-dev.sh`, and `sync-local-dev.sh` + `sync-indexer-schema.sh` shell scripts.
- **`moonproof keystore`** — `new`, `import`, `export-seed`, `export-pubkeys`, `list`, `delete`, `change-password`. Manages BIP39 mnemonics + encrypted keystore JSON files in `.moonproof/keystores/`.
- **`moonproof wallet`** — `address`, `balance`, `transfer`, `register-dust`. Day-to-day wallet operations against any configured network.
- **`moonproof faucet`** — `send <addr> [amount]`. Local-dev convenience: drives a transfer from the genesis-seed wallet to fund a target address with NIGHT (and registers it for dust generation in one shot).
- **`moonproof contract`** — wraps `compactc` invocation with version-pinned toolchain selection (replaces `scripts/compile-fixtures.sh`).

The CLI surface from RFC 0003 (`moonproof new / build / deploy / call / test / watch`) stays untouched — this RFC is additive within the same `moonproof` binary.

## Motivation

### "No external scripts" closes the loop on RFC 0003's promise

RFC 0003 claims the framework handles "the full development cycle from code to deploy." That claim leaks today: a real cycle is `bash scripts/start-local-dev.sh && moonproof build && moonproof deploy && bash scripts/stop-local-dev.sh`. Two of the four steps are bash scripts the developer has to remember exist. Either the framework owns the env lifecycle or it doesn't — half-ownership is a documentation burden in disguise.

### The scripts are already wrappers around tools the CLI already has access to

Every shell script in `scripts/` does one of three things:

1. **Wraps `docker compose` against `harness/standalone.yml`** — `start-local-dev.sh:42`, `stop-local-dev.sh`, `reset-local-dev.sh:41`.
2. **Curls a URL and parses JSON** — `local-dev-status.sh:12-37`, `start-local-dev.sh:51-86` (health probes), `sync-local-dev.sh:34-49` (vendor refresh).
3. **Walks a filesystem and shells out** — `compile-fixtures.sh:50-57` (compactc invocation across fixtures).

None of those are anything Rust can't do — and arguably should do, since `moonproof-indexer-client` already ships an HTTP client, `moonproof-cli` will already ship subprocess management for `cargo`/`compactc`, and `tokio::process::Command` plus `bollard` (or just `tokio::process::Command` invoking the `docker` CLI) is a reasonable docker-compose driver. The shell scripts exist because they were the fastest path; this RFC argues they were never the right path.

### Wallet/keystore management is a gap, not a fix

There is no script to fix here — wallet construction is currently inlined in every dapp, hand-written from `HDWallet::from_seed` (`crates/wallet/src/hd.rs:115`) or `from_mnemonic` (`hd.rs:126`). `example-counter/counter-cli/src/api.ts:290-307` derives keys from a hex seed; `example-bboard/bboard-cli/src/wallet-utils.ts` does the same dance with slightly different choices. Every dapp re-implements the same flow.

The framework's job is to stop developers re-implementing the same wallet flow. A `moonproof keystore new` that produces a BIP39 mnemonic + encrypted JSON file at a documented path is the obvious primitive. With it, RFC 0003's `MoonproofClient::builder().wallet_from_keystore(...)` becomes the recommended path — and the `MIDNIGHT_SEED_HEX` env-var fallback becomes a CI-only convenience instead of the default.

### Faucet and dust-registration are local-dev paper cuts

Today, funding a fresh wallet on local-dev means:

1. Start the harness (`scripts/start-local-dev.sh`).
2. Find the genesis-seed wallet's `0x00..01` constant by reading the codebase.
3. Hand-write a Rust binary that derives the genesis wallet, builds a transfer to the target address, signs, balances dust, submits.
4. Wait for in-block.
5. Build *another* binary (or reuse the same with a different mode) that registers the new wallet's NIGHT UTXOs for dust generation.

`midnight-local-dev`'s upstream TS package (`midnight-local-dev/src/funding.ts:1-20`) ships this as `fundFromConfigFile` with `NIGHT_AMOUNT = 50_000n * 10n**6n` and `MAX_ACCOUNTS = 10`. Moonproof has nothing equivalent. `moonproof faucet send <addr>` plus `moonproof wallet register-dust` would make a fresh local-dev workspace usable in one minute instead of one hour.

### Compactc version management is a second paper cut

`scripts/compile-fixtures.sh:30-44` carries 15 lines of comments explaining why `~/.compact/bin/compactc` is broken and how to find the real binary under `~/.compact/versions/<version>/<triple>/`. That logic belongs in one place that *every* call to `compactc` goes through — which means inside `moonproof contract build` (already promised by RFC 0003) plus a `moonproof contract toolchain` set of subcommands for installing / selecting / listing versions.

## Non-goals

- **Replacing `cargo`.** `moonproof env`, `moonproof keystore`, and `moonproof wallet` are CLI wrappers; `moonproof build` and `moonproof test` (RFC 0003) still shell out to `cargo`. We do not vendor a build system.
- **Mainnet faucet.** `moonproof faucet send` is local-dev-only. On testnet, the CLI prints the faucet's URL (`https://faucet.preprod.midnight.network/`) and exits — same UX as today, just less friction. On mainnet, the subcommand refuses to run.
- **Embedded docker daemon.** The CLI shells out to the user's installed `docker` / `docker compose`. We do not bundle docker, runc, or a VM. Users without docker get a clear error and a pointer to install instructions.
- **A wallet GUI.** This RFC stays terminal-only. A future RFC could ship a TUI or browser-based wallet manager; not this one.
- **Cross-platform hardware-wallet integration.** No Ledger / Trezor support in v1. The keystore format is designed to be hardware-wallet-friendly (signing happens via an injectable trait per RFC 0003), but actual integration is a follow-up.
- **Replacing `~/.compact/...` with our own toolchain manager.** `moonproof contract toolchain install <version>` writes into `~/.compact/versions/...` so it stays interoperable with anyone using upstream tooling. We don't fork the toolchain.

## Background — what scripts/ does today

Quoting current behavior, file-by-file, so the RFC's claims are auditable.

### `scripts/start-local-dev.sh` (95 LOC)

Picks `docker compose` vs legacy `docker-compose` (`start-local-dev.sh:31-38`), brings up `harness/standalone.yml` (`:42`), then polls three URLs with curl until they respond (`:51-86`). Default URLs: `http://127.0.0.1:9944/health` (node), `http://127.0.0.1:6300/health` (proof-server), and a POST GraphQL introspection probe at `http://127.0.0.1:8088/api/v4/graphql` (`:70-86`). 180s timeout per service.

### `scripts/local-dev-status.sh` (43 LOC)

Same three URL probes, no compose action, exit 0/1 based on reachability. Used by tests' `require_local_dev` (`crates/test-fixtures/src/lib.rs`) and recommended in `HANDOVER.md:25-26` as the "is the harness up" check.

### `scripts/stop-local-dev.sh` (26 LOC)

`docker compose -f standalone.yml down`. That's it.

### `scripts/reset-local-dev.sh` (49 LOC)

`down --volumes --remove-orphans` (`reset-local-dev.sh:41`) followed by `start-local-dev.sh`. The volume wipe is critical: `midnight-node` persists chain DB in a Docker volume, and tests that consume dust become non-idempotent after a single run (`reset-local-dev.sh:5-13`).

### `scripts/sync-local-dev.sh` (78 LOC)

Curls `standalone.yml` + `standalone.env.example` from `midnightntwrk/midnight-local-dev` at a given ref (default `main`), validates the fetched files contain expected services + env keys (`sync-local-dev.sh:40-49`), rewrites the env_file reference to match the local rename (`:53`), prepends a "vendored from" header, and writes to `harness/`.

### `scripts/sync-indexer-schema.sh` (56 LOC)

Curls `schema-v4.graphql` from `midnightntwrk/midnight-indexer` at the default `v4.2.0` ref (`sync-indexer-schema.sh:23`) — pinned to match the harness's `indexer-standalone:4.2.0` image. Validates the fetched file looks like a GraphQL schema (`:41`), writes to `crates/indexer-client/graphql/schema.graphql`.

### `scripts/compile-fixtures.sh` (63 LOC)

Walks `crates/test-fixtures/contracts/**/*.compact` (`:50-57`), finds the newest installed compactc under `~/.compact/versions/<version>/<triple>/compactc.bin` (`:32-40`), prepends that directory to PATH (since compactc shells out to `zkir` from the same directory — `:43-44`), and invokes the binary on each source.

### Total

410 LOC across 7 shell scripts. Every line is a CLI surface waiting to be promoted into the binary that already wraps the rest of the workflow.

## Proposed architecture

### Subcommand tree

```
moonproof
├── new                            # RFC 0003 — scaffold a project
├── build                          # RFC 0003 — compactc + cargo build
├── deploy                         # RFC 0003 — deploy a contract
├── call                           # RFC 0003 — invoke a circuit
├── test                           # RFC 0003 — run integration tests
├── watch                          # RFC 0003 — re-run on file changes
│
├── env                            # THIS RFC
│   ├── up                         #   replaces start-local-dev.sh
│   ├── down                       #   replaces stop-local-dev.sh
│   ├── status                     #   replaces local-dev-status.sh
│   ├── reset                      #   replaces reset-local-dev.sh
│   ├── logs <service>             #   docker compose logs wrapper
│   ├── pull                       #   docker compose pull (image refresh)
│   └── sync                       #   replaces sync-local-dev.sh + sync-indexer-schema.sh
│
├── keystore                       # THIS RFC
│   ├── new <name>                 #   generate BIP39 + encrypted JSON
│   ├── import <name>              #   import from mnemonic / hex / file
│   ├── export-seed <name>         #   reveal mnemonic (gated, --confirm)
│   ├── export-pubkeys <name>      #   public addresses + xpub
│   ├── list                       #   enumerate known keystores
│   ├── delete <name>              #   remove (with --confirm)
│   └── change-password <name>     #   re-encrypt under new password
│
├── wallet                         # THIS RFC
│   ├── address [--keystore <n>]   #   print bech32 addresses
│   ├── balance                    #   NIGHT + DUST balances, all sub-wallets
│   ├── transfer <addr> <amount>   #   submit a transfer
│   └── register-dust              #   register NIGHT UTXOs for DUST generation
│
├── faucet                         # THIS RFC (local-dev only)
│   └── send <addr> [amount]       #   transfer NIGHT from genesis-seed wallet
│
└── contract                       # THIS RFC
    ├── compile [path]             #   replaces compile-fixtures.sh
    └── toolchain
        ├── install <version>      #   download compactc tarball
        ├── list                   #   enumerate installed versions
        └── use <version>          #   set active version (writes a marker)
```

### Crate layout

This RFC adds two crates and extends one.

```
moonproof/
├── crates/
│   ├── cli/                  ← extended (RFC 0003 introduced this)
│   │   └── src/
│   │       ├── main.rs       ← clap subcommand router
│   │       ├── env.rs        ← THIS RFC: env up/down/status/reset/logs/pull/sync
│   │       ├── keystore.rs   ← THIS RFC: keystore subcommands
│   │       ├── wallet.rs     ← THIS RFC: wallet subcommands
│   │       ├── faucet.rs     ← THIS RFC: faucet subcommand
│   │       └── contract.rs   ← THIS RFC: contract compile + toolchain
│   │
│   ├── docker-harness/       ← THIS RFC: docker-compose driver
│   │   └── src/lib.rs        ← invokes `docker compose` against harness/standalone.yml,
│   │                            health-polls services, parses logs streams.
│   │
│   └── keystore/             ← THIS RFC: wallet keystore format + crypto
│       └── src/lib.rs        ← BIP39 mnemonic + encrypted JSON read/write
│                                using AES-256-GCM + scrypt KDF (matching upstream TS
│                                level-private-state-provider conventions where possible).
```

`docker-harness` and `keystore` are separate crates — not folded into `cli` — for the same reason `moonproof-app-sdk` is separate from `moonproof-cli` in RFC 0003: the underlying capabilities should be reachable from a non-CLI host. A long-lived service that wants to manage its own harness lifecycle (e.g., a CI runner orchestrating ephemeral test networks) should depend on `moonproof-docker-harness` directly without pulling in clap.

### Layer boundaries

```
                                ┌──────────────────┐
                                │  moonproof CLI   │
                                └────────┬─────────┘
                                         │
                ┌────────────────────────┼──────────────────────────────┐
                │                        │                              │
                ▼                        ▼                              ▼
     ┌──────────────────┐     ┌─────────────────────┐      ┌────────────────────┐
     │  moonproof-      │     │  moonproof-app-sdk  │      │  moonproof-        │
     │  docker-harness  │     │  (RFC 0003)         │      │  keystore          │
     └──────────┬───────┘     └──────────┬──────────┘      └─────────┬──────────┘
                │                        │                            │
                │ docker / docker-compose│                            │
                │                        │                            │
                ▼                        ▼                            ▼
       ┌─────────────────┐    ┌─────────────────────┐      ┌──────────────────┐
       │ user's docker   │    │  moonproof-runtime  │      │  moonproof-      │
       │ daemon          │    │  (existing)         │      │  wallet::hd      │
       └─────────────────┘    └─────────────────────┘      │  (existing)      │
                                                           └──────────────────┘
```

`moonproof-docker-harness` and `moonproof-keystore` are leaf crates (no dependency on the SDK or runtime). The CLI composes them with the SDK to deliver each subcommand.

## Component detail

### `moonproof env` — docker-compose lifecycle

#### `moonproof env up`

Replaces `scripts/start-local-dev.sh`. Behavior:

1. Locate `harness/standalone.yml` relative to either `moonproof.toml` (if running inside a project — RFC 0003 schema) or the moonproof source tree's vendored path.
2. Detect `docker compose` (plugin) vs `docker-compose` (legacy) — same precedence as `start-local-dev.sh:31-38`.
3. Run `docker compose -f standalone.yml up -d`.
4. Health-poll node, proof-server, and indexer with the same 180s/2s deadlines. Indexer probe sends the GraphQL introspection POST — match `start-local-dev.sh:70-86` byte-for-byte.
5. On success, print the three URLs + the genesis-seed reminder.
6. On failure, surface which service failed and dump that service's last 50 log lines.

Flags:
- `--detach / --foreground` — default detach.
- `--no-wait` — skip health probes (CI shortcut for piped commands).
- `--harness <path>` — override the `standalone.yml` location for users not in a moonproof project.

#### `moonproof env down [--volumes]`

`docker compose -f standalone.yml down` (default: containers only). `--volumes` adds `--volumes --remove-orphans` to wipe chain state — same as `reset-local-dev.sh:41` minus the auto-restart. `moonproof env reset` is the auto-restart variant.

#### `moonproof env status`

Replaces `scripts/local-dev-status.sh`. Same three probes, same exit codes (0 = all up, 1 = any down). Output is structured (table by default; `--json` for machine consumption).

#### `moonproof env reset`

`down --volumes` + `up`. Identical semantics to `reset-local-dev.sh`.

#### `moonproof env logs [<service>] [--follow] [--tail <n>]`

`docker compose -f standalone.yml logs <service>`. Three named services valid: `node`, `indexer`, `proof-server`. With no service, multiplexes all three with prefixes. Modeled after `kubectl logs` UX.

#### `moonproof env pull`

`docker compose -f standalone.yml pull`. Useful after a `moonproof env sync` that bumps image tags — old images stay cached but pinned tags resolve to the new digests.

#### `moonproof env sync [<ref>]`

Combines `sync-local-dev.sh` + `sync-indexer-schema.sh` into one transactional refresh. Behavior:

1. Curl `standalone.yml` + `standalone.env.example` from `midnightntwrk/midnight-local-dev@<ref>`. Default ref: `main`.
2. Curl `schema-v4.graphql` from `midnightntwrk/midnight-indexer@<schema-ref>`, where `<schema-ref>` is **derived from the new `standalone.yml`'s `indexer-standalone:<tag>` line** (today: `4.2.0`). This eliminates the cross-file pin drift that `sync-indexer-schema.sh:21-23` warns about and that VISION.md "Indexer schema / harness version lockstep" lessons-learned section calls out.
3. Validate fetched files (compose declares all three services; env file has `APP__INFRA__NODE__URL`; schema declares `type Query`). Same checks as the existing scripts.
4. Write all three files atomically — either all three succeed or none get written. Rollback on any validation failure.
5. Optionally run `cargo check -p moonproof-indexer-client` to verify codegen still compiles. Off by default; gated on `--check`.

This is the change with the highest leverage in the RFC: today the schema-vs-harness drift is a foot-gun (`VISION.md:288-291` calls out two failure modes — runtime field-not-found errors and `BlockOffset` u32 overflow). Pulling both refreshes through one transaction eliminates that class of bug.

### `moonproof keystore` — encrypted wallet storage

#### Storage format

Keystores live at `.moonproof/keystores/<name>.json` for project-scoped wallets and `~/.moonproof/keystores/<name>.json` for user-global. Format:

```json
{
  "version": 1,
  "kind": "encrypted_seed",
  "name": "alice",
  "created_at": "2026-04-25T12:00:00Z",
  "kdf": {
    "algorithm": "argon2id",
    "params": { "m_kib": 65536, "t": 3, "p": 1, "salt_hex": "..." }
  },
  "cipher": "aes-256-gcm",
  "iv_hex": "...",
  "ciphertext_hex": "...",
  "mac_hex": "...",
  "aad_hex": "...",
  "checksum_sha256": "..."
}
```

**Plaintext: the 64-byte BIP39 seed**, not the mnemonic. The mnemonic is a *recovery* artifact — once a user has set up a keystore, the mnemonic only needs to exist on paper. Storing it inside the encrypted blob means an attacker who breaks the password gets the seed *and* a phrase suitable for restoring on any other Midnight wallet. Mnemonic export becomes a separate ceremony (see `moonproof keystore export-mnemonic` below), not a passive read of the encrypted payload.

**KDF: Argon2id with `m=64MiB, t=3, p=1` as default.** The original draft proposed `scrypt n=32768/r=8/p=1` — that's the 2017 OWASP recommendation, and 2026 attack hardware brute-forces it from a leaked keystore in hours. Argon2id with these parameters costs ~250ms per attempt on consumer CPUs and ~2GB-second of memory pressure per parallel guess. Per RFC 9106, Argon2id is the IETF-recommended password KDF; OWASP's 2024+ password-storage cheat sheet endorses these parameters as the floor.

**Backward-compatibility for v1 only**: `kdf.algorithm` may be `"scrypt"` with parameters `{n, r, p, salt_hex}` to interop with `level-private-state-provider/src/storage-encryption.ts` (which already establishes scrypt + AES-GCM upstream). New keystores default to Argon2id; reading scrypt-format keystores stays supported through one minor cycle, then a `moonproof keystore migrate` subcommand re-encrypts under Argon2id.

**AAD-bound metadata**: AES-256-GCM's associated-data field carries `version || kind || name || kdf.algorithm || kdf.params || created_at`, all authenticated. An attacker who tampers with `kdf.params` to downgrade `m_kib` from 65536 to 1024 (cheap brute force) cannot replay the original ciphertext under the weakened parameters — the AAD mismatch fails decryption. Without this, a compromised storage layer (e.g., a synced cloud-backup drive) can downgrade the KDF on disk and feed attackers a low-cost target.

**`kind` discriminator**: present from v1 even though only `"encrypted_seed"` exists initially. `"hardware_ref"` (Ledger / Trezor pubkey reference, no encrypted bytes) and `"kms_ref"` (cloud-KMS-backed signing) land in v2 without a format-version bump. The discriminator is the load-bearing extension point.

#### `Secret<T>` newtype — keystore plaintext after decrypt

The `moonproof-keystore` crate exports a `Secret<T>` wrapper used everywhere a decrypted seed lives:

```rust
pub struct Secret<T: Zeroize>(T);

impl<T: Zeroize> Drop for Secret<T> {
    fn drop(&mut self) { self.0.zeroize() }
}
impl<T: Zeroize> Debug for Secret<T> {
    fn fmt(&self, f: &mut Formatter) -> Result { write!(f, "<Secret>") }
}
// No Display, no Clone, no Serialize — the only way to read the inner
// value is through `expose_secret(&self) -> &T`, which is grep-able.
```

Decrypted seeds, ephemeral signing keys, and dust-secret-key buffers are all `Secret<T>`. Per RFC 0001's "Secret types across the FFI boundary" rule, these cross UniFFI/NAPI/PyO3 only as opaque handles — host-language `print(client)` cannot extract the plaintext. RFC 0003's `MoonproofClient` consumes `Secret<Seed>` from the keystore directly without ever exposing it through its escape hatches.

#### Subcommands

- **`moonproof keystore new <name> [--scope project|user] [--words 24]`** — generate a fresh BIP39 mnemonic, prompt for a password (with confirmation), encrypt, write. Echoes the mnemonic *once* with a "save this; it will not be shown again" banner — same UX as `example-counter/counter-cli/src/api.ts:512-523`.
- **`moonproof keystore import <name> [--from mnemonic|seed-hex|file]`** — three import modes. Mnemonic is interactive (read from stdin, no echo). Hex is for migrating from `MIDNIGHT_SEED_HEX`-style env vars. File is for migrating from upstream-format keystores.
- **`moonproof keystore export-seed <name> [--confirm]`** — decrypt and print the mnemonic. Refuses without `--confirm`. Prints to stdout, never to a file.
- **`moonproof keystore export-pubkeys <name>`** — print the BIP44 public addresses (NightExternal, Dust, Zswap) without unlocking the keystore-stored secret. Useful for sharing receive addresses without password entry.
- **`moonproof keystore list [--scope project|user|both]`** — enumerate keystores by name, created-at, scope. No password required.
- **`moonproof keystore delete <name> [--confirm]`** — remove. Refuses without `--confirm`.
- **`moonproof keystore change-password <name>`** — interactive: prompt for old + new password, re-encrypt in place via temp file + atomic rename.

#### Mnemonic export — separate ceremony, not a stored payload

Because the keystore stores the **seed**, not the mnemonic, `keystore export-seed` only produces 64 hex bytes (useless to a human paper-backup). Recovering a paper-backup mnemonic requires the user to re-enter the original mnemonic at a separate ceremony — `moonproof keystore export-mnemonic <name>` — which:

1. Decrypts the keystore (password prompt).
2. Computes `mnemonic_from_seed(seed)` if the seed was originally derived from a 24-word BIP39 phrase. Otherwise refuses with "this keystore was imported as raw seed; mnemonic recovery is not possible — your seed-hex backup is your only recovery."
3. Prints the mnemonic with a "save this; it will not be shown again" banner and zeroizes immediately.
4. Refuses to write to a file — stdout-only, designed to be read off the screen.

This forces the recovery story to be deliberate. The keystore is for daily unlock; the paper backup is what survives a stolen laptop. Conflating the two is exactly how leaked-keystore attacks turn into leaked-recovery-phrase attacks.

#### Password management

By default, a password is read interactively from a TTY. CI users can set `MOONPROOF_KEYSTORE_PASSWORD` (matching upstream's convention for the keystore unlock path). `--password-file <path>` reads from a file with **mandatory guardrails**:

- **Refuse if path is in `git ls-files`** — the password file is not a tracked artifact. The CLI runs `git ls-files --error-unmatch <path>` against the enclosing repo; non-zero exit means the file is not tracked (good); zero exit means it *is* tracked (bad — refuse with diagnostic). Override with the deliberately ugly `--password-file-i-know-its-tracked` flag.
- **Refuse if file permissions are wider than `0600`** on POSIX. `chmod 0400` or `0600` is fine; `0644` and the like are rejected.
- **Refuse if the path lives under any `.git/`-tracked tree without an explicit .gitignore entry** — even if the file isn't yet tracked, `git add -A` would catch it. CLI checks `.gitignore` rules and refuses if the file isn't gitignored.
- **`unsetenv` and zeroize on read** — even when sourced from `MOONPROOF_KEYSTORE_PASSWORD`, the env var is cleared after the value is consumed so that child processes (compactc, docker, cargo) don't inherit it. The original env-var bytes are zeroized.

There is no "remember password" / agent feature in v1 — explicit per-call entry only. v2 may integrate with OS keychains (Keychain Access on macOS, Secret Service on Linux, Credential Manager on Windows); that's a separate RFC.

#### Project-scaffolded `.gitignore`

Every `moonproof new` template ships a `.gitignore` that covers, by default:

```
.moonproof/
*.key
*.password
*password*
*mnemonic*
keystores/
```

The catch-all `.moonproof/` covers keystores, addresses.json, password files, and the working directory the CLI uses for cached signatures. Belt-and-suspenders for a project layout where any of those leaking via `git push` is a fund-loss event.

### `moonproof wallet` — day-to-day operations

These are CLI shims over `moonproof-app-sdk` — every command builds a `MoonproofClient` from a keystore + network preset and calls one SDK method. The CLI's job is argument parsing and human-readable output.

- **`moonproof wallet address [--keystore <n>] [--role night|dust|shielded|all]`** — print bech32 addresses derived from the keystore. `--all` (default) prints all three sub-wallet addresses + the shielded composite address.
- **`moonproof wallet balance [--keystore <n>] [--network <preset>]`** — sync + print NIGHT, DUST, and shielded balances. Output mirrors `example-counter/counter-cli/src/api.ts:400-427`'s formatted summary.
- **`moonproof wallet transfer <addr> <amount> [--token NIGHT|DUST|<hex>] [--network ...]`** — submit a transfer. Calls `client.transfer(...)`. Awaits InBlock by default; `--wait submitted|finalized` to change.
- **`moonproof wallet register-dust [--keystore <n>]`** — wraps the `registerForDustGeneration` ritual from `example-counter/counter-cli/src/api.ts:343-394`. Idempotent: skips if all UTXOs are already registered.

### `moonproof faucet send <addr> [amount]` — local-dev funding

Behavior:

1. **Verify the chain by querying the live node, not by reading the config string.** Connect to the configured `node_ws`, call the chain-id RPC, and assert the response matches a `LocalDev`-class chain-id (the genesis hash of the local-dev node, well-known and pinned in tree). If it returns mainnet's chain-id, refuse with `error: faucet refused — node at <url> reports mainnet chain-id; mainnet has no faucet`. This defeats a malicious `moonproof.toml` that declares `[networks.localdev]` with `node_ws` pointing at mainnet.
2. Build a `MoonproofClient` from the **genesis seed** (`FundedTestWallet::genesis(...)` per `crates/wallet/src/testing.rs:86-88`). The genesis seed `0x00..01` is well-known and pre-funded with 250M NIGHT on the harness — there's no secret to manage.
3. Submit a NIGHT transfer to `<addr>`. Default amount `50_000` NIGHT, matching `midnight-local-dev/src/funding.ts:18` (`NIGHT_AMOUNT = 50_000n * 10n**6n`).
4. Optionally register the recipient's NIGHT UTXOs for dust generation in the same flow — `--register-dust` flag, default true.
5. Print the recipient's resulting balance.
6. **On testnet**, refuse with the testnet faucet URL. **On mainnet**, refuse unconditionally — even before the chain-id check, just on the basis that the preset name says mainnet. (Defense-in-depth: both layers must fail-open for the faucet to actually run.)

This is the single most paper-cut-fixing subcommand in the RFC. Today, getting a dapp's wallet usable on local-dev requires hand-rolling steps the framework already has every primitive for.

#### Chain-id-based mainnet refusal as a cross-cutting primitive

Every CLI subcommand that "refuses on mainnet" — faucet (above), `moonproof env reset --volumes` (would wipe nothing on mainnet but still confuses), test commands that auto-fund — uses the same `assert_not_mainnet(&node_ws)` helper. The helper queries the node's chain-id and matches against a built-in mainnet chain-id constant baked into the CLI binary. Configuration cannot lie about which chain the user is connecting to.

### `moonproof contract compile` — replaces `compile-fixtures.sh`

Behavior identical to `scripts/compile-fixtures.sh:30-57`:

1. Find the active compactc version via `moonproof contract toolchain` (or the `~/.compact/versions/...` precedence path matching `compile-fixtures.sh:32-40`).
2. Prepend that directory to `PATH` so `zkir` resolves (per `compile-fixtures.sh:43-44`).
3. Walk every `.compact` source under either `--path <dir>` or the project's `[contracts.*]` entries in `moonproof.toml`.
4. Invoke compactc, write outputs to the appropriate `zk/` directory.

`moonproof build` (RFC 0003) is the one-shot wrapper that calls this followed by `cargo build`. `moonproof contract compile` is the standalone form for when only the contract artifacts changed.

#### `runtime-ir.json` is one of the emitted artifacts

When the active compactc is the patched fork (`salamaashoush/compact:feat/json-ir-emitter`, or once upstreamed, any LFDT-Minokawa release that includes the `runtime-ir-passes` change), compactc emits `compiler/runtime-ir.json` next to the existing `contract-info.json` + `contract/index.{js,d.ts}` + `zkir/*.{zkir,bzkir}` + `keys/*` outputs. This is the language-agnostic contract IR (schema spec at `compact/doc/runtime-ir.md`) that RFC 0004's codegen and RFC 0003's `client.deploy_from_ir(...)` consume.

`moonproof contract compile` is purely a passthrough — the CLI doesn't itself produce `runtime-ir.json`; the pinned compactc does. Until the upstream PR merges, projects pin to the fork via `tools/upstream-pins.toml` (described in `moonproof contract toolchain` below), keeping the same signed-allowlist discipline used for compactc release pinning.

`moonproof build` additionally generates `manifest.toml` (sha256 of the emitted `.prover` / `.verifier` / `.bzkir` keys) so RFC 0004's content-addressed key-loading can detect tampering. The manifest is committed to git; the keys themselves either live in tree (small contracts) or in git LFS (large contracts like mint).

### `moonproof contract toolchain` — compactc version management

Three subcommands:

- **`install <version>`** — download `compactc-installer.sh` for the requested version (e.g. `0.30.0`) **or a fork URL** (e.g. the patched compactc fork that emits `runtime-ir.json`), **verify checksum + signature against an in-tree pinned allowlist**, run the installer, then verify the resulting `~/.compact/versions/<version>/<triple>/compactc.bin` is executable.
- **`list`** — enumerate installed versions under `~/.compact/versions/`. Highlight the active one.
- **`use <version>`** — write `~/.compact/active-version` (a single-line file naming the chosen version). The compile path reads this marker first; falls back to "newest installed" (`compile-fixtures.sh:32-33`) when absent.

#### `install` is a download-and-execute path; treat it accordingly

The original draft's `--accept` flag is consent theatre — printing the sha256 of bytes we're about to run is tautological if the user didn't compute the hash beforehand. Real safety requires verifying the downloaded artifact against a pinned, version-controlled allowlist:

**`tools/upstream-pins.toml`** (in tree, signed commits only):

```toml
[compactc.versions."0.30.0".linux-x64]
url           = "https://github.com/midnightntwrk/compactc/releases/download/compactc-v0.30.0/compactc-installer.sh"
sha256        = "a1b2c3...e5f6"          # pinned by maintainer at allowlist time
minisign      = "RWQ...signature..."     # detached signature over sha256, by Midnight team key

# Patched fork — emits compiler/runtime-ir.json (RFC 0004's canonical input
# to per-contract codegen and RFC 0003's client.deploy_from_ir).  Pinned to
# a specific commit until the runtime-ir-passes PR merges to LFDT-Minokawa.
[compactc.versions."0.30.0-runtime-ir.1".linux-x64]
url           = "https://github.com/salamaashoush/compact/archive/<commit>.tar.gz"
sha256        = "f1e2d3...a4b5"
minisign      = "RWQ...signature..."     # signed by the moonproof maintainer key
```

**Install flow**:

1. Read `tools/upstream-pins.toml` (pinned in CLI binary, refreshed by deliberate signed commit).
2. Download from the pinned URL.
3. Compute sha256 of download; compare to `tools/upstream-pins.toml`'s pinned hash. Mismatch → refuse.
4. Verify the minisign signature over the sha256 using the Midnight team's public key (also in tree, in `tools/midnight-team-pubkey.txt`). Mismatch → refuse.
5. **Only then** run the installer.

The `--accept` flag is removed. The installer runs only after both hash and signature pass. Refreshing the allowlist for a new compactc version is a deliberate, signed commit — concentrating trust on a small set of maintainer signatures rather than on every GitHub release.

If a user wants to install an unrecognized version, `moonproof contract toolchain install <version> --from-source <url> --hash <sha256>` is the documented escape hatch. Both `--from-source` and `--hash` are required; the user takes the risk explicitly.

This deliberately stays compatible with the upstream installer layout — moonproof doesn't fork the toolchain, it just adds a thin selection layer + signature verification on top. Anyone using upstream compactc tooling continues to work; anyone using `moonproof contract toolchain install` gets supply-chain-checked reproducibility.

#### `moonproof env sync` shares the same pinning discipline

`env sync` (above) downloads `standalone.yml`, `standalone.env.example`, and `schema-v4.graphql`. These follow the same `tools/upstream-pins.toml` flow: pinned URL + pinned sha256 + minisign signature. Schema drift between local-dev and the pinned indexer is the highest-leverage class of bug; signature drift on the compose file would be nearly as bad. Same allowlist, same enforcement.

## Interaction with RFC 0003

RFC 0003 introduced the `moonproof` binary and the subcommand surface. This RFC fills it out. There is no API conflict; the two RFCs were always intended to ship together, and this one is being separated only because:

- The env / wallet / faucet / toolchain subcommands form a coherent unit reviewable on its own merits.
- Some users will adopt RFC 0003 (the `MoonproofClient` SDK) before they need the env tooling — e.g., users who already have a custom harness and just want the framework's deploy ergonomics.
- The migration of `scripts/*.sh` is itself a non-trivial decision and deserves a focused review pass.

Concretely:

- RFC 0003's `moonproof.toml` schema gains a `[wallet]` section's `keystore = ".moonproof/keystores/<name>.json"` field, populated by `moonproof keystore new` and consumed by `MoonproofClient::builder().wallet_from_keystore(...)`.
- RFC 0003's `MoonproofClient::builder().wallet_from_keystore(<path>)` becomes the recommended path; `wallet_from_seed_env` stays as a CI / advanced fallback.
- RFC 0003's `moonproof test` subcommand can opt to `moonproof env up` automatically when invoked without a running harness — gated on a `--auto-env` flag (off by default to keep test runs deterministic).

## Migration

Per RULES.md §1, an RFC is a design proposal — landing this RFC does not delete `scripts/*.sh`. The migration plan once accepted:

1. **Phase 1 — CLI subcommands ship.** Both old scripts and new CLI work. Documentation flips to recommending CLI; scripts retained.
2. **Phase 2 — scripts become deprecation shims.** Each script prints a deprecation banner pointing at its CLI equivalent, then exits 0 after performing the same action. Banner stays for one minor version.
3. **Phase 3 — scripts deleted.** After Phase 2 has shipped a release cycle, `rm scripts/*.sh` in a single commit. Tests that depended on the scripts (e.g., CI workflows) get migrated in the same PR.

Test fixtures (`require_local_dev` etc.) are independent of the scripts: they probe URLs directly. They stay unchanged.

The shell scripts' content is itself documentation of correct behavior — the CLI subcommands must match it byte-for-byte during Phase 1, including timeout values (180s health, 2s sleep) and validation rules. The deprecation banner phase exists specifically so any divergence surfaces before deletion.

## Testing strategy

Per RULES.md §5 (unit AND integration required).

### Unit tests

- **`moonproof-docker-harness`** — every subcommand of `env` against a stubbed `docker compose` driver (mock subprocess + scripted exit codes + scripted stdout). Covers the happy path, the missing-yml path, the missing-docker-binary path, the health-probe-timeout path. ~40 tests.
- **`moonproof-keystore`** — round-trip test (write + read), wrong-password test, KDF parameter sanity, AES-GCM tampering rejection, mnemonic ↔ seed derivation correctness (cross-checked against `bip39` crate's test vectors per RULES.md §11 — same test-vector pattern as `hd::tests::bip32_test_vector_1_interop`). ~30 tests.
- **CLI argument parsing** — `clap`-based test suite for every subcommand's flag / positional combinations. No I/O. ~50 tests.

### Integration tests (live harness)

Gated by `#[ignore]` + `require_local_dev` per existing convention.

- **`env_up_then_status_then_down`** — full lifecycle. Asserts the three URLs respond mid-test, don't respond after.
- **`env_reset_clears_volume`** — start, send a tx, reset, verify the tx is gone (chain state wiped). Regression gate for the `--volumes` semantics.
- **`env_sync_pulls_matching_versions`** — run `moonproof env sync v4.2.0`, verify both `harness/standalone.yml` and `crates/indexer-client/graphql/schema.graphql` reference the matching version. Regression gate for the lockstep pin (the highest-leverage change in this RFC).
- **`faucet_funds_then_balance_reflects`** — `moonproof keystore new`, `moonproof faucet send <addr>`, `moonproof wallet balance` — assert the balance shows up.
- **`wallet_transfer_round_trips`** — fund Alice, transfer to Bob, assert Bob's balance.

### Cross-check tests

- **`compile_fixtures_via_cli_matches_script`** — invoke `moonproof contract compile` and `scripts/compile-fixtures.sh` against the same fixtures, byte-diff the output trees. Regression gate for the migration phase.
- **`env_up_via_cli_matches_script_health_probes`** — record both code paths' HTTP probe sequences, assert they're identical (same URLs, same payloads, same timing windows).

## Phased rollout

This RFC's Phase A and B are **prerequisites of RFC 0003's Phase A**, not parallel to it. RFC 0003's `MoonproofClient::builder().wallet_from_keystore(...)` cannot ship without the keystore format being defined here, and shipping RFC 0003 before this RFC's keystore would force a format-break for early adopters.

| Phase | Scope | Gate |
|---|---|---|
| **A** | `moonproof-keystore` crate — Argon2id format, AAD-bound metadata, AES-GCM encryption, BIP39-seed-only payload, `Secret<T>` newtype | None. External deps: `argon2`, `aes-gcm`, `bip39`, `zeroize`. **Prerequisite of RFC 0003's Phase A.** |
| **B** | `moonproof keystore` subcommands (`new`/`import`/`export-seed`/`export-mnemonic`/`list`/`delete`/`change-password`) + `--password-file` guardrails | A complete. **Prerequisite of RFC 0003's Phase A.** |
| **C** | `moonproof-docker-harness` crate — `up` / `down` / `status` / `reset`, with chain-id-checked refusal helpers | None |
| **D** | `moonproof env` subcommands | C complete |
| **E** | `moonproof wallet` subcommands | RFC 0003's `MoonproofClient` shipped (Phase A in 0003), which itself depends on this RFC's A+B |
| **F** | `moonproof faucet send` with chain-id verification | E complete (depends on `wallet transfer` infra) |
| **G** | `moonproof env sync` (lockstep refresh) with `tools/upstream-pins.toml` allowlist + minisign verification — the highest-leverage piece | D complete + maintainer signing key established |
| **H** | `moonproof contract compile` + `toolchain` (with signed installer pinning) | Maintainer signing key established |
| **I** | Deprecation banners on `scripts/*.sh` | A–H complete |
| **J** | `rm scripts/*.sh` | I shipped one minor cycle |

A → D is a usable v1 — env management lands without the wallet pieces. E → F follows once RFC 0003's SDK ships. G is the leverage payoff; it should not slip past D.

## Risks and tradeoffs

### Bundling docker management is taking on real surface

Today, if `docker compose` breaks on the user's machine, the user knows it's docker. Once we wrap it, the failure surface includes "docker problem" *and* "moonproof's docker wrapper problem." Expanding the blast radius for failures we don't directly cause is a real cost.

**Mitigation**: `moonproof env` errors always surface the underlying `docker compose` invocation verbatim — exact command, exact stderr. Users diagnose as if they ran docker themselves; we just save them the typing. No silent retry, no fancy parsing.

### The keystore format is a long-term commitment

Once users have `.moonproof/keystores/alice.json` files saved with a particular format, breaking that format means breaking everyone's wallets. Format choices made today need to last.

**Mitigation**: explicit `version: 1` field in every keystore. The reader code matches on version and refuses to load unknown versions with a clear "your keystore was written by a newer moonproof; upgrade" error. Format additions go through `version: 2` + a `moonproof keystore migrate` subcommand. AES-256-GCM + scrypt is well-studied; we do not invent crypto.

### A faucet that "just works" hides the dust-fee model

`moonproof faucet send <addr>` with `--register-dust` (default on) means a new user can deploy a contract on local-dev without ever hearing about DUST. They will hit DUST issues on testnet/mainnet anyway. Hiding the lesson on local-dev defers the surprise.

**Mitigation**: faucet's success output explicitly prints "registered N NIGHT UTXOs for DUST generation; testnet does not have a faucet that does this for you." The lesson is offered once at faucet time, not deferred. Doc links included.

### `moonproof env sync` failures are now silent in a subtle way

Today, running `sync-local-dev.sh` and `sync-indexer-schema.sh` separately means the user sees both succeed. Bundling them into one transaction means a partial failure aborts both — but a fully-successful `moonproof env sync` produces no diff (because both files were already current) which looks suspiciously similar to a no-op.

**Mitigation**: `moonproof env sync` always prints the version it pulled (`harness ref=main, indexer-image=4.2.0, schema=v4.2.0`) even when no diff results. Provides positive evidence the sync ran without inferring it from absence of error.

### Hardware wallet integration is a foreseeable v2 change

Users will want Ledger/Trezor support for production deployments. The keystore format above does not include a "this key lives on a hardware wallet" type. Adding it later means another `version` bump.

**Mitigation**: design the v1 format with a `kind: "encrypted_mnemonic" | "hardware_ref"` discriminator, even though only one variant exists initially. This lets v2 add `kind: "ledger"` without bumping format version. Documented as "the format is enum-shaped on purpose."

### `moonproof contract toolchain install` is a downloader

Downloading and running shell scripts from the internet is exactly what the security model says not to do. Even though we're pinning to `github.com/midnightntwrk/compactc/releases/...`, we're invoking arbitrary code at install time.

**Mitigation**: every install is gated behind an explicit `--accept` (`moonproof contract toolchain install 0.30.0 --accept`) and prints the URL + sha256 of the installer before invoking it. Anyone uncomfortable with the auto-install path stays on the upstream `compactc-installer.sh` they would have run by hand. The CLI does not lock users into our download path.

## Open questions

1. **Does `moonproof env logs` follow the format `docker compose logs` outputs, or do we re-format?** Re-formatting is more pleasant (timestamps, color, service prefixes); pass-through is more predictable. Current lean: pass-through, with a `--pretty` opt-in for the formatted view.
2. **Does `moonproof keystore new` also create the wallet on-chain (faucet-fund it)?** Coupling the two is convenient for local-dev. Decoupling them is correct for testnet where there's no auto-faucet. Current lean: decouple. `moonproof keystore new && moonproof faucet send $(moonproof wallet address)` is two commands; pipelines are fine.
3. **Should `moonproof faucet` work on testnet by hitting the public Midnight faucet's HTTP API?** Tempting but adds a moving target — the faucet API is third-party and could change without notice. Current lean: print the URL + the expected address; let the user complete the loop in a browser.
4. **Where does `moonproof env up` log to when run detached?** Docker captures container stdout via its log driver. The CLI's own status output (probe results) goes to the user's terminal. We don't cache anywhere. Acceptable because `moonproof env logs` has full retrospective access.
5. **Do we ship a `moonproof env shell <service>` for `docker exec` convenience?** `docker compose exec node bash` is one keystroke shorter than `docker exec midnight-node bash`. Adding our own thin wrapper is borderline; current lean: skip it. Users who want to drop into a container know what `docker exec` is.
6. **Cross-platform docker support: WSL2 / Docker Desktop / Colima / Podman?** v1 supports whatever `docker compose version` resolves to. Podman with the docker-compose shim should work. Colima works the same way. Lima/nerdctl is untested. Document the matrix in the CLI's `moonproof env doctor` output (a new subcommand worth adding).
7. **Does `moonproof keystore` integrate with the OS keychain (Keychain Access on macOS, GNOME Secret Service on Linux, Credential Manager on Windows)?** A keychain-backed password unlock is meaningfully more usable. Adds a per-platform dep (`security-framework`, `secret-service`, `wincred`). Current lean: defer to v2; v1 stays file-based.

## What this proposal explicitly does NOT promise

- **A replacement for `docker`.** We invoke it, we do not embed it. Users still need to install Docker / Docker Desktop / Colima / Podman themselves.
- **Compatibility with arbitrary docker-compose files.** `moonproof env` knows about `harness/standalone.yml` specifically. If the user wants to run something else with `moonproof env`, they're using the wrong tool.
- **Hardware-wallet support in v1.** The keystore format is designed to allow it; the implementation is v2.
- **A stable keystore-format ABI before 1.0.** Breaking format changes pre-1.0 are explicit and migrate via `moonproof keystore migrate`. Post-1.0 the format is frozen modulo additive changes.
- **An OS-keychain integration in v1.** File-based keystores only; agent / keychain integration deferred.
- **A faucet on testnet or mainnet.** Local-dev only.
- **Full ledger version migration tooling.** `moonproof migrate` is reserved by RFC 0003 as a placeholder. This RFC does not implement it.

## Decision log

| Date | Decision | Rationale |
|---|---|---|
| 2026-04-25 | Drafted as RFC 0002, alongside RFC 0003 | The "no external scripts" goal closes the loop on RFC 0003's "full dev cycle" claim. Drafting them in parallel keeps the surface coherent. |
| 2026-04-25 | Three new crates (`docker-harness`, `keystore`) instead of folding into `cli` | Same reasoning RFC 0003 used for splitting `app-sdk` from `cli`: the underlying capabilities should be reachable from non-CLI hosts. |
| 2026-04-25 | Wrap `docker` rather than embed it | Embedding a container runtime is a non-starter (size, complexity, security). Wrapping the user's installed docker keeps blast radius bounded. |
| 2026-04-25 | Keystore format modeled on upstream's AES-256-GCM + scrypt convention | `level-private-state-provider/src/storage-encryption.ts` already establishes this for private state. Re-using the algorithm is interop-friendly even if the file format differs. |
| 2026-04-25 | `moonproof faucet` is local-dev-only | Testnet faucet is a third-party HTTP API outside our control; mainnet has no faucet. Scope discipline. |
| 2026-04-25 | `moonproof env sync` collapses two scripts into one transaction | The lockstep pin between `harness/standalone.yml` and the indexer schema is a known foot-gun (`VISION.md:288-291`). Two scripts running independently is exactly how that drift sneaks in. |
| 2026-04-25 | `moonproof contract toolchain` writes into `~/.compact/versions/...` (not its own location) | Stays interoperable with upstream tooling. We add selection on top, not a fork of the toolchain. |
| 2026-04-25 | Migration is three phases (ship, deprecate, delete), not a single cutover | Scripts have known-correct behavior; treating them as the "reference impl" during the transition catches CLI regressions before deletion. |
| 2026-04-25 | **Default KDF bumped from scrypt(32768/8/1) to Argon2id(m=64MiB, t=3, p=1)** (post-review revision) | Security review surfaced that scrypt with these parameters is the 2017 OWASP recommendation; 2024+ guidance is Argon2id at the named parameters. Brute-force cost on consumer GPUs against scrypt(32768) is hours for short passwords. RFC 9106 + OWASP 2024 cheatsheet endorse the new defaults. v1 keystores written under scrypt remain readable through one minor cycle, then `moonproof keystore migrate` re-encrypts. |
| 2026-04-25 | **Keystore plaintext is the 64-byte BIP39 seed, not the mnemonic** (post-review revision) | Security review observation: storing the mnemonic inside the encrypted blob means an attacker who breaks the password gets a paper-recovery-grade artifact, not just a daily-use seed. Mnemonic export becomes a separate ceremony (`keystore export-mnemonic`) requiring decrypt + a "save this once" UI. Recovery-on-paper is the user's responsibility, not the keystore's. |
| 2026-04-25 | **AES-GCM AAD binds keystore metadata** (post-review revision) | An attacker who controls the on-disk keystore file (synced cloud backup, supply-chain compromise of a backup tool) could otherwise rewrite `kdf.params` to weaken the KDF and replay the original ciphertext under cheap brute-force. AAD binding makes downgrade attacks fail at decryption time. |
| 2026-04-25 | **`Secret<T>` newtype as a foundational primitive in `moonproof-keystore`** (post-review revision) | RFC 0001's FFI-boundary rule (Secret types cross only as opaque handles) needs a Rust-side primitive to enforce. Defining it here, in the keystore crate, gives every downstream RFC (especially 0003's `MoonproofClient`) a typed wrapper that zeroizes on drop, redacts Debug, and refuses to cross FFI as raw bytes. Single source of truth for "this is secret material." |
| 2026-04-25 | **Compactc installer hardened with sha256 + minisign + in-tree allowlist** (post-review revision) | Original draft's `--accept` flag was consent theatre — printing the hash of bytes about to run is tautological. Real safety requires pinning the expected hash and verifying a maintainer signature against a tracked, signed-commit-only allowlist (`tools/upstream-pins.toml`). Defeats supply-chain compromise of upstream releases. The same pinning discipline applies to `env sync`'s downloads. |
| 2026-04-25 | **Mainnet refusal verified by chain-id query, not config name** (post-review revision) | A malicious `moonproof.toml` could declare `[networks.localdev]` with `node_ws` pointing at mainnet — config-name-based refusal is bypassed. Querying the live node's chain-id and matching against a CLI-baked-in mainnet constant defeats this. The `assert_not_mainnet(&node_ws)` helper is shared across faucet, destructive env operations, and any future "this would lose funds on mainnet" gate. |
| 2026-04-25 | **`--password-file` guardrails** (post-review revision) | Refuse if path is in `git ls-files`; refuse if file mode is wider than 0600; refuse if path is git-tracked-able without a `.gitignore` entry. `moonproof new` template ships a `.gitignore` covering `.moonproof/`, `*.password`, `*mnemonic*`, etc. Closes the "tutorial follower runs `git add .` and pushes their password" attack class. |
| 2026-04-25 | **Phase A+B of this RFC are prerequisites of RFC 0003's Phase A**, not parallel | RFC 0003's `MoonproofClient::builder().wallet_from_keystore(...)` is documented as the recommended path. Shipping 0003 before this RFC's keystore would force a format break for early adopters. The two phase plans now interlock explicitly. |
| 2026-04-25 | **`tools/upstream-pins.toml` allowlist supports the patched compactc fork** | The `runtime-ir-passes` emitter (the canonical input to RFC 0004's codegen + RFC 0003's `deploy_from_ir`) ships in `salamaashoush/compact:feat/json-ir-emitter` while the upstream PR is in flight at LFDT-Minokawa. The signed-allowlist mechanism this RFC already specifies for compactc release pinning supports fork pins by URL + sha256 + minisign; same discipline, no schema change. Once upstream merges, the fork pin is replaced with a release pin in a single signed commit — same migration shape as any other upstream version bump. |

## Cross-references

- [`docs/RULES.md`](../RULES.md) — §1 (no silent scaffolding), §3 (read source first), §6 (Rust core, thin wrappers), §9 (pin upstream versions), §11 (load-bearing tests, including the lockstep harness/schema pin).
- [`docs/VISION.md`](../VISION.md) — "Indexer schema / harness version lockstep" section (lines 286-291) is the existing-pain reference for `moonproof env sync`.
- [`docs/HANDOVER.md`](../HANDOVER.md) — "Recipe for the start of the next session" walks the current script-based workflow this RFC retires.
- [`docs/rfcs/0003-dapp-framework.md`](0003-dapp-framework.md) — the SDK + CLI shape this RFC extends. Specifically, RFC 0003's `MoonproofClient` is what `moonproof wallet` and `moonproof faucet` build on.
- [`scripts/start-local-dev.sh`](../../scripts/start-local-dev.sh) — current 95-line implementation that `moonproof env up` replaces. Lines 31-38 (compose detection), 51-86 (health probes) become `moonproof-docker-harness` internals.
- [`scripts/sync-local-dev.sh`](../../scripts/sync-local-dev.sh) — current 78-line implementation that `moonproof env sync` partially replaces.
- [`scripts/sync-indexer-schema.sh`](../../scripts/sync-indexer-schema.sh) — the other half of `moonproof env sync`. Line 23 (`DEFAULT_REF="v4.2.0"`) is the pin that today drifts from `harness/standalone.yml`'s `indexer-standalone:4.2.0`. The new sync makes that drift impossible.
- [`scripts/compile-fixtures.sh`](../../scripts/compile-fixtures.sh) — current 63-line implementation that `moonproof contract compile` replaces. Lines 32-44 (toolchain-finding logic) move into `moonproof contract toolchain`.
- [Patched compactc fork — `salamaashoush/compact:feat/json-ir-emitter`](https://github.com/salamaashoush/compact/tree/feat/json-ir-emitter) — adds the `runtime-ir-passes` emitter that produces `compiler/runtime-ir.json`. Pinned via `tools/upstream-pins.toml` until the PR merges to LFDT-Minokawa. Schema spec at `compact/doc/runtime-ir.md`.
- [`crates/runtime-ir/`](../../crates/runtime-ir/) — typed Rust consumer for the emitted IR. RFC 0003's `client.deploy_from_ir` reads runtime-ir.json via this crate; RFC 0004's codegen does the same.
- [`harness/standalone.yml`](../../harness/standalone.yml) — the docker-compose file `moonproof env` drives. Unchanged by this RFC.
- [`crates/wallet/src/hd.rs`](../../crates/wallet/src/hd.rs) — `HDWallet::from_seed` (line 115) and `from_mnemonic` (line 126) are the primitives `moonproof keystore` builds on.
- [`crates/wallet/src/testing.rs`](../../crates/wallet/src/testing.rs) — `FundedTestWallet::genesis(...)` (line 86) is the primitive `moonproof faucet send` uses to construct the funding wallet.
- [`midnight-local-dev/src/funding.ts`](https://github.com/midnightntwrk/midnight-local-dev/blob/main/src/funding.ts) — upstream prior art for the faucet flow (`NIGHT_AMOUNT = 50_000n * 10n**6n`, `MAX_ACCOUNTS = 10`).
- [Anchor — `anchor test`](https://www.anchor-lang.com/docs/installation) — prior art for "test command auto-starts a local validator." Influences `moonproof test --auto-env`.
- [Foundry — `anvil`](https://getfoundry.sh/getting-started/first-steps) — prior art for "local node bundled with the toolchain." We don't bundle the node, but we standardize the way it gets started.
- [Hardhat Network](https://v2.hardhat.org/hardhat-runner/docs/getting-started) — prior art for the auto-start pattern in JS toolchains.
