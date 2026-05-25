# RFC 0009 — Contract testing infrastructure

| Status | Draft |
|---|---|
| Author | (pending) |
| Created | 2026-05-08 |
| Related | 0008 (dapp framework — items B + D propose `moonproof test` orchestrator + cheatcoded simulator; this RFC is the API-shaped successor for items B+D, focused on the test-author surface) |

## Summary

Writing an end-to-end test for a moonproof contract today costs ≈120 lines of plumbing per test. The author hand-builds a `Sandbox`, polls the indexer for the first block, derives a genesis test wallet, waits for dust to accrue, constructs a `Session` + provider bundle, iterates `PROVABLE_CIRCUITS` to load every verifier key into a `HashMap`, hand-rolls `DeployOptions { fee_balancing: Some(FeeBalancingConfig::new(...)), ... }`, calls `deploy_contract`, repeats most of the same plumbing for `find_deployed_contract`, builds `CallOptions { fee_balancing, pre_submit, current_time, network_id, initial_private_state, ... }` per call, and finally reads state via `query_full(providers, addr)` + `ledger(state, executable).round()`. None of this is what the test asserts; all of it is wiring.

Every neighbouring ecosystem solved this. Foundry's `vm.prank` + `setUp()` + typed call. Hardhat's `loadFixture`. Anchor's IDL-typed `.methods.foo().rpc()`. ink!'s `#[ink_e2e::test] async fn flip<Client: E2EBackend>(client: Client)`. cw-multi-test's `App::default()`. Sui's `scenario.next_tx(addr)`. Aztec TXE's `env.call_private(owner, ...)`. The shipped surface in moonproof — `IrExecutable<W>`, codegen-emitted typed `Counter::increment(ctx) -> ExecuteCircuitResult`, `CircuitSimulator` with cheats, `Sandbox`, `Session`, `Project` — already has every primitive needed to land the equivalent. What's missing is one thin layer on top: a test-author-facing crate that owns the boilerplate so the test reads like the assertion it is.

This RFC proposes:

1. A new crate `moonproof-test` exporting a `#[moonproof::test]` attribute macro, a `TestContext` trait, a `Deployed<C>` typed handle, and a small set of cheatcode-shaped helpers (`with_signer`, `warp`, `expect_revert`, `fuzz`).
2. A small extension to `crates/codegen-rust` that emits a per-contract `CounterHandle` (typed circuit methods + typed `ledger()` accessor) gated behind a `test-handles` feature, eliminating the `&str` circuit-name + `RuntimeValue::Null` arg-typing boundary that codegen has today.
3. Two `TestContext` implementations: `SimulatorBackend` (in-process, no proving — wraps `CircuitSimulator`) and `SandboxBackend` (docker harness — wraps `Session` + `Sandbox` with auto fee-balancing + key cache + dust-wait). Both implement the same trait; the test body is identical across layers.
4. A process-shared sandbox pool (default: lazily-spawned, one per test process, dropped at process exit; opt-in `fresh-per-test` mode for stricter isolation) plus a process-static verifier-key cache so the 30 s sandbox cold-start and the per-circuit `get_verifier_key` round-trip are paid once per `cargo test`, not per test fn.

The target shape:

```rust
#[moonproof::test]
async fn increment_advances_round(ctx: TestContext) {
    let mut counter = ctx.deploy::<Counter>().await;
    assert_eq!(counter.ledger().round().unwrap(), 0);
    counter.increment().await;
    assert_eq!(counter.ledger().round().unwrap(), 1);
}
```

Three lines of test code. No sandbox builder, no wallet derivation, no key map, no `CallOptions`, no `query_full`. The macro picks up the layer (default: simulator), the context owns the wiring, the codegen-emitted handle owns the typed dispatch.

## Why now

Three converging forces:

- **The shipped baseline is rich enough**. RFC 0008 §1–3 documents that `IrExecutable` is the unifier, `CircuitSimulator` already handles cheatcodes (`warp`, `prank`, `snapshot`, `revert_to`, `expect_revert`, `fuzz`) at layer 2, `Sandbox` already gives parallel-safe ephemeral docker, and the Rust codegen already emits typed `Counter::increment(&self, ctx) -> ExecuteCircuitResult`. The primitive layer is finished; we are gluing it.
- **The template tests are the public face**. `templates/rust/counter/tests/sandbox_integration.rs` ships with every new project. It's currently 236 lines that a first-time user has to read to understand "how does one test a moonproof contract". That's the worst possible onboarding moment to be writing the boilerplate manually.
- **Codegen drift will get worse**. Each new contract gets a new `PROVABLE_CIRCUITS` array, a new witness trait, a new ledger view. Every test that wants to load verifier keys today has to grep the codegen output for the right names. A typed handle removes the re-grep loop.

## Why not extend the existing scaffolding

Three tempting alternatives, all wrong:

