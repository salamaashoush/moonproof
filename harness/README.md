# moonproof integration harness

Vendored `docker compose` definition for a local Midnight dev network, used by moonproof's integration tests.

## Files

- `standalone.yml` — reference service definitions (node, indexer, proof-server) for a ledger-9 local network. Vendored from [midnightntwrk/midnight-examples](https://github.com/midnightntwrk/midnight-examples), whose examples all ship the same `compose.yml`; upstream archived `midnight-local-dev` in October 2026. `moonproof dev` drives the containers from `crates/harness/src/spec.rs`, so this file is what those pins and env are checked against. **The credentials in it are test-only — never reuse them in any production-adjacent deployment.**

## Usage

From the repository root:

```bash
moonproof dev start       # pulls images, brings everything up, polls until healthy
moonproof dev status      # quick reachability check
moonproof dev stop        # tears the stack down
```

After start, the services are reachable at:

| Service | URL |
|---|---|
| Midnight node | `http://127.0.0.1:9944` |
| Indexer (GraphQL v4) | `http://127.0.0.1:8088/api/v4/graphql` |
| Proof server | `http://127.0.0.1:6300` |

Run integration tests with:

```bash
cargo test --workspace -- --ignored
```

## Updating the vendored files

When upstream ships a new image set (new node / indexer / proof-server version), refresh with:

```bash
scripts/sync-local-dev.sh            # from the pinned commit
scripts/sync-local-dev.sh <ref>      # from a specific branch / tag / sha
```

The sync script fetches the compose file from GitHub and leaves it in this directory. After running it, bring the pins in `crates/harness/src/spec.rs` in line and commit the diff along with any code changes the new images require (e.g. an updated GraphQL schema via `scripts/sync-indexer-schema.sh`).
