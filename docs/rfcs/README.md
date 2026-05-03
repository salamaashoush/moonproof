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
- Once accepted and implemented, link from `VISION.md` (lessons-learned or phase plan) and update the status

## Index

| # | Title | Status |
|---|---|---|
| [0001](0001-multi-language-ffi-bridges.md) | Multi-language FFI bridges (Python, Go, JVM/Kotlin/Swift, .NET, plus existing Node) | Draft |
| [0002](0002-cli-env-and-wallet-management.md) | CLI environment and wallet management (docker harness, keystores, faucet, compactc toolchain) | Implemented (rev 8) |
| ~~0003~~ | ~~Dapp framework (opinionated SDK)~~ | Superseded by 0008 |
| ~~0004~~ | ~~Per-contract typed bindings~~ | Superseded by 0008 |
| [0005](0005-providers-ergonomics-refactor.md) | Providers ergonomics refactor — typestate builder, capability traits, typed transaction phases, native async-fn-in-trait | Implemented |
| [0006](0006-cross-ecosystem-ffi-ergonomics.md) | Cross-ecosystem FFI ergonomics export — push RFC 0005's compile-time guarantees out to TypeScript, Swift, Kotlin via opaque-handle FFI + per-language facades | Implemented |
| [0007](0007-wallet-app-desktop-mobile.md) | Moonproof Wallet — production desktop + mobile wallet for Midnight, in-process proving, reactive sync, onboarding-first | Draft |
| [0008](0008-dapp-framework.md) | Compact dapp framework: simulator-first testing, deployment journal, REPL, multi-language codegen | Draft |