1. **"Just add helper fns to `moonproof-dapp`."** The dapp facade is consumed by production dapps; pulling test-only types (`TestContext`, `MockBackend`, `with_signer` cheatcode) into it broadens the production API surface for no production benefit. The dependency direction is wrong: tests depend on dapp, dapp must not depend on test.
2. **"Make the sandbox-integration template smarter."** Boilerplate doesn't compress by being templated — it compresses by being moved into a library. Inlining 80 % of the wiring into a template is harder to maintain (any change forces re-generating every project's tests) and leaves the user reading the wiring anyway.
3. **"Codegen the whole test."** Tempting (Anchor does this for the program-side stub), but tests are the place where the author's intent is most exposed. Generating tests would mean the framework decides what the contract author wants to assert. The framework should own the wiring; the author owns the test body.

The right shape is a thin crate that owns wiring + a small codegen extension that owns typed dispatch.

## Goals

1. **Three-line increment-and-read test.** A test that says "deploy, call, assert" should be three lines plus an attribute. No `Session`, no `CallOptions`, no key map, no `query_full` in the test source.
2. **Same body, different layer.** Switching a test from in-process simulator to full-proving sandbox is a one-attribute change, not a rewrite.
3. **Typed circuits, typed ledger reads.** The test author calls `counter.increment()` and reads `counter.ledger().round()`, both typed. No `&str` circuit names, no `RuntimeValue::Null`, no `query_full(providers, addr)` dance.
4. **First-class multi-party.** A test with two distinct callers writes `counter.with_signer(alice).increment()` (Foundry-style scoped prank) or `ctx.signer("alice")` (cw-multi-test-style explicit-arg). Both are typed.
5. **Cheap repetition.** Running 50 simulator tests in `cargo test` should finish in seconds. Running 50 sandbox tests should reuse the same sandbox + key cache, paying the 30 s cold-start once.
6. **Negative tests are declarative.** `counter.expect_revert("unauthorized").increment().await` instead of `match counter.increment().await { Err(e) if e.to_string().contains("unauthorized") => {} ... }`.
7. **Fuzz is one line.** `ctx.fuzz(100, |c, args| async { c.set(args).await; assert_eq!(c.ledger().value()?, args); }).await` — proptest-style runs against the simulator, deterministic seed surfacing on failure.

## Non-goals

- **Cross-language test bindings.** This RFC is Rust-first. JS/Python/Kotlin contract tests come after the Rust shape settles, on top of the typed handles via a future codegen plugin.
- **Non-local networks.** Tests are local-only by definition. No `--network testnet` for tests; if you want to target a live network, use `moonproof contract call` from the CLI.
- **Coverage / gas / mutation tooling.** Coverage of circuit IR walks (`forge coverage` analogue) is RFC 0008 item D. Mutation testing belongs in a separate RFC.
- **Replacing `cargo test`.** The macro expands to `#[tokio::test]`; the binary is still `cargo test`. `moonproof test` (RFC 0008 item B) is a thin orchestrator that shells out to `cargo test` + spins the shared sandbox pre-emptively; it is not part of this RFC's surface.
- **Snapshot-revert across the full sandbox.** A real cross-test sandbox snapshot would require ledger-state forking via `Simulator::snapshot` *plus* indexer/proof-server reset, which the harness does not offer today. For now, sandbox tests share the sandbox but each test deploys a fresh contract address — natural isolation without snapshotting.
- **A new test runner.** No replacement for `cargo test`; no parallel scheduler. We rely on `cargo`'s thread pool.

## API surface

### The attribute macro

```rust
#[moonproof::test]                       // default: simulator layer
#[moonproof::test(layer = "simulator")]  // explicit
#[moonproof::test(layer = "sandbox")]    // full proving, requires docker
#[moonproof::test(layer = "sandbox", ignore = false)]  // sandbox, run by default (CI)
```

Default layer is **simulator** so `cargo test` runs every test by default. Sandbox tests are `#[ignore]` by default so a contributor without docker still gets green `cargo test`; CI runs `cargo test -- --ignored` (or `moonproof test --integration`).

The macro expands `async fn name(ctx: TestContext)` into:

```rust
#[tokio::test]
#[cfg_attr(not(feature = "moonproof-sandbox-tests"), ignore = "sandbox tests require docker; run with --ignored")]
async fn name() {
    let ctx = moonproof_test::TestContext::for_layer(moonproof_test::Layer::Sandbox).await
        .expect("acquire sandbox test context");
    name_inner(ctx).await;
}
async fn name_inner(ctx: moonproof_test::TestContext) { /* user body */ }
```

The simulator branch elides the `#[ignore]` and the layer-dispatch goes through `Layer::Simulator`. Implementation detail; the user only writes the attribute.

### `TestContext`

```rust
pub struct TestContext {
    backend: Box<dyn Backend>,
    project_root: PathBuf,
    signers: SignerRegistry,
    rng: StdRng,
}

impl TestContext {
    pub async fn deploy<C: Contract>(&mut self) -> Deployed<C>;
    pub async fn deploy_with<C: Contract>(&mut self, args: C::ConstructorArgs) -> Deployed<C>;

    pub fn signer(&self, name: &str) -> Signer;
    pub fn alice(&self) -> Signer { self.signer("alice") }
    pub fn bob(&self) -> Signer { self.signer("bob") }

    pub fn warp(&mut self, ts: Timestamp);
    pub fn advance_time(&mut self, dur: Duration);

    pub fn fuzz<A, F>(&mut self, runs: usize, scenario: F) -> FuzzReport
    where A: Arbitrary + 'static,
          F: AsyncFn(&mut TestContext, A);

    pub fn project(&self) -> &TestProject;
}
```

