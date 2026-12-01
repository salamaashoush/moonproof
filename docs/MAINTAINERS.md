# MAINTAINERS

Operational reference for the moonproof maintainer key and signed release
artefact pipeline using [`tools/sign-release.sh`](../tools/sign-release.sh)
and [`tools/moonproof-pubkey.pub`](../tools/moonproof-pubkey.pub).

## Minisign maintainer key

moonproof uses [minisign](https://jedisct1.github.io/minisign/) to sign
release artefacts (CLI binaries, toolchain installers, checksums). Users
and installers verify signatures against
[`tools/moonproof-pubkey.pub`](../tools/moonproof-pubkey.pub).

**Public key**: lives in `tools/moonproof-pubkey.pub` and is committed.

**Secret key**: held offline. The recommended layout is:

```
$HOME/.moonproof/minisign-secret.key   (file mode 0600)
```

Set `MOONPROOF_MINISIGN_SECRET_KEY` if you store the secret elsewhere.

### Generating the maintainer key

Run once, on an air-gapped host if possible:

```bash
mkdir -p ~/.moonproof
chmod 700 ~/.moonproof
minisign -G \
    -p tools/moonproof-pubkey.pub \
    -s ~/.moonproof/minisign-secret.key
```

Commit the regenerated `tools/moonproof-pubkey.pub` and publish the public-key
fingerprint through maintainer channels.

## Signing a release artefact

1. Verify the artefact SHA-256 digest before signing.
2. Run `tools/sign-release.sh <path-to-artefact>` to generate `<artefact>.minisig`
   using `MOONPROOF_MINISIGN_SECRET_KEY`.
3. Attach both the artefact and its `.minisig` signature to the GitHub release
   and verify with `minisign -Vm <artefact> -p tools/moonproof-pubkey.pub`.

## Key rotation & recovery

Rotate the key if a maintainer leaves, a signing host is retired, or a
cryptographic weakness is discovered:

1. Generate a new keypair and commit the updated `tools/moonproof-pubkey.pub`.
2. Re-sign active release manifests with `tools/sign-release.sh` and publish
   a signed rotation notice in the next release notes.
