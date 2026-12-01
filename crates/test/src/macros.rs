//! Declarative macros consumed by codegen-emitted contract bindings.
//!
//! `impl_calls!` generates a per-contract extension trait + an impl
//! over [`crate::Deployed<C>`]. Inherent impls on a foreign type
//! (`Deployed` lives in this crate, contract types live in the user
//! crate) are forbidden by Rust's orphan rules — but a *local trait*
//! impl-ed on `Deployed<LocalContract>` is fine because at least one
//! side of the impl is local.
//!
//! ```ignore
//! moonproof_test::impl_calls!(
//!     VaultCalls for Vault<DefaultVaultWitnesses>,
//!     [
//!         deposit(self, amount: u128) => "deposit",
//!         withdraw(self, amount: u128) -> u128 => "withdraw",
//!         pause(self) => "pause",
//!     ]
//! );
//! ```
//!
//! The `=>` separator (rather than the more readable `via`) is a
//! `macro_rules` constraint: an identifier follower is not allowed
//! after a `$ret:ty` fragment, but `=>` is.
//!
//! Method body shape:
//!
//! - **Args** are encoded into a `RuntimeValue` matching codegen's
//!   wire shape: 0 args → `RuntimeValue::Null`; 1 arg →
//!   `RuntimeValue::from(arg)`; N args → `RuntimeValue::Array(vec![
//!   arg1.into(), arg2.into(), ... ])`.
//! - **Return type** defaults to `()` when omitted. Decoded from the
//!   circuit's `RuntimeValue` result via `TryFrom<RuntimeValue> for R`
//!   (the trait already has impls for unit, primitives, byte arrays,
//!   tuples, and codegen-emitted struct types via `From`/`TryFrom`
//!   impls the rust emitter generates).
//!
//! The trait + impl both land in the user crate's contracts module
//! (codegen places them inside the same `<contract>_impl` block) and
//! get re-exported alongside the rest of the contract's surface, so
//! tests just write `vault.deposit(100).await` after the standard
//! `pub use vault::*;`.

/// Emit `impl moonproof_test::Contract` for a codegen-emitted contract struct.
#[macro_export]
macro_rules! impl_contract {
    (
        $contract:ident < $default_w:ident >,
        args = $args:ty,
        ledger = $ledger:ident,
        ledger_fn = $ledger_fn:ident,
        name = $name:literal,
        provable_circuits = $provable:ident $(,)?
    ) => {
        impl $crate::Contract for $contract<$default_w> {
            type Witnesses = $default_w;
            type ConstructorArgs = $args;
            type Ledger<'a> = $ledger<'a, $default_w>;

            const NAME: &'static str = $name;
            const PROVABLE_CIRCUITS: &'static [&'static str] = $provable;

            fn build_executable(
            ) -> $crate::Result<::std::sync::Arc<$crate::ir::IrExecutable<Self::Witnesses>>> {
                Self::build_executable_with_witnesses($default_w)
            }

            fn build_executable_with_witnesses(
                w: Self::Witnesses,
            ) -> $crate::Result<::std::sync::Arc<$crate::ir::IrExecutable<Self::Witnesses>>> {
                let contract =
                    $contract::new(w).map_err(|e| $crate::TestError::BuildExecutable {
                        contract: $name,
                        source: $crate::__anyhow::anyhow!("{e}"),
                    })?;
                Ok(contract.executable().clone())
            }

            fn ctor_args_to_runtime_value(args: Self::ConstructorArgs) -> $crate::ir::RuntimeValue {
                <$crate::ir::RuntimeValue as ::core::convert::From<Self::ConstructorArgs>>::from(
                    args,
                )
            }

            fn ledger<'a>(
                state: &'a $crate::chain::ContractState<$crate::chain::InMemoryDB>,
                executable: ::std::sync::Arc<$crate::ir::IrExecutable<Self::Witnesses>>,
            ) -> Self::Ledger<'a> {
                $ledger_fn(state, executable)
            }
        }
    };
}

#[macro_export]
macro_rules! impl_calls {
    (
        $trait_name:ident for $contract:ty,
        [
            $(
                $method:ident(
                    self
                    $( , $arg:ident : $arg_ty:ty )* $(,)?
                ) $( -> $ret:ty )? => $circuit:literal
            ),* $(,)?
        ]
    ) => {
        pub trait $trait_name {
            $(
                fn $method(
                    &mut self
                    $( , $arg : $arg_ty )*
                ) -> impl ::core::future::Future<
                    Output = $crate::Result<$crate::__impl_calls_ret_ty!($($ret)?)>,
                > + ::core::marker::Send;
            )*
        }

        impl $trait_name for $crate::Deployed<$contract> {
            $(
                fn $method(
                    &mut self
                    $( , $arg : $arg_ty )*
                ) -> impl ::core::future::Future<
                    Output = $crate::Result<$crate::__impl_calls_ret_ty!($($ret)?)>,
                > + ::core::marker::Send {
                    async move {
                        let __args_value = $crate::__impl_calls_build_args!(
                            $( $arg ),*
                        );
                        let __result_value: $crate::ir::RuntimeValue =
                            self.call_named($circuit, __args_value).await?;
                        $crate::__impl_calls_decode_ret!(
                            __result_value,
                            $circuit,
                            $crate::__impl_calls_ret_ty!($($ret)?)
                        )
                    }
                }
            )*
        }
    };
}

/// Default return type when the user omits `-> R`.
#[doc(hidden)]
#[macro_export]
macro_rules! __impl_calls_ret_ty {
    () => {
        ()
    };
    ($t:ty) => {
        $t
    };
}

/// Encode `(arg1, arg2, ...)` into a `RuntimeValue` matching codegen's
/// wire shape: 0 → `Null`, 1 → `From<T>::from(arg)`, N → `Array`.
#[doc(hidden)]
#[macro_export]
macro_rules! __impl_calls_build_args {
    () => {
        $crate::ir::RuntimeValue::Null
    };
    ($only:ident) => {
        <$crate::ir::RuntimeValue as ::core::convert::From<_>>::from($only)
    };
    ($($arg:ident),+ $(,)?) => {
        $crate::ir::RuntimeValue::Array(::std::vec![
            $(
                <$crate::ir::RuntimeValue as ::core::convert::From<_>>::from($arg)
            ),+
        ])
    };
}

/// Decode the circuit's `RuntimeValue` result into the typed return.
/// Panics-via-error if the type-shape mismatches the wire payload.
#[doc(hidden)]
#[macro_export]
macro_rules! __impl_calls_decode_ret {
    ($value:ident, $circuit:expr, ()) => {{
        let _ = $value;
        ::core::result::Result::Ok(())
    }};
    ($value:ident, $circuit:expr, $t:ty) => {{
        let decoded: ::core::result::Result<$t, _> = ::core::convert::TryFrom::try_from($value);
        decoded.map_err(|e| $crate::TestError::Call {
            contract: "<unknown>",
            circuit: $circuit.to_owned(),
            source: $crate::__anyhow::anyhow!(
                "decode return value as `{}`: {e:?}",
                ::core::stringify!($t)
            ),
        })
    }};
}
