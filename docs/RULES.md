# Rules — non-negotiable

> Read this before reading anything else. These rules are enforced for every session, every task, every commit. They take precedence over user-friendliness, speed, and elegance. If a rule conflicts with a user request, surface the conflict and stop — don't silently violate.

The principle behind every rule: **moonproof is the wallet and proof layer for a privacy-preserving blockchain. Wrong code here loses funds, leaks secrets, or breaks user identity. There is no acceptable speed-vs-correctness trade-off.**

## 1. Correctness, security, and performance are non-negotiable

Every line of code must satisfy all three. If a change improves one at the cost of another, it does not land. There is no "we'll fix the perf later" or "this is just a prototype" — the prototype becomes prod silently every time.

- **Correctness**: matches the reference (TS SDK, midnight-ledger Rust crates) bit-for-bit on the wire and semantically on the API. Verified by tests.
- **Security**: secrets zeroize on drop, debug impls redact, no `unsafe` (the workspace forbids it), no panics in library code, no logging of key material, no cryptographic shortcuts.
- **Performance**: native Rust, stack-allocated where possible, zero-alloc on hot paths, deterministic data structures (`IndexMap` over `HashMap` where iteration order matters), no needless cloning. Performance is a property of the design, not a postscript optimization.

If you cannot satisfy all three, **escalate** — don't compromise.

## 2. No workarounds, no escape hatches, no "good enough"

When something doesn't work, find the root cause and fix it at the root.

**Forbidden patterns:**

