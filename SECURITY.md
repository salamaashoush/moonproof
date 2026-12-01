# Security Policy

Moonproof includes cryptographic keystores, wallet derivation and signing, a ZK proof engine, an HTTP proof server, and a Compact contract privacy auditor. We take security vulnerabilities seriously and appreciate responsible disclosure.

## Reporting a Vulnerability

**Please do not report security vulnerabilities through public GitHub issues, discussions, or pull requests.**

Instead, report vulnerabilities privately using **GitHub Security Advisories**:

- https://github.com/salamaashoush/moonproof/security/advisories/new

Please include as much of the following as possible:

- Affected component(s) (e.g., `crates/keystore`, `crates/wallet`, `crates/prover`, `crates/proof-server`, `crates/contracts` privacy auditor, `packages/node`, or FFI bindings)
- Affected version(s) or commit SHA
- Clear reproduction steps or a minimal proof of concept
- Potential security impact (e.g., key/secret leakage, proof bypass, privacy-audit false negative, memory/DoS issue)

## Response Timeline

- **Acknowledgment:** Within 48 hours
- **Initial triage & severity assessment:** Within 5 business days
- **Fix & coordinated disclosure:** Prioritized by severity; we will coordinate release timing and credit (if desired) with the reporter

## Supported Versions

Security fixes are applied to the latest minor release on `main`.

| Version | Supported |
| --- | --- |
| Latest `0.x` | Yes |
| Older `0.x` | Best-effort (upgrade recommended) |

## Security Properties & Scope

- **Memory safety:** `#![forbid(unsafe_code)]` is enforced workspace-wide across Rust crates (except FFI/NAPI C-ABI boundaries).
- **Secret handling:** Keystore secrets are encrypted with Argon2id + AES-256-GCM and zeroized on drop; `cargo xtask check-debug-secrets` checks that secret types cannot leak through `Debug` formatting.
- **Release integrity:** Release binaries ship with `SHA256SUMS.txt` and GitHub Actions SLSA build provenance attestations (`gh attestation verify`).
- **Disclaimer:** Moonproof is an independent community-built toolchain and has not yet undergone a formal third-party cryptographic audit. Exercise appropriate caution when managing mainnet funds.