`Backend` is the layer-2-or-1 trait:

```rust
#[async_trait]
pub trait Backend: Send + Sync {
    async fn deploy_raw(&mut self, executable: Arc<IrExecutableErased>, args: RuntimeValue, signer: &Signer) -> Result<DeployedRaw>;
    async fn call_raw(&mut self, addr: &ContractAddress, executable: Arc<IrExecutableErased>, circuit: &str, args: RuntimeValue, signer: &Signer) -> Result<ExecuteCircuitResult>;
    async fn read_state(&self, addr: &ContractAddress) -> Result<ContractState<InMemoryDB>>;
    fn warp(&mut self, ts: Timestamp);
}
```

Two impls:

- `SimulatorBackend` — wraps a `HashMap<ContractAddress, CircuitSimulator<W>>` (one per deployed contract per test). `deploy_raw` calls `CircuitSimulator::deploy`, generates a deterministic dummy address, stores. `call_raw` looks up + calls `CircuitSimulator::call` with the active signer's coin pk via `prank`. `read_state` reads `sim.contract_state()`. `warp` calls `sim.warp` on every entry.
- `SandboxBackend` — wraps `(Arc<Session>, Sandbox, Arc<ErasedProviders>, Arc<RwLock<KeyCache>>)`. `deploy_raw` builds `DeployOptions` + `FeeBalancingConfig::new(synced.dust, dust_sk, block_ts, ttl)` from the cached session, calls `moonproof_dapp::deploy_contract`. `call_raw` builds `CallOptions` from `session.call_options()` + active signer override, calls `found.calls().call(...)`. `read_state` calls `query_full`. `warp` is a no-op (sandbox time is wall-clock — log a warning at debug level).

### `Deployed<C>` and the codegen-emitted `Calls` type

The user sees `Deployed<Counter>`. The trait `Contract` is impl-ed by codegen output:

```rust
pub trait Contract: Sized + Send + 'static {
    type ConstructorArgs: Send + Default + 'static;
    type Calls<'h>: ContractCalls<'h>;
    type Ledger<'h>: ContractLedger<'h>;

    fn name() -> &'static str;
    fn provable_circuits() -> &'static [&'static str];
    fn build_executable() -> Result<Arc<IrExecutableErased>>;
    fn build_calls<'h>(handle: &'h mut Deployed<Self>) -> Self::Calls<'h>;
    fn build_ledger<'h>(handle: &'h Deployed<Self>) -> Self::Ledger<'h>;
}
```

A `Deployed<C>` exposes its typed surface via Deref-into-Calls plus an explicit `ledger()`:

```rust
impl<C: Contract> Deployed<C> {
    pub fn address(&self) -> &ContractAddress { &self.address }
    pub fn ledger(&self) -> C::Ledger<'_> { C::build_ledger(self) }
    pub fn with_signer(&mut self, signer: Signer) -> &mut Self { self.active_signer = signer; self }
    pub fn expect_revert(&mut self, matcher: ExpectedRevert) -> RevertGuard<'_, C> { /* sets the next-call guard */ }
}

impl<C: Contract> std::ops::Deref for Deployed<C> {
    type Target = C::Calls<'static>;  // logically; actual GATs land via a small wrapper trick — see Architecture
    fn deref(&self) -> &Self::Target { /* ... */ }
}
```

(Lifetime juggling for `Calls<'h>` over a `Deref` target needs care; see Architecture §1.)

The codegen plugin emits, per contract, alongside the existing `Counter` + `CounterLedger` + witness types:

```rust
// New emission, gated behind feature = "test-handles".
pub struct CounterCalls<'h> {
    deployed: &'h mut moonproof_test::Deployed<Counter<DefaultCounterWitnesses>>,
}

impl<'h> CounterCalls<'h> {
    pub async fn increment(&mut self) -> Result<()> {
        self.deployed.call_typed("increment", RuntimeValue::Null).await?;
        Ok(())
    }
    // future contracts with typed args + return:
    // pub async fn transfer(&mut self, to: ContractAddress, amount: u128) -> Result<u128> { ... }
}

impl moonproof_test::Contract for Counter<DefaultCounterWitnesses> {
    type ConstructorArgs = ();
    type Calls<'h> = CounterCalls<'h>;
    type Ledger<'h> = CounterLedger<'h, DefaultCounterWitnesses>;

    fn name() -> &'static str { "counter" }
    fn provable_circuits() -> &'static [&'static str] { PROVABLE_CIRCUITS }

    fn build_executable() -> Result<Arc<IrExecutableErased>> {
        Counter::new(DefaultCounterWitnesses)?.executable().clone().erase()
    }

    fn build_calls<'h>(d: &'h mut moonproof_test::Deployed<Self>) -> CounterCalls<'h> { CounterCalls { deployed: d } }
    fn build_ledger<'h>(d: &'h moonproof_test::Deployed<Self>) -> CounterLedger<'h, DefaultCounterWitnesses> {
        moonproof_test::ledger_for::<Self>(d)
    }
}
```