- `#[allow(dead_code)]` to silence warnings about code that should be wired up
- `#[ignore]` on a test that's failing — the test stays running OR gets deleted with reasoning, never silently muted
- `unwrap_or(default)` to paper over errors that need real handling
- `#[allow(clippy::*)]` to bypass lints because the fix seems annoying — fix the underlying issue
- "Temporary" hardcoded values, magic numbers, or stubbed implementations that "we'll come back to"
- Catching an error and returning `Ok(())` because the test passes
- Comparing `Debug`/`Display` strings as a substitute for proper trait-based equality (only acceptable when no `PartialEq` exists upstream and there's a comment explaining why)
- Disabling a test to make CI green
- Adding a feature flag to skip a problem
- Switching to a less strict version of a check to make code compile

**The rule**: if you would have to apologize to a reviewer for a workaround, don't write it. Fix the actual problem or surface that you can't.

## 3. Read source first, write code second

Before writing any code that interacts with an external system, **read the actual source** — not just docs, not just examples, the actual code that defines the contract.

- Calling a `midnight_ledger` API? Read the function definition in `Workspace/midnight-ledger/<crate>/src/`. Read at least one usage in `tests/` to see how it's actually called in practice.
- Porting a TS module? Read every line of the TS source AND its tests before writing the Rust equivalent. The tests are part of the contract.
- Calling an indexer GraphQL operation? Read the schema. Verify the field types and nullability.
- Following a tutorial or another LLM's example? Verify against the source — examples lie about as often as they're right.

**Why**: every gotcha in `VISION.md`'s "Lessons learned" section was a multi-hour cost paid because an assumption wasn't verified against the source. The cheap minutes of reading prevent the expensive hours of debugging.

**Concrete habit**: before opening an editor, read the `.rs` or `.ts` file you're about to depend on. Quote it in your reasoning. If you can't find the source, that itself is the next task.

## 4. Port all tests when porting code, and add new ones for new behavior

When porting a module from TypeScript:

- **Every test in the TS test file gets a Rust equivalent.** No exceptions. The test suite is the contract; skipping tests means shipping unverified code.
- **Behavior the TS reference exhibits but doesn't test** also gets a Rust test if you discover it. Lessons learned are tests, not just documentation.
- **Every footgun discovered while porting** gets a regression test. Example: `sign_intent_rejects_mismatched_key_count` exists because the underlying `Intent::sign` silently truncated. The test exists so the guard never gets removed.

When writing new code (no TS reference):

- Unit tests cover the pure logic, exhaustively (every branch, every error, every edge).
- Integration tests cover the wiring, gated `#[ignore]` if they need a live network, with `require_local_dev` for graceful skip.
- Property-based fuzz tests join in once a vertical slice is end-to-end.

**No code lands without tests.** "I'll add tests in a follow-up" is a workaround (rule 2). The follow-up never comes.

## 5. Test at every level — unit AND integration

Unit tests catch local correctness; integration tests catch the wiring. Both are required, not interchangeable.

- **Unit tests**: live in `#[cfg(test)] mod tests` inside the source file. Run on every `cargo test`. Cover pure logic, all branches, all errors.
- **Integration tests**: live in `crates/<crate>/tests/`. Use `moonproof_test_fixtures::require_local_dev` to skip gracefully without the harness. Marked `#[ignore]` so they only run with `cargo test -- --ignored`.
- **End-to-end tests**: integration tests that actually submit to the chain and confirm the result. The proof that the wallet works.

A change is not done until: `cargo test --workspace` is green AND `cargo test --workspace -- --ignored` against a running harness is green AND `cargo clippy --workspace --all-targets` is clean.

## 6. Rust is the core. NAPI and WASM are thin wrappers.

The native Rust crate is where the algorithm lives, with full unit-test coverage. The NAPI binding (`packages/native-*`) and the WASM binding are **mechanical re-exports** — type conversions, async bridging, error mapping. Nothing else.

**Rules:**

- No business logic in NAPI bindings. If a `#[napi]` method does anything beyond calling into the Rust crate and converting the result, the logic belongs in the Rust crate.
- The Rust crate must be usable directly by Rust callers — never design an API that only makes sense via the NAPI surface.
- WASM bindings are even thinner than NAPI bindings — same algorithm, different boundary. The Rust crate doesn't know which it's running under.
- Performance work happens in the Rust crate, not in the binding layer. Native NAPI calls should beat the equivalent wasm-bindgen call because of native compilation, SIMD, threading, and zero-marshaling buffers — not because the NAPI layer is doing something the WASM layer isn't.

This is what makes the multi-runtime story honest. The same algorithm, verified once, is what runs everywhere.

## 7. Never simplify code in response to errors

When a compile error or test failure pushes back, the answer is **understand the error and fix the root cause**, not "make the error go away."

**Forbidden moves:**

- Casting types to make a generic error go away without understanding what type the API actually wants
- Removing an assertion because it fires
- Weakening a type signature (e.g., `Result<T>` → `Option<T>`, `&T` → `&dyn Trait`) to dodge a borrow-checker error
- Replacing a complex computation with a constant because the computation is hard
- Suppressing a clippy lint that's pointing at a real bug

When stuck, **ask** (or pause and write a question into HANDOVER.md). Do not invent a simpler version that compiles but doesn't do the thing.

## 8. Vendor upstream artifacts; never depend on sibling checkouts

Code in `moonproof/` must build with no other directories cloned. External artifacts get vendored into the repo with a refresh script.

**Examples already enforced:**

- `crates/indexer-client/graphql/schema.graphql` is vendored from `midnight-indexer`. Refreshed via `scripts/sync-indexer-schema.sh`.
- `harness/standalone.yml` is vendored from `midnight-local-dev`. Refreshed via `scripts/sync-local-dev.sh`.

**The rule**: if a build or test path reads a file outside `moonproof/`, that's a bug. Either vendor it or make it optional with a clear failure mode (e.g., the integration tests' graceful skip).

## 9. Pin upstream versions. Update deliberately.

- Midnight ledger crates come from crates.io and are pinned exactly (`=x.y.z`) in the root `Cargo.toml`, matching a ledger release and the midnight-node build that ships it. **Never depend on a git branch** — `main` may have breaking changes ahead of the version line moonproof targets.
- Harness images are pinned to specific tags in `crates/harness/src/spec.rs`, checked against the vendored `harness/standalone.yml`. Don't use `:latest`.
- Refresh upstream caches deliberately, in lockstep: `scripts/sync-local-dev.sh` + `scripts/sync-indexer-schema.sh` + the ledger pins together, then run the full test suite.

When upstream bumps a version, the version bump is its own commit (or PR), not bundled with feature work.

## 10. Document gotchas inline and in VISION.md

When a non-obvious behavior is discovered:

- **Inline comment** at the call site, naming the gotcha and pointing to the upstream source line if relevant. (Example: the `sign_intent` doc comment that explains the `zip`-truncation footgun.)
- **Append to `VISION.md`'s "Lessons learned"** so it survives the next session that touches a different module.

The two together: the inline comment helps the next reader of *this code*; the VISION.md entry helps the next reader of *this project*.

## 11. Load-bearing tests and guards must not be removed without justification

