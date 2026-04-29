# MAINTAINERS

Operational reference for the moonproof maintainer key + signed pin
pipeline. Read this before bumping anything in
[`tools/upstream-pins.toml`](../tools/upstream-pins.toml).

## Minisign maintainer key

moonproof uses [minisign](https://jedisct1.github.io/minisign/) to
sign every external artefact (compactc installer, container image
digests, indexer GraphQL schema). The CLI verifies signatures at
runtime against [`tools/moonproof-pubkey.pub`](../tools/moonproof-pubkey.pub).

**Public key**: lives in `tools/moonproof-pubkey.pub` and is
committed. Replace the placeholder once a real maintainer key is
generated.

**Secret key**: held offline. The recommended layout is:

```
$HOME/.moonproof/minisign-secret.key   (file mode 0600)
```

Set the `MOONPROOF_MINISIGN_SECRET_KEY` env var if you store the
secret elsewhere.

### Generating the maintainer key

Run once, on an air-gapped host if possible:

```bash
mkdir -p ~/.moonproof
chmod 700 ~/.moonproof
minisign -G \
    -p tools/moonproof-pubkey.pub \
    -s ~/.moonproof/minisign-secret.key
```

minisign prompts for a passphrase that protects the secret key on
disk. Pick something strong — losing the secret means re-signing
every existing pin under a new key.

Commit the regenerated `tools/moonproof-pubkey.pub` to the repo and
publish the public-key fingerprint via your usual maintainer
channels.

## Signing a new pin

1. Download the artefact you want to pin to a working directory.
2. Verify its sha256 by hand against the upstream release notes /
   GitHub release page. Don't trust the CLI to compute it for you;
   the human eyeball is part of the signature ceremony.
3. Run `tools/sign-pin.sh <path-to-artefact>`. The script wraps
   `minisign -S -s $MOONPROOF_MINISIGN_SECRET_KEY -m <artefact>`
   and writes `<artefact>.minisig`.
4. Open `<artefact>.minisig`. Line 2 starts with `signature: ` —
   copy the base64 payload after the prefix into the `minisign`
   field of the matching pin entry in `tools/upstream-pins.toml`.
   Also fill in the `sha256` field with the value you verified in
   step 2.
5. Commit, push, open a PR. CI's `verify-pins` job re-verifies the
   sha256 + signature against the committed public key; the merge
   button stays disabled until the gate passes.

## Recovery procedure

If the secret key is lost, compromised, or rotated:

1. Generate a new key via the procedure above. Commit the new
   `tools/moonproof-pubkey.pub`.
2. For every entry in `tools/upstream-pins.toml`, re-download the
   pinned artefact, re-verify its sha256, and run `tools/sign-pin.sh`
   to produce a fresh signature. Replace the `minisign` field in
   each entry.
3. Open one PR per release line (compactc, indexer-schema, etc.)
   so reviewers can audit each block separately.
4. Bump the moonproof binary's `MINISIGN_KEY_GENERATION` constant
   (TBD when the key-rotation surface lands) so the CLI refuses
   pins signed under the old key.

## Rotation cadence

There's no fixed rotation cadence; rotate when:

- A maintainer leaves the project.
- The secret key's host disk is replaced.
- A weakness is discovered in minisign or its underlying ed25519
  primitives.