The user writes `counter.increment().await` and the macro/Deref dispatches to `CounterCalls::increment`, which calls `Deployed::call_typed("increment", ...)`, which calls the active backend's `call_raw`. No string in user code; the string lives only inside the codegen-emitted method body.

Constructor args follow the same pattern: `ctx.deploy::<Counter>()` uses `<()>::default()`, `ctx.deploy_with::<MyContract>(MyContractArgs { initial_owner })` for non-trivial.

### Witnesses-as-mocks

Codegen already emits `MockCounterWitnesses::new().with(name, fn).with_const(name, observed, next).with_fallback(fn)`. The test infra exposes a parallel `ctx.deploy_with_witnesses::<C, W>(args, witnesses)` for tests that want to inject mock witnesses:

```rust
let witnesses = MockMyContractWitnesses::new()
    .with_const("local_count", 42u64.into(), 43u64.into());
let c = ctx.deploy_with_witnesses::<MyContract, _>((), witnesses).await;
```

This is exactly the shape RFC 0008 §5 (witnesses as first-class testing seams) calls out, surfaced via `TestContext` rather than re-typed.

### Examples

#### Increment advances round (single party)

```rust
#[moonproof::test]
async fn increment_advances_round(ctx: TestContext) {
    let mut counter = ctx.deploy::<Counter>().await;
    assert_eq!(counter.ledger().round().unwrap(), 0);
    counter.increment().await;
    assert_eq!(counter.ledger().round().unwrap(), 1);
}
```

#### Multi-party (two distinct callers)

```rust
#[moonproof::test]
async fn alice_and_bob_increment_independently(mut ctx: TestContext) {
    let alice = ctx.alice();
    let bob = ctx.bob();
    let mut counter = ctx.deploy::<Counter>().await;

    counter.with_signer(alice.clone()).increment().await;
    counter.with_signer(bob.clone()).increment().await;
    counter.with_signer(alice).increment().await;

    assert_eq!(counter.ledger().round().unwrap(), 3);
}
```

`Signer` is a `(coin_pk, signing_key)` pair under the hood. In the simulator backend it `prank`s the `coin_public_key`. In the sandbox backend it overrides `signing_key` on `CallOptions` and rotates the wallet's pre-submit hook to use that signer. Pre-funded named signers (`alice`, `bob`, `charlie`, `dave`, `eve`, `ferdie`) follow ink_e2e's convention.

#### Negative test (call must revert)

```rust
#[moonproof::test]
async fn double_init_reverts(mut ctx: TestContext) {
    let mut bank = ctx.deploy::<Bank>().await;
    bank.init().await.unwrap();
    bank.expect_revert(ExpectedRevert::contains("already initialized"))
        .init().await;
}
```

`expect_revert` is Foundry-style: call it before the next call; the framework intercepts the result, asserts it errored matching the predicate, and rolls the simulator state back to the pre-call snapshot (cheap clone — already implemented in `CircuitSimulator::expect_revert`). On the sandbox backend, rollback isn't possible; instead the framework asserts the error matches and continues — the user is responsible for understanding that the failed call still consumed dust.

#### Property test (fuzz over args)

```rust
#[moonproof::test]
async fn set_then_get_round_trips(mut ctx: TestContext) {
    ctx.fuzz(100, async |ctx, value: u64| {
        let mut store = ctx.deploy::<KeyValueStore>().await;
        store.set(value).await.unwrap();
        assert_eq!(store.ledger().value().unwrap(), value);
    }).await.assert_no_failures();
}
```

`fuzz` rebuilds a fresh contract per iteration (cheap on simulator; refuses to run on sandbox unless explicitly opted in). Failure surfaces seed + iteration so the failing case is reproducible.

#### Same body, two layers

```rust
async fn increment_body(mut ctx: TestContext) {
    let mut counter = ctx.deploy::<Counter>().await;
    counter.increment().await;
    assert_eq!(counter.ledger().round().unwrap(), 1);
}

#[moonproof::test(layer = "simulator")]
async fn increment_advances_round_simulator(ctx: TestContext) { increment_body(ctx).await }

#[moonproof::test(layer = "sandbox")]
async fn increment_advances_round_sandbox(ctx: TestContext) { increment_body(ctx).await }
```

The user writes the body once and exposes it under both attributes. (Or wraps it in a helper `fn`, factoring as Rust normally factors.) `increment_body` is layer-agnostic because `TestContext` is layer-agnostic.

## Architecture

### Crate layout

A new workspace crate `crates/test/` exporting `moonproof-test`, plus a proc-macro shim `crates/test-macros/` exporting `moonproof-test-macros`. The user-facing `#[moonproof::test]` is re-exported by `moonproof_test::test` (the proc-macro lives in a sibling crate per the standard pattern) and re-exported again at the workspace level so the import is `use moonproof::test;` in user code if they take a workspace umbrella, or `#[moonproof_test::test]` if they take the crate directly.

