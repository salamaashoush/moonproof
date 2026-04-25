# moonproof integration harness

Vendored `docker compose` definition for a local Midnight dev network, used by moonproof's integration tests.

## Files

- `standalone.yml` — service definitions (node, indexer, proof-server). Vendored from upstream [midnightntwrk/midnight-local-dev](https://github.com/midnightntwrk/midnight-local-dev) `standalone.yml`. Modified only to point `env_file` at our vendored `standalone.env`.
- `standalone.env` — dev-default env vars for the indexer. Vendored from upstream `standalone.env.example`. **These are test-only credentials — never reuse them in any production-adjacent deployment.**

## Usage

From the repository root:

```bash
scripts/start-local-dev.sh       # pulls images, brings everything up, polls until healthy
scripts/local-dev-status.sh      # quick reachability check
scripts/stop-local-dev.sh        # tears the stack down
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
scripts/sync-local-dev.sh            # from main
scripts/sync-local-dev.sh <ref>      # from a specific branch / tag / sha
```

The sync script fetches the raw files from GitHub, applies the local `env_file` tweak on `standalone.yml`, and leaves the result in this directory. After running it, commit the diff along with any code changes the new images require (e.g. an updated GraphQL schema via `scripts/sync-indexer-schema.sh`).