Some tests and guards exist specifically to prevent recurring footguns. Removing them re-opens the door.

**Currently load-bearing (don't remove without reading the comment first):**

- `hd::tests::bip32_test_vector_1_interop` — proves moonproof's HD derivation is byte-compatible with `@scure/bip32`. Removing this means wallets across runtimes silently produce different keys.
- `hd::tests::midnight_path_hardening_matches_ts_reference` — same idea for the BIP44 hardened-bit pattern.
- `unshielded::ledger_adapter::sign_intent`'s pre-validation guard — catches `inputs.len() != signing_keys.len()` before producing a malformed Intent. The underlying `Intent::sign` doesn't.
- `unshielded_pipeline_smoke::sign_intent_rejects_mismatched_key_count` — regression test for the above guard.
- `crates/wallet/src/balancer/counter_offer.rs::add_output` — the face-vs-net fee-token rule. Subtle. Comment in code explains why.

If a future change makes one of these tests fail, the answer is **fix the change**, not the test. If a guard is genuinely obsolete, removing it requires a doc comment in the diff explaining why.

## 12. No commits without verification

Before any commit:

```bash
cargo test --workspace                                # all unit tests pass
cargo clippy --workspace --all-targets                # clippy clean
cargo fmt --all -- --check                            # formatted (run `cargo fmt --all` if not)
```

If any of these fail, the commit doesn't happen. There is no "I'll fix it in the next commit." Pre-commit verification is non-optional.

For changes that touch the wallet or any crypto-adjacent code, also run:

```bash
moonproof dev start
cargo test --workspace -- --ignored                   # integration tests against live network
moonproof dev stop
```

Do this even if "the change is small." Crypto regressions don't announce themselves in obvious places.

## 13. Git hygiene

- Never amend commits that have been pushed.
- Never force-push to a shared branch.
- Never use `--no-verify` to skip hooks.
- Never bundle unrelated changes — one commit per logical change.
- Commit messages describe the *why*, not just the *what*. The diff shows what.
- Doc updates can be their own commits, separate from the code that motivated them, when that improves reviewability.

## 14. Never encode project-management tracking in code or code-adjacent names

Project phases (`phase_2_4_*`, `Phase 3`, "ported in 2.1"), sprint numbers, ticket IDs, and session-tracking labels are **for docs only** — they live in `HANDOVER.md`, `VISION.md`, and commit messages. They **never** appear in:

- File or directory names (`phase_2_4_submission.rs` → `genesis_submission_integration.rs`)
- Module, struct, function, const, or variable names
- Doc comments, inline comments, or README sections inside a crate
- Test names or test-group names
- Git branch names (`feature/phase-2.4` is acceptable ONLY if it's transient; prefer names that describe the work)

**Why**: phase numbers are transient scheduling artifacts. They outlive the phase they reference and become confusing stale breadcrumbs — a reader six months later sees "Phase 2.4 integration test" and has no idea whether Phase 2.4 is current, done, or cancelled. Names in code must describe *what the code does*, not *where on the plan it sat when written*.

**The rule**: name by behavior, not by plan coordinate. "Phase 2.4 funded-wallet submission test" → "genesis-wallet submission integration test". "Phase 3 shielded wallet" → "`crates/wallet/src/shielded/`". The doc trail for when and why it landed belongs in `git log` and `HANDOVER.md`, not in a filename.

**When it's OK**: a comment quoting a RULES.md rule number is fine (rules are load-bearing, not schedule). An algorithm's internal step label is fine (`// Phase 2: fee token` in a balancer that literally runs two phases). What's not fine: using project phases as identifiers.

## 15. When uncertain, stop

The right move under uncertainty is **always**:

1. Write down the question (in HANDOVER.md "Open questions" or as a code comment).
2. Read the source that would answer it.
3. If the source doesn't answer it, ask the user.

Guessing is forbidden when the cost of being wrong is funds, secrets, or correctness. There is no shortcut around understanding.

---

## Cross-references

- [CONTEXT.md](CONTEXT.md) — workflow conventions (read order, doc responsibilities, session checklists)
- [VISION.md](VISION.md) — what's being built and what's been learned
- [HANDOVER.md](HANDOVER.md) — current session state
- Repo root [`Cargo.toml`](../Cargo.toml) — workspace lints (`unsafe_code = forbid`, `clippy::all = deny`, `clippy::correctness = deny`)