```
crates/
  test/                      # moonproof-test
    src/
      lib.rs                 # public re-exports
      backend.rs             # Backend trait
      backends/
        simulator.rs         # SimulatorBackend
        sandbox.rs           # SandboxBackend (incl. shared pool)
      context.rs             # TestContext
      contract.rs            # Contract trait, Deployed<C>
      signers.rs             # SignerRegistry, alice/bob/charlie/...
      cheats.rs              # ExpectedRevert, FuzzReport, etc.
      key_cache.rs           # process-static verifier-key cache
      sandbox_pool.rs        # process-shared Sandbox handle
  test-macros/               # moonproof-test-macros
    src/lib.rs               # #[test] proc-macro
```

`crates/codegen-rust` gains a `test_handles` emitter module that emits the `<Name>Calls` struct + `Contract` impl when `manifest.toml`'s `[features].test_handles = true` (default) is set. The emission is feature-flag-gated in the user's `Cargo.toml` so contracts without `moonproof-test` in dev-deps don't pay the compile cost.

### Solving the GAT-Deref problem

A naïve `impl<C: Contract> Deref for Deployed<C> { type Target = C::Calls<'static> }` does not type-check because `Calls<'h>` borrows from `&'h mut Deployed<C>`. Two options:

1. **Method, not Deref.** User writes `counter.calls().increment().await`. Costs one keyword per call; gains type clarity.
2. **Hand-coded inherent impl per contract.** Codegen emits, in addition to `CounterCalls`, an `impl Deployed<Counter> { pub async fn increment(&mut self) -> Result<()> { ... } }` directly. The `Deployed<C>` type lives in `moonproof-test`, so this requires either (a) the orphan-rule workaround of having codegen emit in the user's crate (it already does — codegen emits into `src/contracts/`), or (b) an `impl_calls!` declarative macro that codegen invokes.

We propose option (b) — codegen emits direct inherent methods on `Deployed<Counter>` via an `impl_calls!` macro exported from `moonproof-test`. The macro expands to the inherent impl block. This keeps the user-facing call site as `counter.increment().await` (no extra `.calls()`).

Sketch:

```rust
// emitted by codegen:
moonproof_test::impl_calls!(
    Counter<DefaultCounterWitnesses>,
    [
        increment(self) -> () via "increment" : (),
    ]
);

// macro expands to:
impl moonproof_test::Deployed<Counter<DefaultCounterWitnesses>> {
    pub async fn increment(&mut self) -> moonproof_test::Result<()> {
        self.call_typed::<(), ()>("increment", ()).await?;
        Ok(())
    }
}
```

Future contracts with typed args + return values follow the same mini-DSL:

```rust
moonproof_test::impl_calls!(
    Counter<DefaultCounterWitnesses>,
    [
        increment(self) -> () via "increment" : (),
        transfer(self, to: ContractAddress, amount: u128) -> u128 via "transfer" : TransferArgs { to, amount },
    ]
);
```

### Key cache

A process-static `OnceLock<RwLock<HashMap<ContractName, HashMap<CircuitId, VerifierKey>>>>`. First test that deploys `Counter` walks `PROVABLE_CIRCUITS`, calls `providers.zk_config.get_verifier_key(&CircuitId::new(name))` for each, locks the cache, populates. Every subsequent test reads the cache.

Cache invalidation: keys are content-addressed by the manifest (`crates/codegen-core::ContentAddressedManifest`), so a key for `counter@<sha>` is reused only across deploys of the same compiled contract. Different contracts get distinct cache slots; recompiling the contract bumps the manifest hash → fresh cache entry.

### Sandbox pool

Default behaviour: lazily spawn one `Sandbox` per test process (`OnceCell<SharedSandbox>`). Every `SandboxBackend::for_test()` acquires an `Arc<SharedSandbox>` and constructs a fresh `Session` via the genesis-test-wallet path against that sandbox. The session is per-test (each test gets its own wallet derivation index) so signer state doesn't bleed across tests. The sandbox itself is shared.

Trade-off: with a shared sandbox, dust accrual happens once (the first test waits for it; subsequent tests reuse the synced wallet state). Time advances monotonically across tests. This is acceptable because each test deploys a fresh contract address, so contract-state isolation is natural — the only cross-test channel is wallet balance and chain timestamp, neither of which a typical contract test asserts on.

