# RFCs

Design proposals for moonproof. RFC = "Request for Comments" — a written-down architectural proposal that can be reviewed, debated, accepted, rejected, or superseded.

## When to write an RFC

- Introducing a new sub-crate or top-level layer
- Adopting a new external dependency that becomes load-bearing
- Cross-cutting changes that affect multiple crates
- Anything where the cost of building the wrong thing is high relative to the cost of writing it down first

Routine feature work doesn't need an RFC — `HANDOVER.md` "Next up" is enough.

## Convention

- Numbered sequentially: `0001-foo.md`, `0002-bar.md`, …
- Front matter declares status: `Draft`, `Experimental`, `Accepted`, `Implemented`, `Rejected`, `Superseded by NNNN`
- Once accepted and implemented, fold any lessons into `VISION.md`, mark the index row Implemented + removed, and delete the file — the code and its tests are the durable record

Implemented RFCs are deleted once their content lives in the code —
the numbers stay reserved so old references resolve unambiguously.

## Index

| # | Title | Status |
|---|---|---|
| ~~0001~~ | ~~Multi-language FFI bridges~~ | Implemented + removed (bindings/, tests/bindings/, tests/contract/) |
| ~~0002~~ | ~~CLI environment and wallet management~~ | Implemented + removed (crates/cli, crates/harness, crates/keystore) |
| ~~0003~~ | ~~Dapp framework (opinionated SDK)~~ | Superseded by 0008 |
| ~~0004~~ | ~~Per-contract typed bindings~~ | Superseded by 0008 |
| ~~0005~~ | ~~Providers ergonomics refactor~~ | Implemented + removed (crates/contracts providers) |
| ~~0006~~ | ~~Cross-ecosystem FFI ergonomics~~ | Implemented + removed (crates/ffi, scripts/check-surface-parity.py) |
| [0007](0007-wallet-app-desktop-mobile.md) | Moonproof Wallet — production desktop + mobile wallet for Midnight, in-process proving, reactive sync, onboarding-first | Draft |
| [0008](0008-dapp-framework.md) | Compact dapp framework: simulator-first testing, deployment journal, REPL, multi-language codegen | Draft |
| [0009](0009-contract-testing.md) | Contract testing harness | Draft |
| [0010](0010-test-and-automation-runner.md) | Test and automation runner | Accepted |
| [0011](0011-circuit-cost-profiler-and-snapshot.md) | Circuit cost, block-budget & DUST profiler (`moonproof profile`) | Implemented |
| [0012](0012-differential-conformance-harness.md) | Differential conformance harness (`IrExecutable` & `compact-lift` vs. upstream `compact-runtime`) | Implemented |
| [0013](0013-compact-package-manager.md) | Non-Node Compact package manager (`moonproof pkg` via `COMPACT_PATH` + `moonproof.lock`) | Implemented |
| [0014](0014-ir-execution-tracer-and-privacy-audit.md) | First-class IR execution tracer & runtime witness-exposure auditor | Implemented |
| [0015](0015-sans-io-deploy-engine-and-cli-refactor.md) | Sans-I/O deploy engine, atomic journal & CLI structural cleanup | Implemented |
| [0016](0016-deep-coverage-and-privacy-auditing.md) | Deep IR coverage reporting & static/dynamic privacy auditing (`moonproof audit`) | Implemented |
| [0017](0017-compact-fmt-fixup-and-lsp.md) | Canonical Compact formatting (`moonproof fmt`), migration (`moonproof fixup`) & compiler-backed LSP (`moonproof lsp`) | Implemented |
