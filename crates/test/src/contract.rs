//! The [`Contract`] trait — implemented by codegen for every Compact
//! contract, lets the test harness deploy + read state without
//! knowing the witness type at the test author's call site.

use std::sync::Arc;

use moonproof_runtime::IrExecutable;
use moonproof_runtime::witnesses::Witnesses as RuntimeWitnesses;

use crate::types::{ContractState, InMemoryDB, RuntimeValue};

/// Static contract metadata + factory hooks. Codegen emits one impl
/// per `<Name>` struct in the generated module:
///
/// ```ignore
/// impl moonproof_test::Contract for Counter<DefaultCounterWitnesses> {
///     type Witnesses = DefaultCounterWitnesses;
///     type ConstructorArgs = ();
///     type Ledger<'a> = CounterLedger<'a, DefaultCounterWitnesses>;
///     const NAME: &'static str = "counter";
///     const PROVABLE_CIRCUITS: &'static [&'static str] = PROVABLE_CIRCUITS;
///     fn build_executable() -> moonproof_test::Result<Arc<IrExecutable<DefaultCounterWitnesses>>> { ... }
///     fn build_executable_with_witnesses(w: DefaultCounterWitnesses) -> ...;
///     fn ctor_args_to_runtime_value(_: ()) -> RuntimeValue { RuntimeValue::Null }
///     fn ledger<'a>(state: &'a ContractState<InMemoryDB>, exec: Arc<IrExecutable<DefaultCounterWitnesses>>) -> CounterLedger<'a, DefaultCounterWitnesses> { ledger(state, exec) }
/// }
/// ```
///
/// The [`Witnesses`](Self::Witnesses) associated type lets each
/// contract bind its own witness flavour (the codegen-emitted
/// `Default<Name>Witnesses` for tests that need none, or a
/// `Mock<Name>Witnesses` for scripted ones).
pub trait Contract: Sized + Send + Sync + 'static {
    /// Witness implementation bound to this contract instance.
    type Witnesses: RuntimeWitnesses + Clone + 'static;

    /// Strongly-typed constructor argument bundle. Defaults to `()`
    /// for contracts whose `compactc` constructor takes no args.
    type ConstructorArgs: Send + Default + 'static;

    /// Typed read-only ledger view over the on-chain `ContractState`.
    type Ledger<'a>;

    /// User-facing contract name (the `[contracts.<name>]` key).
    const NAME: &'static str;

    /// Provable circuit names — the `register-operations` list from
    /// runtime-ir.cbor.
    const PROVABLE_CIRCUITS: &'static [&'static str];

    /// Build the IR executable bundled with the codegen-emitted
    /// default witness implementation. The default impl returns an
    /// error if the contract declares any witness.
    fn build_executable() -> crate::error::Result<Arc<IrExecutable<Self::Witnesses>>>;

    /// Build the IR executable bundled with caller-supplied
    /// witnesses. Used by tests that script witness behaviour via
    /// `Mock<Name>Witnesses`.
    fn build_executable_with_witnesses(
        w: Self::Witnesses,
    ) -> crate::error::Result<Arc<IrExecutable<Self::Witnesses>>>;

    /// Encode strongly-typed constructor args as the runtime-IR
    /// payload `IrExecutable::initialize` consumes.
    fn ctor_args_to_runtime_value(args: Self::ConstructorArgs) -> RuntimeValue;

    /// Decode an on-chain `ContractState` into a typed ledger view.
    /// The codegen-emitted `ledger(state, exec)` function returns the
    /// per-contract `<Name>Ledger`; this trait method delegates to it.
    fn ledger<'a>(
        state: &'a ContractState<InMemoryDB>,
        executable: Arc<IrExecutable<Self::Witnesses>>,
    ) -> Self::Ledger<'a>;
}