Opt-out: `#[moonproof::test(sandbox = "fresh")]` forces a fresh sandbox per test. Slow (30 s × N) but available for tests that genuinely need a clean ledger (e.g. a test that asserts on the genesis wallet's exact balance after exactly one transfer).

The pool is dropped at process exit via a `Drop` impl on the static — `Sandbox::shutdown` is async, so we use a `tokio::task::block_on` shim in a destructor. Failure to clean up tears down via Docker's container TTL eventually.

### Pre-submit hook + fee balancing

The pre-submit shielded-balancer hook (`Session::call_options().pre_submit`) is wired automatically inside `SandboxBackend::call_raw`. The user never sees `pre_submit`. `fee_balancing` is built from the cached `synced.dust` + `wallet.dust_secret_key()` + `synced.chain_tip_ts()` + `ttl_from(block_ts)` per call. Each call refreshes the synced state via a quick `wallet.sync_incremental()` so fee-balancing uses the latest UTXO set; the simulator backend skips this entirely.

### Parallel tests

Simulator: trivially parallel. Each `#[tokio::test]` gets its own `TestContext` with its own `SimulatorBackend`; no shared state.

Sandbox (default shared pool): tests share the sandbox but each gets its own wallet derivation index + fresh contract address. `cargo test --test-threads=8` against the same sandbox is safe because:

- Each test deploys to a fresh address (deterministic contract-address namespace doesn't collide).
- Wallet sub-accounts are picked per-test from a `derivation_index::AtomicU64` counter on the shared session. Two tests in flight simultaneously get distinct funded sub-wallets.
- Chain time advances monotonically; tests don't assert on absolute block heights.

Sandbox (fresh-per-test mode): each test acquires its own UUID-suffixed `Sandbox`. Bollard already handles parallel-safe naming (RFC 0008's harness §). Slower but clean.

### Layer-2 / layer-1 boundary

`Backend` is the seam. `TestContext` carries `Box<dyn Backend>`; `Deployed<C>` carries a back-reference to its context. The `impl_calls!` macro-emitted methods all bottom out in `self.deployed.call_typed(name, args)` which dispatches on the boxed backend.

The simulator backend implements every `Backend` method against `CircuitSimulator`. The sandbox backend implements every method against the `Session`/`Sandbox`/providers stack. The `Backend` trait contains *only* erased operations — `RuntimeValue` in/out, no typed circuit dispatch. Typing lives one layer up in the codegen-emitted methods.

### Witness handling across backends

Simulator backend: `CircuitSimulator::deploy(executable, ctor_args)` already takes the `IrExecutable` + witnesses. The user-supplied `MockCounterWitnesses` is bundled into the executable at construction time via `Counter::new(witnesses)`. `ctx.deploy_with_witnesses::<C, W>(args, witnesses)` plumbs `W` through.

Sandbox backend: same code path. The codegen-emitted `Counter<W>` parameter is the same on both layers — `Counter::new(witnesses)` builds the executable with the witnesses bound, then `executable().erase()` produces the type-erased `Arc<IrExecutableErased>` that `Backend` consumes. Witnesses run server-side inside the proof generation; the sandbox backend doesn't need to special-case anything.

## Comparison table

| Framework | Deploy | Call | Multi-party | State reset | Parallel | Negative | Fuzz | Borrow? |
|---|---|---|---|---|---|---|---|---|
| **Foundry** | `new Counter()` | `counter.inc()` typed | `vm.prank(alice)` | `setUp()` per-test, `vm.snapshot/revertTo` inline | EVM-per-test in-process | `vm.expectRevert(selector)` | `function testFuzz(uint256 x)`, invariants | **Yes**: cheatcode shape (`warp`, `prank`, `snapshot`) is the right mental model. **No**: monolingual Solidity test contract — wrong fit for ZK host/circuit split. |
| **Hardhat 3** | `await ethers.deployContract("Lock", [args])` | `await lock.withdraw()` typed via TypeChain | `lock.connect(alice).withdraw()` | `loadFixture(deployFn)` snapshot-revert | parallel workers, separate HRE per file | `expect(...).to.be.revertedWith(...)` | none built-in | **Yes**: `loadFixture` is the gold-standard amortization. **Borrow** as the model for sandbox-pool snapshot/restore (future work). |
| **Anchor** | `program.methods.initialize().accounts({...}).rpc()` (typed args, string-keyed accounts) | same shape | distinct `Keypair`s + `.signers([alice])` | none default; LiteSVM = construct fresh | manual port juggling default; LiteSVM trivial | `try/catch`, `err.error.errorCode.code` typed via IDL | none built-in | **Yes**: IDL → typed client end-to-end. **No**: string-keyed `.accounts({})` is one untyped seam too many. Avoid. |
| **ink_e2e** | `client.instantiate("flipper", &alice(), &mut ctor).submit().await` | `contract.call_builder::<F>().flip()` typed | named pre-funded accounts: `alice()`, `bob()`, ..., `ferdie()` | spawned-node-per-test default | each test gets own port | `Result::is_err()` + downcast typed dispatch error | none | **Yes**: generic `Client: E2EBackend` lets one test body run against in-process or live. **No**: spawn-node-per-test is heavyweight without a shared option. |
| **cw-multi-test** | `app.instantiate_contract(code_id, sender, &msg, ...)` | `app.execute_contract(sender, addr, &ExecMsg::Inc {}, ...)` | `Addr::unchecked("alice")` as sender arg | `App::default()` per test (free) | `cargo test` threads, no shared globals | `unwrap_err()` + downcast typed error | none — users wire `proptest` manually | **Yes**: in-process from day one, microsecond setup. The model for moonproof's simulator backend. |
| **Sui Move** | `init_for_testing(scenario.ctx())` or call `init` in first tx | direct typed Move fn call `my_mod::mint(ctx)` | `scenario.next_tx(addr)` advances tx | per-test scenario | parallel threads, isolated scenarios | `#[expected_failure(abort_code = ...)]` | none | **Yes**: multi-party as transaction sequencing matches on-chain semantics — but we want the cheatcode shape too for ergonomic single-party tests. |
| **Aztec TXE** | `env.deploy("Token").with_private_initializer(...)` | `env.call_private(owner, Token::at(t).transfer(r, 100))` | `env.impersonate(addr)`, `env.create_light_account()` | per-test env | parallel envs | n/a (Noir asserts) | none | **Yes**: split `call_private` vs `call_public` matches Compact's circuit/witness split. The closest privacy-chain analogue. **Borrow** the explicit-domain method names for a future v2. |
| **cw-orchestrator** | `Counter::new("counter", chain.clone())` + `.upload().instantiate(&msg, ...)` | `counter.increment()?` typed via macro-generated wrapper | sender baked into `chain` | depends on `Chain` impl | depends on `Chain` impl | typed Rust error | depends on `Chain` impl | **Yes**: `fn body<Chain: CwEnv>(chain: Chain)` — same body, multiple environments. **Borrow** as the architectural pattern for the simulator/sandbox split. |

Synthesis (matching RFC 0008 §94 plus this RFC's testing-specific lens):

- **Typed handle generated from contract artefact** — universal in winners; we already emit `Counter::increment(ctx)`; this RFC adds the auto-context wrapper.
- **Multi-party as data, not ambient state** — every winner does this; we adopt `with_signer` (Foundry-shape ergonomics) plus an explicit `signer` arg form (cw-multi-test-shape correctness).
- **Cheap reset via in-process VM** — universal; we have `CircuitSimulator` and elevate it to default.
- **Snapshot-revert for amortized setup** — Hardhat's `loadFixture` is the win pattern; we adopt it for cheatcoded simulator tests (already exists in `CircuitSimulator::snapshot`/`revert_to`); future work for full sandbox snapshot.
- **Declarative reverts** — universal; we add `expect_revert` at the typed-call layer.
- **Avoid**: spawning a real chain per test with no snapshot path (default Anchor / default ink_e2e). Our shared sandbox pool sidesteps this.
- **Avoid**: string-keyed seams inside an otherwise-typed API (Anchor's `.accounts({})`). The codegen-emitted methods + typed args close every seam.

## Migration

### Affected crates

- **New**: `crates/test/` (`moonproof-test`), `crates/test-macros/` (`moonproof-test-macros`).
- **`crates/codegen-rust`**: extend the emitter to produce `<Name>Calls` + `Contract` impl + `impl_calls!` invocation for each contract. Behind a manifest feature `test-handles` (default on). Snapshot tests update.
- **`crates/dapp`**: no changes. The test backend depends on dapp; dapp does not depend on test.
- **`crates/simulator`**: no breaking changes. Add a small `SimulatorBackend`-friendly accessor: `CircuitSimulator::contract_state_with_address(&self) -> (&ContractState<InMemoryDB>, &ContractAddress)` so `Backend::read_state` can return the right pair. Possibly already covered.
- **`crates/harness`**: no breaking changes. Add `Sandbox::wait_for_indexer_block(&self) -> Result<()>` (currently a private helper in the template test) so the test backend doesn't reimplement it.
- **`templates/rust/counter/tests/sandbox_integration.rs`**: replaced by ~5 lines of `#[moonproof::test(layer = "sandbox")]` + body.
- **`templates/rust/counter/tests/circuit_simulation.rs`**: replaced by `#[moonproof::test]` + body.
- **`templates/rust/counter/Cargo.toml.tmpl`**: add `moonproof-test = { version = "...", features = ["macros"] }` to dev-deps.

### Migration path

1. Land `moonproof-test` + `moonproof-test-macros` (one PR — proc-macro + traits + `SimulatorBackend` only).
2. Land codegen extension — emit `<Name>Calls` + `Contract` impl + `impl_calls!` invocation. Update the snapshot golden files.
3. Land `SandboxBackend` + sandbox pool + key cache (separate PR — most of the wiring).
4. Migrate the rust template tests. Old `sandbox_integration.rs` shrinks from 236 lines to ≈8 lines. The 120-line plumbing footprint we're trying to delete vanishes.
5. (Optional, parallel) Update `docs/HANDOVER.md` to recommend `moonproof-test` as the canonical test entry point. RFC 0008 item B (`moonproof test` orchestrator) lands on top — it just shells out to `cargo test` with the right `--ignored` flag.

The migration is additive — existing `moonproof_dapp::deploy_contract` callers continue to work. Tests that already use the manual wiring keep compiling; they just look heavyweight next to the new shape.

## Out of scope (explicit)

- **Bindings into other languages.** JS / Python / Kotlin contract testing is RFC-0008-item-F territory; comes after the Rust shape settles. Once stable, the codegen plugin protocol can emit a typescript `CounterTestHandle` over `@moonproof/sdk`.
- **Deployment to non-local networks.** Tests are local-only by definition. No `--network testnet` for `#[moonproof::test]`.
- **Coverage / gas profiling / mutation testing.** Coverage is RFC 0008 item D (cheatcoded simulator); mutation testing belongs in a separate RFC; gas profiling is a CLI-side concern.
- **Forking a live network.** Foundry's `vm.createSelectFork(rpc, block)` is a useful pattern, but the moonproof harness can't fork live state today (the indexer + node would need a state-import path). Worth a future RFC.
- **Replacing `cargo test` with a custom runner.** The macro expands to `#[tokio::test]`; the runner is `cargo`. RFC 0008 item B's `moonproof test` is a thin orchestrator.

## Decision log

| Date | Decision | Rationale |
|---|---|---|
| 2026-05-08 | Two-layer Backend trait, simulator-default | Matches every winning framework (cw-multi-test, LiteSVM, TXE, Sui). Sandbox is the bigger-hammer integration check, not the inner loop. |
| 2026-05-08 | Codegen emits `<Name>Calls` + `Contract` impl behind `test-handles` feature | Typed call surface is the universal winner; gating on a feature flag keeps non-test consumers from paying compile cost. |
| 2026-05-08 | `impl_calls!` declarative macro instead of `Deref<Target = Calls>` | GAT-Deref interaction is messy; declarative macro emits clean inherent methods. Same call site for the user. |
| 2026-05-08 | Shared sandbox pool default, fresh-per-test opt-in | Best winner: Hardhat's `loadFixture` proves shared-then-reset is the productivity win. We can't snapshot the full sandbox today, but per-test fresh contract address gives natural isolation. Opt-out exists for tests that need full-clean ledger. |
| 2026-05-08 | Process-static verifier-key cache | Per-circuit `get_verifier_key` is the slowest non-docker step in `sandbox_integration.rs`. Caching by manifest-hash slot makes 50 tests pay it once. |
| 2026-05-08 | `with_signer` (scoped, Foundry-shape) over ambient `prank` | Easier to reason about — every call's signer is visible in the test source. |
| 2026-05-08 | Pre-funded named signers (`alice`, `bob`, …) following ink_e2e | Universally readable by anyone who's written a smart-contract test. No need to invent new naming. |

## References

### Codebase

- `templates/rust/counter/tests/sandbox_integration.rs:1-236` — the 120-line wiring this RFC eliminates.
- `templates/rust/counter/tests/circuit_simulation.rs:1-53` — current layer-2 example.
- `crates/codegen/tests/snapshots/counter_rs.snap` — current Rust codegen output (typed `Counter::increment(ctx)`, `MockCounterWitnesses`, `CounterLedger`, `PROVABLE_CIRCUITS`).
- `crates/dapp/src/project.rs:39-298` — `Project`, `Session`, `Session::call_options`, `Session::providers`.
- `crates/simulator/src/circuit.rs:67-370` — `CircuitSimulator` + cheats (`warp`, `prank`, `snapshot`, `revert_to`, `expect_revert`, `fuzz`).
- `crates/simulator/src/simulator.rs` — layer-1 driver (`Simulator::produce_block`, `LedgerSnapshot`).
- `crates/harness/src/sandbox.rs:149-435` — `Sandbox`, `SandboxBuilder`, UUID-suffixed parallel naming.
- `crates/wallet/src/session/builder.rs:80-212` — `WalletSessionBuilder::genesis_test_wallet`, `build_and_sync`.
- `crates/runtime/src/ir_executable.rs` — `IrExecutable::execute_circuit`, `initialize`.
- `crates/contracts/src/providers/zk_config.rs:21-62` — `ZkConfigProvider::get_verifier_key`.

### Ecosystem

- Foundry — Writing Tests: <https://getfoundry.sh/forge/writing-tests>
- Foundry — Cheatcodes: <https://getfoundry.sh/cheatcodes>
- Foundry — Invariant Testing: <https://getfoundry.sh/forge/invariant-testing>
- Hardhat — Testing contracts: <https://v2.hardhat.org/hardhat-runner/docs/guides/test-contracts>
- Hardhat 3 release notes: <https://github.com/NomicFoundation/hardhat/releases/tag/hardhat@3.0.0>
- Anchor — Testing: <https://www.anchor-lang.com/docs/testing>
- Anchor — LiteSVM: <https://www.anchor-lang.com/docs/testing/litesvm>
- ink! — End-to-end testing: <https://use.ink/docs/v6/contract-testing/end-to-end-e2e-testing/>
- cw-multi-test: <https://github.com/CosmWasm/cw-multi-test>
- cw-orchestrator: <https://github.com/AbstractSDK/cw-orchestrator>
- Sui Move — `test_scenario`: <https://docs.sui.io/concepts/sui-move-concepts/testing>
- Aztec — Testing Contracts in the TXE: <https://docs.aztec.network/guides/developer_guides/smart_contracts/testing_contracts/testing>

### Internal

- `docs/rfcs/0008-dapp-framework.md` — Items B (`moonproof test` orchestrator) and D (cheatcoded simulator + fuzz + coverage) — this RFC is the API-shaped successor for B+D, focused on the test-author surface. The CLI orchestrator and the coverage instrumentation are separate workstreams.
- `docs/rfcs/0005-providers-ergonomics-refactor.md` — defines the typestate `ContractProviders` builder the `SandboxBackend` consumes.
- `docs/RULES.md` — engineering rules: §1 (no silent scaffolding — test boilerplate is exactly the kind of scaffolding a framework should hide), §6 (Rust core thin wrappers — `moonproof-test` is a thin wrapper, not a re-implementation).
- `docs/HANDOVER.md` — workspace state.
