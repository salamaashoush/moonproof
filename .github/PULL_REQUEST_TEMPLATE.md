## Summary

<!-- Describe what this PR changes and why. -->

## Related Issues

<!-- Link related issues, e.g. Fixes #123 -->

## Checklist

- [ ] `cargo fmt --all -- --check` passes
- [ ] `cargo clippy --workspace --all-targets -- -D warnings` passes (or relevant crate checks)
- [ ] `cargo xtask check-ledger-boundary`, `check-runtime-boundary`, and `check-debug-secrets` pass
- [ ] Tests added/updated for the change
- [ ] Documentation updated if CLI flags, config keys, proof-server routes, or privacy rules changed (`bun run docs:check && bun run docs:build`)
